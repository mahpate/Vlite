# DD-009 S7: one two-process Azurite harness

**Source and amendments (2026-12-02):** copied from pool report commit `25fa59c8f61aae5ce7b828c0b3be61b27383028e`, branch `copilot/peer/devboxpool/s7-two-process-azurite-harness-design-re-6f4b209f1d6e44a68dbcb5491f89d99e-a1`, file `reports/75b5af9de7bb4e5eb3a75cbe15877a42/6f4b209f1d6e44a68dbcb5491f89d99e.md`, based on `eaabcdecdfcafddfd2eae2d540ed734f2e02bd3f`. Only coordinator decision 22's superseding contracts are amended below; all other report text is preserved verbatim. See decision 22 in [the design PRD](design-tenant-provisioning.prd.md). Base observations and the execution ledger are the source report's evidence, not current-branch runtime validation. CI snippets are not applied by this document; production gates are unchanged.

**Status: design delivered; INCOMPLETE runtime validation.** Base inspected: `eaabcdecdfcafddfd2eae2d540ed734f2e02bd3f`. No source changes, Azure operations, Azurite runs, or process interleaving tests were performed. The proposed target is `tests\ha_disposable_writer_azurite.rs`; it does not exist at this base.

**Evidence labels:** all sections, matrix cells, signatures, expected results, recommendations, and source interpretations below are **STATIC**, unless explicitly labeled **EXECUTED**. An expected result is an acceptance oracle, not an observed pass. Historical test results quoted by source documents are not this worker's execution evidence.

**Binding assignment inputs (STATIC):** decision **20a** selects a legacy writer's E=1 HA publication followed by real `prepare_transfer` to E=2; decision **20b** makes this S7 target the **only barrier-precise interleaving campaign**, while live S8 uses production builds without `ha-fault-barriers`. Do not split this campaign into S7 and live S8. These assignment inputs supersede older S7/S8 wording in comments and documents. The checked-in PRD's coordinator section stops at decision 16: decision 17, decision 12c, decision 20a/b, and the identifier CR-S5-S2b are not defined there. Their missing details must not be reconstructed as existing implementation.

## Evidence map (STATIC)

All paths are relative to the repository root at the base above.

| Key | Source and specific evidence |
|---|---|
| PRD | `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md`: frozen identity/order contract around lines 2670-2700; D-S8-1/2 at 2705-2715; decisions 9-16 at 2736-2761; section 15's explicit stale-acknowledgement limitation around 2544-2550. |
| S2I | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s2-interface.md`, sections 1, 3-10: flags, no-base refusal, private layout, one-observation claim, witnesses, 507, startup order. Section 11 still describes fresh install as open; assignment 20a now resolves this harness's bootstrap. |
| S2R | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s2-image.md`: opening status says S2a/b implemented, S2c/d pending; S2a root/layout/witness/I/O decisions and S2b interim refusal. |
| IMG | `src\server\writer_authority\image.rs:57-110,209-274,287-330,355-436`; `image\witness.rs:14-118,126-269`; `image\root.rs:43-190`; `image\tests.rs:342-457,460-563`: strict older base, create-new intent, durable witnesses, quarantine finality, allocation collision and root guards. |
| HOOK | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s7-hook-core.md`, Contract and limitations, Wire protocol and client, Transfer safety boundary, Owner-applied wiring: explicitly **unapplied** startup/archive/monitor/shutdown snippets. |
| CTL | `src\server\writer_authority\barrier\control.rs:69-126,167-230,286-306,404-534,789-909,913-983`: Unix capability check, accepted commands, exact site, one-shot transfer/readback, announcement/continue, attach, parking and startup. |
| REG | `src\server\writer_authority\barrier.rs:15-110,178-210,253-310`: eleven spellings, exact site and occurrence, release/resume acknowledgement. |
| CLIENT | `tests\support\ha_control\mod.rs:13-33,61-120,123-290`: std-only client, typed transport errors, independent connections, JSON success strings and operation methods. |
| S3 | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s3-admission.md`, slices (a), (b), (b2), and CR-S3-1 at lines 223-228: ownership/data split, receipt latch, explicit caps, exact archive-trigger exemption; (c)/(d)/(g) remain future work in this record. |
| S5 | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s5-prefix.md`, CR-S5-L4 around 1077-1082 and CR-S5-L6 at 1084: suffix receipt requirements and optional **control-host** barriers around T, not offline phase-two driver hooks. |
| S6 | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s6-quarantine.md`, Contract and trust boundary, H-S2/H-S3/H-S7/H-Integrator, Not done: core is unwired evidence-only; no-resume, closed roster, complete protection inventory, capacity reservation, zero destructive effects. |
| TPL | `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s7-template.md`, Template contract and limits: root below `/data`, EmptyDir, no Files/admin directory, full durability, explicit caps, no drills/retention, no generic initialization. |
| AZ1 | `tests\writer_authority_azurite.rs:60-207,417-536,657-735`: development-account container helper, commands, ephemeral server bind, policy/bootstrap fixtures, exact claimed refusal. |
| AZ2 | `tests\ha_chaos_azurite.rs:403-475,841-1041,1753-1860`: process kill/reap, container/target fixture and former-owner head-CAS test. Existing timing/proxy techniques are prior art, not a substitute for S7 barriers. |
| AUTH | `src\server\authority.rs:139-179,257-317,341-376,404-435`: API error mapping, create, claim, head CAS and transfer. Claim leaves record phase `Recovering`; head publication sets `Serving`. |
| WIRE | `src\bin\vlite-server.rs:888` refuses disposable startup; `src\server\writer_authority.rs:22,47-95,378-448,454-548` has no init profile flag or disposable wiring; `src\server.rs:734-804,1771-1792,1839-1843` has commit/final-ack checks and generated request IDs. |
| BACKUP | `src\server\backup_policy.rs:543-573,1113-1145,1410-1445,1459-1538,1926-1958,2303-2310,2388-2393`: ownership checks/error translation, state persistence, archive cycle, publication, runtime lookup and HTTP 201 run. `src\server\gateway.rs:533-539`: ambiguous write is **502 `write_outcome_unknown`**, not 503. |
| CI | `.github\workflows\ci.yml:640-778`: current five-target ha-azurite job, 40-minute job/30-minute run-step limits, pinned Azurite 3.38.0, runner-temp runtime, per-target pass/fail table and sanitized failure artifacts. `Cargo.toml:22-28`: feature relationship. |

## 1. Fixture plan (STATIC)

### Emulator and ownership

Use the job's single pinned Azurite **Blob** process, not Azure and not a new emulator per scenario. The test binary accepts only a validated loopback `VLITE_AZURITE_BLOB_ENDPOINT` using the emulator development account and `emulator_shared_key`; reject an absent or non-loopback endpoint when explicitly running ignored tests. Do not silently skip a selected test or load cloud credentials. A local developer starts the same pinned emulator separately; CI already owns its lifecycle. The harness must never stop an inherited emulator. Container creation and all object access remain emulator-local [CI, AZ1, AZ2].

Each test owns one fresh pair of DNS-valid containers, e.g. `dd009-<pid>-<random>-data` and `...-coord`, with an exact owned prefix. Create expects 201, cleanup expects 202 or 404. Persist the exact ownership roster before the second container creation so partial setup can clean up the first. Never list/delete unrelated containers or use prefix-wide account cleanup. Use a short random identifier, not time alone; clock collisions must not couple cases.

One scenario-owned `TempDir` contains target/policy/key files, `legacy-seed.vlite`, private control files, logs, and separate `a\writer-images` and `b\writer-images` roots. The process creates the final owner-only root component below an already-existing real parent. Do not precreate a default-0755 image root with `create_dir_all`. A common-root collision case explicitly opts into one shared **harness-local** parent; ordinary A/B cases do not share image state. S2 itself never owns a `TempDir`: only the harness may delete a successful, fully reaped test fixture [IMG, S2I sections 4-5, TPL].

### Reproducible E=1 -> E=2 bootstrap

(2026-12-02: the rows bootstrap through `authority seed-publish` and S2's `authority prepare-transfer` instead; see "Bootstrap (ruling)" in the section after S7b. The legacy seeder below stays as the original design.)

1. Create a small plaintext V4 legacy database, close it cleanly, and record its lineage. Include distinguishable seed vector IDs and at least three committed frames in the eventual archived base so occurrence 2 of replay actually exists. (2026-12-02, decision 22 addendum (iv): occurrence 2 needs at least two verified archived checkpoints in the base; three committed frames alone are not enough.)
2. Invoke the **proposed** creation surface `vlite-server authority init --writer-profile disposable-v1 --target-file <target> --shared-key-file <emulator-key-file> --installation-id <id> --scope-id <scope> --lineage <lineage>` (CR-S5-S2b from the assignment). Assert E=1, phase `Recovering`, no writer/base/head and the immutable managed profile binding. At this base that flag is rejected by the authority subcommand's allowlist [WIRE]; do not remove the flag to turn a managed-profile test into a legacy one.
3. Use the assignment's **legacy seed publisher** to claim E=1 and publish a real HA snapshot/head `H1`, then any required real checkpoint chain. A legacy startup archive policy has no `disposable_writer` block; use its actual installation ID, full durability, drills 0 and retention false. Wait for exact authoritative head evidence, not merely a Published set listing. Keep this seeder alive only through step 4, with its test-control store attachment retained. Its E=1 publication is fixture setup, not a disposable first-head pass.
4. Perform real `AuthorityStore::prepare_transfer` through that seeder's test-control host with the exact observed ETag/revision. Expected E=2, `Recovering`, writer absent, head absent, base exactly `H1`. Then terminate/reap the seeder before starting scenario A/B. Do not serialize authority JSON, use a fake fence proof, or invoke production failover with fabricated zero-replica evidence. The bootstrap host uses a server-generated E=1 control identity; it must not manufacture a disposable image/receipt for a legacy publisher. Its control attachment is a missing S2d fixture dependency. An alternative is a dedicated trusted bootstrap adapter exposing only that same CAS, but it is additional integration, not an existing operator CLI.
5. Start scenario A from E=2/base H1 using the path-less disposable command below. For ordinary two-process transfer cases, start B only after the control transfer reply and exact readback at E=3; B must observe that exact E=3 record. For same-E claim races start A and B before either claims.

**Bootstrap integration issue:** immutable disposable profile initialization and a permitted legacy E=1 seed publisher must compose. The base has neither CR-S5-S2b nor that managed bootstrap admission contract. Require an explicit seed-only publication path sanctioned by decision 20a; do not make a general legacy-to-managed conversion or disable managed-target exclusions to make setup work. Also, S2I refuses a disposable attempt with no base and requires `base.epoch < E` [IMG witness validation]. The ordinary disposable E=1 restore path cannot be used to dodge this refusal. Wire the legacy seed publisher's test-only control attachment, retain it through publication, and use that host for the E=1 -> E=2 CAS. No disposable E=1 image is allocated. This is a concrete S2d/bootstrap dependency, not RUNNABLE NOW.

For A/B after bootstrap:

```text
vlite-server --writer-profile disposable-v1 --writer-image-root <private-root>
  --serve-mode writer --durability full --bind 127.0.0.1:0 --insecure-local
  --authority-target-file <target> --authority-shared-key-file <key-file>
  --archive-policy-file <policy> --authority-recheck-ms 500
```

Set `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` to the emulator key file for the archive client and `VLITE_HA_CONTROL` to this child's capability file. Do not set `VLITE_ADMIN_DIR`, a positional database, `--create-if-missing`, gRPC, or encryption. Set explicit generous fixture caps (for example 32 commits and 8 MiB for ordinary cases), not production defaults. Separate budget tests use measured encoded frame lengths and deliberately small caps; set policy `drill_every=0`, retention false, and long archive/snapshot intervals. A timer may still fire: scope barrier selectors and establish the expected archive operation explicitly [S2I, S3, TPL].

### Spawn, handshake and observation

Create each capability with `create_new`, mode **0600**, fresh random 32-byte token, and 1-64-character alphanumeric/hyphen run ID. Never print its contents, pass a token in argv, derive it from a fixed seed, or copy it to artifacts. The control file is Unix-only at this base; the real process suite belongs on Linux, even though Windows feature builds permit degraded image-root validation [CTL, HOOK].

Install the child guard **immediately** after spawn, before fallible I/O or parsing. Pipe and continuously drain **both** stdout and stderr on separate owned threads. Bounded frame readers send structured events over channels while writing bounded sanitized logs; an overflowing diagnostic ring reports truncation, but losing a required protocol event fails the case. Recognize `CONTROL_READY <port>` anywhere in stdout, enforce one valid nonzero loopback control port per child, create `ha_control::Client` with a 35-second absolute deadline, call `go`, `wait_attempt(10000)`, validate the server's nonce/tenant/E, arm exact selectors, and call `continue_attempt`. Arm restore/claim barriers before continue. `LISTENING http://127.0.0.1:<port>` discovers the data port, **not readiness**; use `/ready` only where the scenario permits admission [CLIENT, HOOK].

Retain the server-generated nonce across intent, `AttemptIdentity`, witness and all disposable barrier selectors. Existing `announce_attempt` blocks until continue, and the sample attaches authority **after** it returns [HOOK snippet 3; CTL:789-855]. Therefore do not issue a transfer immediately on `wait-attempt`: require an `authority_attached` journal event or fix the wiring order without bypassing the attempt gate. In the chosen bootstrap sequence the seeder has continued and published before transfer; no attach-before-continue assumption is necessary. Include attachment ordering as an owner acceptance test.

For request-scoped sites, use the actual generated server request ID, not an invented header: IDs are `<pid>-<counter>` [WIRE]. Serialize all data-port requests; take the preceding response's `x-request-id`, validate PID/counter, and arm the next counter. No health/readiness poll or background client may intervene. The selected request's response and barrier journal must confirm the same ID. Process-internal archive/replay/flush sites use `request:null`. An alternative request-announcement protocol is new work, not supplied by `ha_control`. Control sockets do not increment the data HTTP counter.

## 2. Scenario matrix (STATIC: normative acceptance design)

### Exact oracle vocabulary

E is normally **2**; E+1 is **3**. Each row uses fresh containers/bootstrap unless explicitly racing two attempts. Let:

- `R(E) = (E, Recovering, head=null, base=H1, writer=null)` after bootstrap.
- `C_A(E) = (E, Recovering, head=null, base=H1, writer=A)` after a claim **before** its first head. The authority record is not yet `Serving`, although the fence's ownership state is Serving (decision 9) [AUTH, S3].
- `S_A(E,H_A) = (E, Serving, head=H_A, base=H1, writer=A)` after A's confirmed baseline; H_A names this E, exact snapshot set/digest/sequence.
- `T(X) = (E+1, Recovering, head=null, base=X, writer=null)` after transfer, where X is the selected old head or old base. `S_B(E+1,H_B;X)` has phase Serving, B's first new-E head and the **unchanged frozen base X**.
- `I_A`, `R_A`, `Q_A(reason,stage)` mean valid durable intent, claim receipt, and quarantine witness, all bound to the exact attempt. Receipt existence proves a claim, **not** baseline readiness. A crash does not magically write Q. A serving writer fenced by a transfer need not retroactively get an S2 startup-failure Q; retain its receipt/root, then require S6 classification evidence.

All transfers use exact epoch/revision/ETag, require successful control `OK` plus identical CAS/readback, and occur while the indicated barrier arrival is acknowledged. A raw Blob head If-Match conflict is HTTP **412**, but it is **not** the public REST response. A's archive error wrapper rechecks ownership, so a failed publication normally surfaces **503 `writer_authority_unavailable`** [AUTH, BACKUP]. A committed data mutation whose final acknowledgement check detects transfer surfaces **502 `write_outcome_unknown`** [WIRE, BACKUP]. Do not accept connection reset as a substitute for these codes: park shutdown until the pending HTTP response is collected.

For a deterministic post-transfer probe, let the pending operation perform its next authority check, or unpark the monitor and observe `writer_fenced`, while shutdown remains parked; only then assert new A reads/writes and `/ready` return **503 `writer_authority_unavailable`**. A stale local `/ready=200` before any recheck is not a storage-fencing failure. B's successful probe is GET `/ready` **200**, GET seed vector **200**, and a designated PUT vector **204**, all with `x-vlite-epoch=E+1`; suppress automatic B archiving until the authoritative snapshot comparison finishes.

**Erratum (2026-12-02).** A successful `PUT /v1/vectors/{id}` answers **204** No Content with an `ETag` (`put_in` in `src/server.rs`), not 200. This section's PUT successes (B's probe above, B02 and A02) now say 204; S3's rule 3 reads them the same way.

**Site placement contract:** enum membership alone is not a reachable hook at this base. Decision 22(d) freezes the eleven barrier-site placements in this section: S2d owns startup, restore, claim and local I/O; S3(d) owns `before-head-cas`, `after-upload-before-response` and `after-first-head-before-ready`. The placements are: `before-head-cas` immediately before the conditional head write using its already-captured observation; `after-final-authority-check-before-ack` after the **last** authority verification (and applicable local guard) of the selected response; `after-commit-check-before-local-mutation` after the pre-commit verification, before engine changes; `before-local-flush` before old-attempt persistence; `before-backup-state-write` after that update's local state guard, before its atomic write; `during-restore-replay` once per verified archived checkpoint, before its batch applies (decision 22 addendum (iv); this replaces the earlier "once per applied frame before final restored witness"), with injection occurrences counting writes within their phase. For this plan `after-upload-before-response` is **after payload upload, before final publication authorization/head confirmation**, not after a claimed successful response. Any deviation requires re-freezing with the coordinator, including its expected public result, not broadening to arbitrary 2xx/5xx. `after-first-head-before-ready` is before applying the first receipt to the latch.

**Decision 22(h):** `after-claim-before-first-head` has two ordered placements with one site identity (scope, nonce, E):

1. S2d pre-bind: in startup, after the claim receipt and the `claim.json` publication (decision 26 I-1), before the data listener binds. B04, R01 and R02 arm it after `wait-attempt` and before `continue` (the go gate refuses every other op before `go`, and the site exists only after `go`), so their `@1` is this occurrence and no listener exists.
2. S3 (d) post-bind worker: the first statement of `Runtime::initial_base` while the baseline is unconfirmed, before the run slot (`cf82a265`). A01 arms it after bind, so its `@1`-since-arm is this occurrence, and a POST run can then publish the first head. Superseded for A01 by decision 22 addendum (i) (2026-12-02): an arm after bind can miss this worker occurrence, so A01 pre-arms `@2` before `continue`; the pre-bind occurrence passes as `@1` and the worker's parks as `@2`. There is no worker gate.

Occurrence counting stays "since arm". The enum is unchanged and the eleven sites stay frozen.

Every `@1` below is occurrence 1 of the exact site since arm. `@2` replay means a base with at least two verified archived checkpoints (decision 22 addendum (iv)); assert those checkpoints exist before arming. Committed frames alone do not create replay occurrences.

| Scenario id | Processes A/B and epochs | Barrier(s) armed, occurrence | Action while parked | Exact expected HTTP/refusal, authority and witnesses | Invariant proved |
|---|---|---|---|---|---|
| B01 head loses to T | A serving E; B E+1 | A `before-head-cas@1`, archive task/null request; monitor+shutdown parked | Transfer using A's control host from current H_A; wait exact T(H_A); resume A, then start B | Old head PUT gets Blob 412; archive-trigger is control `OK`, not HTTP success; archive failure event `writer_authority_unavailable`, or public run **503** with that code if the HTTP snapshot path is deliberately selected. Before B: exactly T(H_A), no A head change. After B: S_B(E+1,H_B;H_A), A probes 503; R_A retained, no startup Q invented, R_B exists/Q_B absent. Unselected old uploads remain inventory debt. | S2 isolated attempt; S3 authority-only publication; S5 T freezes selected base; S6 late uploads do not resurrect authority. |
| B02 final-check residual | A serving E; B E+1 | A `after-final-authority-check-before-ack@1` on selected PUT; park monitor+shutdown **before** dispatch | At arrival local commit and last check are complete; transfer to T(H_A); publish B baseline; release A without rechecking A first | Selected A PUT **204**, header E, may arrive **after T**. This is the explicitly permitted residual, not a zero-stale-ack test. Authority remains S_B(E+1,H_B;H_A); the tail vector is absent on B (**404**). After monitor runs, A probes 503. R_A/R_B remain, no fabricated Q. | S2 tail-loss boundary; S3 final-check limitation; S5/P head safety, not platform exclusion or ACK linearization. |
| B03 restored loses claim to T | A prepared E; B E+1 | A `after-restore-before-claim@1` | Transfer R(E) -> T(H1); release A; start B | A startup exits nonzero, no data listener/HTTP; claim maps to **409 `writer_authority_conflict`** in structured startup error (not an actual HTTP reply). No second read/re-claim. I_A, restored witness then Q_A(`writer_authority_conflict`,restored), no R_A. Before B exactly T(H1), after B S_B(E+1,H_B;H1), R_B/no Q_B. | S2 same observation for restore/claim, one-shot claim; S5 second T cannot be adopted silently; S6 no-resume. |
| B04 claim is not readiness | A claimed E; B E+1 | A `after-claim-before-first-head@1` (pre-bind); separately `@2` (the post-bind first-head worker) | Preserve C_A(E), transfer to T(H1), release; start B | **Re-frozen (see "B04 re-frozen" below the table).** At `@1`, T refuses A's start: a structured startup refusal with **503 `writer_authority_unavailable`**, after `writer_fenced` (local E, observed E+1); no listener, exit 1, the image at stage claimed with R_A and no Q_A. B04 remains the pre-bind ordering test under decision 22(e), not a synthetic HTTP status. At `@2`, A's first archive fails with `writer_authority_unavailable`, and A's probes answer **503 `writer_authority_unavailable`**. In both, head stays null until B; R_A never proves the latch open; no startup-Q requirement for an already-receipted claim. B produces R_B and S_B(E+1,H_B;H1). | No HTTP serving, no head, R_A retained. S2 receipt order; S3 decision 9/G8; S5 steps 7-9 ordering; S6 retained claimed attempt. |
| B05 late first receipt | A first head E; B E+1 | A `after-first-head-before-ready@1` before latch confirmation | Assert S_A(E,H_A) while latch closed; transfer; release receipt processing; start B | Before release A data and `/ready` 503 `writer_archive_not_ready`; first baseline publication is post-bind under decision 22(e). Receipt confirmation after T fails authority check, never opens latch; subsequent A probes 503 `writer_authority_unavailable`. Before B T(H_A), after B S_B(E+1,H_B;H_A). R_A remains; record baseline-confirmed event must not appear for A after T. R_B/no Q_B. | S3 exact current attempt receipt only; S2 ownership != readiness; S5 no route before own baseline. |
| B06 uploaded bytes are not a head | A serving E; B E+1 | A `after-upload-before-response@1`, archive task/null | Transfer T(H_A) after payload upload, before final publication authorization; release; start B | Control trigger itself `OK`; real archive fails `writer_authority_unavailable` (public snapshot variant 503, never 201). Exact T(H_A) unchanged until B; then S_B(E+1,H_B;H_A). R_A/R_B retained; unreferenced upload IDs/bytes remain charged and protected as required, zero deletes. | S3 upload/receipt distinction; S5 head freeze; S6 cleanup debt/quarantine-only. |
| B07 new request admission | A serving E; B E+1 | A `before-new-write-admission@1`, selected PUT; monitor+shutdown parked | Transfer, **unpark monitor and wait fenced event**, keep shutdown parked; release request | Selected A PUT **503 `writer_authority_unavailable`**, no new local frame. Before B T(H_A), after B S_B(E+1,H_B;H_A). A receipt unchanged/no new claim, B receipt present/no Q_B. | S3 admission obeys terminal fence; S2 no shared successor mutation. |
| B08 commit-check residual | A serving E; B E+1 | A `after-commit-check-before-local-mutation@1`; monitor+shutdown parked | Transfer; start/confirm B; release old local operation before monitor runs | A may commit into **its own** database after T, but final verification detects T: selected PUT **502 `write_outcome_unknown`**. Pin a simple valid non-group PUT so this path executes, not a reservation/busy error. Authority stays S_B(E+1,H_B;H_A); B tail lookup 404 and B sequence/hash unchanged by A. R_A/R_B retained, distinct paths; A subsequent probes 503. | S2 private resource isolation; S3 commit/ACK distinction; S5 head safety; S6 open old owner != permission to reclaim. |
| B09 flush residual | A serving E; B E+1 | A `before-local-flush@1`, selected full-durability PUT's append/sync path; monitor+shutdown parked | Transfer; start B baseline; release A's flush | Selected PUT **502 `write_outcome_unknown`** at final check. Old bytes may flush only below A's root. S_B(E+1,H_B;H_A), B tail 404 and stable sequence/content; R_A/R_B retained. A subsequent probes 503. A background-flush-only hook does not satisfy this scenario's placement contract. | S2 local-I/O isolation even after T; S3 final ACK; S6 handle retention. |
| B10 private backup-state residual | A serving E; B E+1 | A `before-backup-state-write@1` on an archive status update known to pass its local guard; monitor+shutdown parked | Hash B's own state when present; transfer/start B; resume A; collect old archive completion | A's already-authorized **local status write may finish**; no HTTP is implied by scheduler work. A's next explicit PUT is 503 after ownership verification. Authority stays S_B(E+1,H_B;H_A). A may change only `A/.../backup-state`; B's authority/head, seed data, state and receipt remain unchanged. R_A/R_B retained; no rewriting B's receipt/Q. | S2 private backup-state; S6 retained open owner is isolated, not necessarily closed; S5 late local write is not route/head publication. |
| B11 replay crash | A restoring E; fresh B E | A `during-restore-replay@2` (the base must hold at least 2 real verified archived checkpoints, decision 22 addendum (iv)) | Kill A by owned PID and wait/reap; leave its files untouched; start B with same image-root parent but new server nonce | A has **no HTTP**, no claim/receipt, I_A and partial image (intent stage); SIGKILL cannot guarantee Q_A or a final log. Authority remains exactly R(E), including revision/ETag until B claims. B chooses fresh nonce/path, restores H1, creates R_B, publishes H_B: S_B(E,H_B;H1), `/ready` 200. Partial A data never becomes B's database. S6 later classifies A with process-death/provenance evidence. | S2 crash-before-claim and fresh allocation; S6 durable closed roster/no-resume, no deletion. |
| C01 restored crash | A restored E; fresh B E | A `after-restore-before-claim@1` | Kill/reap A rather than transfer; restart via B, same parent | A no HTTP/R_A/Q guarantee; I_A, image=restored, exact database digest retained. Authority remains R(E) before B; B new nonce, R_B/no Q_B, S_B(E,H_B;H1), `/ready` 200 and seed GET 200. | S2 verified image is still never resumed; S6 crash is evidence to classify, not permission to delete. |
| R01 same-E contenders | A and B prepared E, different nonces | Both `after-restore-before-claim@1`; later winner `after-claim-before-first-head@1` | Release A, wait R_A, then release B's stale prepared claim; rerun fresh fixture with release order reversed | Exactly one claim receipt. Loser exits nonzero with semantic **409 `writer_authority_conflict`**, Q(restored), no receipt and no listener; not `writer_authority_claimed` because both captured the unclaimed version. Authority C_winner(E) before first head, then S_winner(E,H_winner;H1), ready 200. Roots/nonces differ. | S2 CAS/one-observation claim; S3 only winner opens own latch; S6 same-E loser quarantined but not retired-epoch eligible. |
| R02 already claimed start | A claimed E; B starts afterward | A `after-claim-before-first-head@1` | Let B observe claimed record | B exits nonzero `writer_authority_claimed`, semantic 409/no HTTP, no receipt. Decision 22(f) freezes refusal before allocation, leaving **no B intent/attempt/Q**; owner S2c. A remains exactly C_A(E) until released, then S_A(E,H_A), R_A/no Q_A. | S2 no second writer; distinguishes pre-read refusal from CAS loser. |
| R03 second transfer vs prepared successor | A prepared E; B prepared E+1 | A `after-restore-before-claim@1`; after first T, B same barrier @1 | A-host T to E+1; B observes/attaches; B-host second T to E+2 while B is prepared; release both | Both stale claims refuse semantic 409 `writer_authority_conflict`, Q(restored), no receipts/HTTP. Final record **(E+2,Recovering,head=null,base=H1,writer=null)**. One T per host; do not retry consumed transfer on A. Fresh replacement would need a new process/nonce, not re-claim B. | S2 one-shot preparation; S5 CR-S5-L6 startup vs second T; S6 no late resurrection. |
| N01 duplicate nonce allocation | A's first allocation retained; B's allocation collision fixture at same E and root | No nonce-setting RPC. Use B's authentic `wait-attempt` before allocation and continue | In a dedicated collision case, preoccupy B's intent name and attempt directory with a strict retained-attempt fixture for that same nonce; capture byte/tree digests; continue B | B exits nonzero **409 `writer_image_attempt_exists`**, no HTTP, on create-new intent collision (superseded by G6 (S2d): was `writer_authority_unavailable`, semantic 503). Existing intent/directory/receipt/Q bytes are unchanged; no overwrite, adoption, re-claim, or extra Q written into the occupied attempt. Authority R(E) unchanged. This is **fixture-induced collision**, not proof of two naturally repeated RNG draws. Existing `every_allocation_is_a_new_attempt_and_never_reuses_one` is the direct same-nonce allocator oracle. | S2 create-new/no-resume; S6 duplicate inventory refused. |
| F01 StorageFull download | A restoring E; B later fresh E | Attempt gate before continue; decision-22(b) one-shot download I/O fault (below) | Return actual `io::ErrorKind::StorageFull` from matching download write after at least one successful write; do not exhaust shared disk | A exits nonzero, typed error **507 `writer_image_space_insufficient`**, **no HTTP because pre-bind**; I_A, Q_A(space_insufficient code, intent), no receipt. Exact R(E) unchanged. Fault consumed; B fresh nonce succeeds at same E and reaches S_B(E,H_B;H1). | S2 decision 16a real download I/O translation, not just free-space arithmetic; S6 failed allocation retained/accounted. |
| F02 StorageFull replay | A replaying E; B later fresh E | `during-restore-replay@2` plus decision-22(b) one-shot replay write fault | At arrival arm/verify scoped replay-write fault; release; error in database/replay persistence | Same **507 `writer_image_space_insufficient`** semantic startup error/no HTTP, Q_A at last durable stage **intent** (not restored), no R_A; exact R(E) until B. B fresh nonce restores all frames and reaches S_B(E,H_B;H1). No successful restore/claim event for A. | S2 replay ENOSPC and quarantine; S6 no failed replay reuse. |
| A01 admission before baseline | A claimed E with `--archive-policy-file` and no `VLITE_ADMIN_DIR`; B not needed | A `after-claim-before-first-head@1`, armed after bind, parks the post-bind first-head worker before the run slot; then `after-first-head-before-ready@1`. B04 retains the pre-bind occurrence (decision 22h) | Issue data/read/ready and exact archive-trigger requests before baseline; release only first-head worker after observations | At C_A(E), vector GET/PUT, search, database, exact GET `/v1/admin/cloud-backup/sets`, `/ready` => **503 `writer_archive_not_ready`** with E header; exact GET `/v1/admin/cloud-backup` => **200** (12c, `writer_fence.rs:355-361`); health/diagnostics 200. Exact POST `/v1/admin/cloud-backup/run` is admitted on ownership (12a) and succeeds **201** only when its real baseline publication is allowed; its runtime comes from the archive policy (`src/server/admin.rs:423-445`). The 409 `admin_directory_disabled` occurs only in router fixtures without a runtime. While the run response is pending it must not open the latch early. HEAD-only arrival still leaves data/ready 503 until own receipt confirmation. After confirmation: S_A(E,H_A), R_A/no Q_A, ready and seed GET 200. Wrong method/path must never receive the ownership-only exemption. | S3 decisions 9,12a and assignment 12c: no baseline deadlock, handler reachable without admin dir, admission != confirmation. |
| A02 exact hard caps | A serving E; B not needed | `before-new-write-admission@1` for controlled requests, optional commit barrier for concurrent frame reservation | Configure count cap to admit exactly N further frames; in separate fixture configure byte cap to exact sum of encoded frames; submit equality then one projected-over frame, direct and grouped | Equality PUT **204**; next or projected-over PUT **503 `writer_unarchived_budget_exceeded`**, rejected frame absent locally. Record S_A(E,H_A) unchanged until archive, R_A/no Q_A. Reads 200; `/ready` uses mutation admission and returns 503 at exhausted cap. Confirm real newer snapshot receipt, then eligible next PUT 204. Explicit (0,0): baseline and reads succeed, all writes 503. | S3 D-S8-2 count+byte hard cap, no guessed size/default, atomic reservation; archive authorization separate. |

**B04 re-frozen (coordinator ruling on S3's `b14ee0a8`, point 1).** Batch 25's `configure_then_bind` installs the archive policy, whose ownership check runs before the data listener binds. So a transfer during the pre-bind park refuses A's start, and A never binds: B04's `@1` is decision 22(e)'s pre-bind ordering test applied to that order. The cell used to expect A to bind after the transfer and its first archive to refuse; that outcome is B04's `@2`, at the post-bind worker. The cell now states both oracles, and the invariant, no HTTP serving, no head and R_A retained, is unchanged. The rows are `b04_claim_is_not_readiness` and `b04_post_bind_claim_is_not_readiness` (section "S7 rows (S3)"). B04 is S3's row; other edits to this section leave its cell alone.

**Required limitations, not assertion loopholes:**

- B09 requires the foreground append/sync location and pins **502**; any background flush coverage must be an additional separately named subcase, not replace it.
- Decision 22(e): first baseline publication starts after the data listener binds, through a post-bind first-head worker, so A01 observes HTTP. B04 remains the pre-bind ordering test. Do not assert fake HTTP 503 for a closed port, add a public debug route, or claim admission is tested using only unit fences.
- F01/F02 require both the structured **507 semantic status** and persistent quarantine. At the inspected base startup errors collapse to strings [IMG], so a printed refusal code alone does not demonstrate a transported HTTP 507. No pre-bind HTTP can be returned. Decision 22(c) requires S2c's JSON startup error line to carry `status` and `code` for every typed startup refusal, for example 507 `writer_image_space_insufficient`; `writer_image_quarantined` carries the reason and the stage. A startup refusal never binds a listener. A real disk that also prevents Q persistence yields **quarantine incomplete**, not success; the injected failure must be single-use on payload I/O so witness fsync can complete.
- N01's before-allocation gate is a proposed ordering obligation, not established by the current unapplied snippet. It does not grant the driver a nonce-setting command. Retain the existing unit allocator test for an actual duplicate `allocate(record)` invocation, and require fresh A/B nonces on real restarts. A natural 128-bit collision is not a meaningful probabilistic test.
- A future archive-uncertainty extension should test 503 `writer_archive_position_unknown`, no refunded reservations, and recovery only through a fresh cut and confirmed receipt. It needs separately specified Applied/Unresolved fault cases; do not fold arbitrary authority outcomes into B06's known-transfer oracle.

**Control-host T races (S5):** B01 and R03 exercise the required production CAS through the existing control host and need no extra Barrier variants. For the reverse B01 ordering, release the old head CAS, observe exact H_A2, then issue T with that **new** observation: T must select H_A2 as base; B's baseline restores it. A stale transfer intent must return control `ERR authority_mismatch` with no CAS. CR-S5-L6's suggested `before-transfer-cas` / `after-transfer-before-seal` are **not among the eleven accepted names**, and the hook has no lifecycle seal. If a future test needs to pause T itself, add/gate variants in this same S7 control path and document the site identity separately. Do not place fake pause points in the offline phase-two driver or claim an S7 transfer reply is a lifecycle terminal seal [S5, CTL].

## 3. Harness API (STATIC: proposed support layer)

Keep all interleaving tests in the one target. The support layer is `tests\support\ha_disposable_writer\` (see S7a and S7b below). It builds on the **existing** `tests\support\ha_control\mod.rs`, not a second TCP transport. The sketch uses the implemented names, with signatures abridged; the methods marked as proposed are not implemented and belong to the rows that need them. Private production types named here are **not accessible to an integration crate today**.

```rust
type HarnessResult<T> = Result<T, HarnessError>;

fn run_case(case: &str, body: impl FnOnce(&mut Fixture) -> HarnessResult<()>);

impl Fixture {
    fn with_options(case: &str, options: FixtureOptions) -> HarnessResult<Self>;
    fn capability(&mut self, label: &str) -> HarnessResult<Capability>;
    fn spawn_writer(&mut self, label: &str, spec: WriterSpec)
        -> HarnessResult<WriterProcess>;
    fn authority_files(&mut self, label: &str) -> HarnessResult<AuthorityFiles>;
    fn init_authority(&mut self, label: &str, files: &AuthorityFiles,
        profile: WriterProfile) -> HarnessResult<Value>;
    fn show_authority(&mut self, label: &str, files: &AuthorityFiles)
        -> HarnessResult<Value>;
    fn finish(self) -> HarnessResult<()>;
    fn fail(self, reason: &str) -> Retained;
    // Proposed, for the rows: bootstrap_epoch_two (through seed-publish),
    // observe_authority, assert_authority, attempts_offline.
}

impl WriterProcess {
    fn wait_control(&mut self, deadline: Instant) -> HarnessResult<Control>;
    fn wait_listening(&mut self, deadline: Instant) -> HarnessResult<DataPort>;
    fn journal_event(&self, deadline: Instant,
        predicate: impl FnMut(&JournalEvent) -> bool) -> HarnessResult<JournalEvent>;
    fn wait_exit(&self, deadline: Instant) -> HarnessResult<ExitStatus>;
    fn wait_stopped(&self, deadline: Instant) -> HarnessResult<bool>;
    fn terminate(&self, term_grace: Duration, kill_grace: Duration)
        -> HarnessResult<Termination>;
    fn kill(&self, grace: Duration) -> HarnessResult<Termination>;
}

impl DataPort {
    fn call(&self, request: &RequestSpec, deadline: Instant)
        -> HarnessResult<HttpObservation>;
    fn begin_call(&self, request: &RequestSpec, deadline: Instant)
        -> HarnessResult<PendingHttp>;
}

impl Control {
    fn go(&mut self) -> HarnessResult<()>;
    fn wait_attempt(&mut self, expected: &AttemptExpectation, deadline: Instant)
        -> HarnessResult<ha_control::Site>;
    fn arm(&mut self, point: BarrierPoint, scope: BarrierScope,
        occurrence: NonZeroU32) -> HarnessResult<ArmedBarrier>;
    fn continue_attempt(&mut self) -> HarnessResult<()>;
    fn wait_arrival(&self, armed: &ArmedBarrier, deadline: Instant)
        -> HarnessResult<()>;
    fn release(&mut self, armed: &ArmedBarrier, deadline: Instant)
        -> HarnessResult<()>;
    fn disarm(&mut self, armed: &ArmedBarrier) -> HarnessResult<()>;
    // Proposed, for the rows: park_monitor_and_shutdown, trigger_archive,
    // transfer_once, and an inject-storage-full (D7) wrapper.
}
```

`WriterProcess` owns the child through its `ChildCell`, the one place that signals or reaps it. It also owns the stdout and stderr drains, the exit watcher, the stdout protocol state, the stderr journal capture and the capability. `wait_control` hands out its one `Control`, which owns the client, the announced site and the ledger the fixture reads. An `ArmedBarrier` names its run, so it cannot act on another child's control. `PendingHttp` owns an already-started worker; `finish(deadline)` joins it and returns exact status/code/headers/body, not success-on-timeout. Deadline values passed to the std client remain inside its supported bounds.

**Witness adapter:** decision 16b's `AttemptView` should expose bounded strictly decoded identity, base, image stage/restored digest, optional claim receipt, optional quarantine (including reached stage/reason), and explicit Missing/Invalid/Unreadable states. Never map unreadability to absence. Verify every cross-file identity, path containment, nonce, E, receipt epoch/writer and base digest; use metadata-only reads, no database open or resume. Current witness types are private to the server and its `witness` module; simply declaring a reader `pub(crate)` does **not** expose it to `tests\*.rs`, which are separate crates [IMG]. The owner must provide a shared offline source module importable by `tests\support`, or choose complete structured `writer_image_receipt` / `writer_image_quarantined` log events. Neither named log event nor an `AttemptView` implementation exists at this base. Do not widen a data route or the public serving API for this.

For after-kill cases, logs alone cannot prove files absent/preserved: use offline typed/metadata evidence. Take closed or barrier-stable snapshots to avoid reading between receipt create and image atomic rename; contradictory evidence must fail or be explicitly incomplete, not be retried until a nicer state appears.

**Fault adapter accepted by decision 22(b), not implemented at the inspected base:** the base protocol exposes no download/replay StorageFull injector; `inject_free_bytes` is private in-process state, and nonce queuing is `cfg(test)` thread-local [IMG]. S2d owns the accepted `ha-fault-barriers`-only, authenticated one-shot `inject-storage-full` operation with an exact announced site, phase (`download-write`/`replay-write`) and positive write occurrence. It may affect only that child's already-owned attempt payload paths, returning the real Rust `StorageFull` error through the normal I/O mapping. It cannot change authority, paths, nonce, receipts or fence state. Journal arm/consume without secrets. Reject duplicate/late/mismatched injections. A default-build test checks that the command is unknown, and `graph_build_boundary` keeps the feature out of release (D-S8-1). This is an explicit S2d/HOOK protocol extension dependency, **not** a command `Client` can call at the inspected base. A plain low-free-space override is useful additional coverage but cannot satisfy F01/F02.

**Error and cleanup rules:**

- Preserve `ha_control::Error::{Io,Timeout,InvalidInput,Protocol,Remote}` and contextualize with case/child/site/command ID, **never token**. Parse `OK` JSON into strict harness DTOs; enforce epoch, CAS/readback equality and witness bindings instead of treating `OK` as enough. Remote errors remain exact codes. Never retry `go`, continue, archive trigger, transfer, release or a data mutation after a lost response.
- A release succeeds only when the registry acknowledges resume; disarm in a cleanup guard is not a successful release assertion. Park monitor/shutdown before dispatching vulnerable work. Observe `park_point_entered` where necessary; `park` sets a scheduling flag, not proof an in-flight check was revoked. Before a residual-window scenario, ensure no earlier recheck remains in flight.
- Explicit `finish` disarms owned barriers, unparks tasks, terminates/reaps only owned children with a bounded TERM-to-KILL fallback, joins all drains/request workers, closes clients, removes capabilities, and cleans exact owned containers. Propagate cleanup errors, even after functional success.
- Drop during panic must not panic or block for a full command timeout per arm. Prefer immediate owned-PID termination/reap to serial 35-second disarms, then join drains; record cleanup failures. Preserve the original panic and an independent cleanup-failure diagnostic. Unresolved transfer means retain the emulator/container context until the child is reaped; never assume timeout cancelled an in-flight CAS [HOOK].
- On failure, after reaping, retain the fixture root outside the checkout with a manifest of exact owned containers and sanitized evidence. Remove credential files/control capabilities before packaging, include no raw key/token/request-frame bytes, and fail if sanitization cannot be demonstrated. Success removes only the owned temporary tree. CI copies sanitized evidence to its existing artifact directory before deleting containers; failure must not accidentally trigger TempDir auto-removal before evidence retention. Retained fixture data is intentional failure evidence, not a live process.

## 4. Dependencies and what is runnable at this base (STATIC)

| Dependency | Concrete missing/available item and evidence |
|---|---|
| D0 bootstrap | CR-S5-S2b init profile flag + immutable creation record/seed publisher admission + decision-20a safe E=1 -> E=2 control attachment. Authority CLI currently allows only installation/scope/lineage, target and key [WIRE:47-95]. Production managed creation is not made reachable by this report. |
| D1 S2c | Exact-base restore to private attempt, one captured observation, one-shot claim, receipt/quarantine on failed start, private backup state, CR-S3-1 binding/ledger installation, typed 507 and base-missing refusal. S2R explicitly says pending; binary line 888 still refuses before startup. |
| D2 S2d | `start` before all early binds; server-generated site shared with S2; announce/continue and real store attachment; all selected barrier **call sites**, generated request IDs threaded where applicable; archive-trigger polling under real busy/active guards; monitor/shutdown park points. HOOK owner snippets are unapplied; REG's enum alone is not wiring. |
| D3 S3(d) | Capture cut under database lock, carry exact publication receipt, atomically confirm current attempt, first-head-before-ready site, log refusal/unknown and unblock initial-head worker after bind where HTTP admission is tested. S3(b) explicitly defers this and the handler cannot yet open the latch. |
| D4 S3(c) | Real engine meter at every commit/group frame, exact sealed frame-byte reservations, no refund on uncertain append, no post-claim background-mutator bypass; direct/group commit and local-flush site placement. S3 CR-S3-1 item 3 still references this future slice. |
| D5 decision 16b | Shared typed offline reader/AttemptView or complete receipt/quarantine events plus offline crash-file inspection, without public route [S2I section 7; IMG visibility]. |
| D6 S6 wiring | Trusted intent/closed-roster/process/protection/upload inventories, durable classification backend and exact readback, no-resume history, quarantine-only gates, atomic capacity admission before download, H-S2/H-S3/H-Integrator/H-S7. Core unit ports are not production adapters [S6]. |
| D7 fault contract | Decision 22(b) accepts one-shot real download/replay StorageFull injection, owned by S2d; decision 22(c) requires typed JSON startup status/code, owned by S2c. Neither injection is in CTL's accepted commands at the inspected base. |
| D8 platform | Linux/Unix for verified control capability files; no Windows real-binary activation with this protocol [CTL:69-78]. |

**Status (2026-12-02; the D0-D8 rows above are kept as written at their base).** The S7/S8 gap audit (pool `c4c34fb9`, report on `2bc99d57`, G13) found these absence statements stale. HA batch 19 (`57a30379`) contains:
- D0: the profile-aware `authority init/show`, which carries the init profile flag;
- D1: the S2c core startup (one observation, early claimed/no-base refusals, a capacity plan before allocation, one claim, the exact receipt, typed startup errors);
- D4: the S3 (c) meter, installed at restored C0;
- D5: the offline `AttemptView` reader.
S2d (control, call sites and the attempt-bound runtime) is on the S2 branch and batch 20. Still open: seed-publish (D0), the wire `inject-storage-full` command (D7), the N01 ordering and A01 rendezvous of decision 22 addendum (i)-(ii), and S6 slice C, B2 and E (D6). The scenario rows below stay BLOCKED under 22(g) and decision 29 until their dependencies land.

| Scenario(s) | Needs | Base status |
|---|---|---|
| B01 | D0,D1,D2,D3,D5; D6 for cleanup-debt assertions | BLOCKED, no reachable disposable/hot-path hooks. |
| B02 | D0,D1,D2,D3,D5; D4 for metered commit coverage; D6 for old-owner classification | BLOCKED; expected post-T 200 is a residual oracle, not a safety fix. |
| B03 | D0,D1,D2,D5; D6 for classification | Runs, with its D6 classification portion INCOMPLETE (see "B03, C01 and B11: attempts that never claim"). |
| B04 | D0,D1,D2,D3,D5; D6 | BLOCKED at the inspected base; decision 22(e) fixes this as the pre-bind ordering test. |
| B05 | D0,D1,D2,D3,D5; D6 | BLOCKED. |
| B06 | D0,D1,D2,D3,D5,D6 | BLOCKED at the inspected base; decision 22(d) freezes the exact hook placement. |
| B07 | D0,D1,D2,D3,D5; D6 | BLOCKED. |
| B08 | D0,D1,D2,D3,D4,D5,D6 | BLOCKED. |
| B09 | D0,D1,D2,D3,D4,D5,D6 | BLOCKED; foreground flush call site required. |
| B10 | D0,D1,D2,D3,D5,D6 | BLOCKED; private backup-state runtime not wired. |
| B11,C01 | D0,D1,D2,D5,D6 | Both run on the seeded base, with their D6 history and capacity portions asserted and their classification portions INCOMPLETE (see "B03, C01 and B11: attempts that never claim"). |
| R01,R02 | D0,D1,D2,D3,D5; D6 for same-E quarantine eligibility | Both run, without their D6 portions (see "R02, the seed-publish bootstrap and S3's first tranche" and "R01 and R03: same-E contenders and a second transfer"). |
| R03 | D0,D1,D2,D5,D6 | Runs, without its D6 portion (see "R01 and R03: same-E contenders and a second transfer"). |
| N01 | D0,D1,D2,D5; D6 for duplicate classification | Runs, with its D6 history portion asserted and its classification portion INCOMPLETE (see "N01: an occupied attempt is refused and kept"). The collision is fixture-seeded, not natural RNG evidence. |
| F01,F02 | D0,D1,D2,D5,D7; D6 for accounting/classification | BLOCKED; cannot substitute the in-process free-space injector for real I/O failure. |
| A01 | D0,D1,D2,D3,D5; decision-22(a) oracle and decision-22(e) post-bind scheduling | BLOCKED; ownership-only admission core exists, real claimant baseline flow does not. |
| A02 | D0,D1,D2,D3,D4,D5 | BLOCKED as real-process hard-cap test. |
| REG/CTL core unit tests; IMG allocator duplicate and witness/root tests | Existing `writer_authority::barrier` / `writer_authority::image` unit modules | **RUNNABLE NOW** as local unit tests (Windows private binder/degraded-root subset only); **not executed here**, not two-process proof. Linux additionally covers Unix capability/root checks. |
| Existing AZ1/AZ2 ignored legacy targets | A separately running loopback Azurite and feature `server` | **RUNNABLE NOW** as existing legacy regression scenarios, not this new harness; not executed here. |
| Existing disposable fence/router unit admission tests | S3(a)/(b)/(b2) in `writer_fence` and wiring tests | **RUNNABLE NOW** as fixture-only/unit router checks; not real disposable startup or S3(d) integration; not executed here. |

Every process row additionally needs D8. No complete eleven-site disposable **process** scenario is RUNNABLE NOW. S5 lifecycle suffix completion, reader replacement or destructive cleanup are not proven by a successful controlled transfer. For D6 assertions supply an explicit complete no-reader proof for this no-reader fixture; an empty configured reader list alone is not that proof. Without D6, record isolated roots and zero observed deletions only; label the S6 integrated portion incomplete rather than manufacturing a receipt.

Decision 22(g) assigns S7 implementation only after S2d, S3(d) and the S6 wiring land: the new `tests/ha_disposable_writer_azurite.rs` target has individually named ignored tests and uses section 5's CI changes (60-minute job, 45-minute run step, feature only for the new target).

## 5. CI integration (STATIC: exact proposed changes, not applied)

Keep the existing target list order and add one target; use the feature only for the new target so current legacy regression binaries retain their ordinary `server` build. Raise the **job** limit to 60 minutes and run-step limit to 45 minutes. Existing reported baseline is about 15 minutes [PRD decision 7]; this is an initial scheduling allowance, not a measured S7 duration or permission for timing-based assertions. Budget S7 to 12 minutes including bootstrap/cleanup, with about 15 minutes left for install/legacy variance. If measured runtime exceeds this, fail and revisit with evidence, not automatic retries.

```yaml
ha-azurite:
  # Existing needs/if/runs-on unchanged.
  timeout-minutes: 60                 # was 40
  env:
    HA_AZURITE_TARGETS: cloud_backup_azurite gateway_azurite reader_apply_azurite writer_authority_azurite ha_chaos_azurite ha_disposable_writer_azurite
```

Replace only the build-step command block with:

```bash
set -euo pipefail
read -ra targets <<<"$HA_AZURITE_TARGETS"
legacy=()
for target in "${targets[@]}"; do
  if [ "$target" != ha_disposable_writer_azurite ]; then legacy+=("$target"); fi
done
cargo test --locked --features server --no-run "${legacy[@]/#/--test=}"
cargo test --locked --features server,ha-fault-barriers --no-run \
  --test ha_disposable_writer_azurite
```

In the existing run step set `timeout-minutes: 45`, and replace the single cargo invocation **inside the unchanged loop** with:

```bash
features=server
if [ "$target" = ha_disposable_writer_azurite ]; then
  features=server,ha-fault-barriers
fi
cargo test --locked --features "$features" --test "$target" \
  -- --ignored --test-threads=1 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
```

Preserve `set +e` for the whole loop, `PIPESTATUS[0]`, count extraction from `test result`, **nonzero passed** requirement, per-target rows, `$GITHUB_STEP_SUMMARY`, and aggregate failure at the end. No retry or `|| true` around cargo. Each matrix row/subcase must become an individually named ignored test, so one failure does not hide remaining cases and the pass count has useful meaning. Mark process tests with both `server` and `ha-fault-barriers` cfg requirements; do not accidentally compile an empty target in its selected CI lane. Add a static expectation of the registered test names/count once implementation settles; target-level nonzero count alone cannot detect omission of ten barrier cases.

Keep npm's pinned 3.38.0 install/version assertion, owned emulator PID trap, clean environment, endpoint, fixed chaos seed, runtime runner and per-target summary logic unchanged. S7 should derive its fixture root from `TMPDIR` and copy sanitized failure evidence into `$RUNNER_TEMP/ha-azurite-logs/ha_disposable_writer_azurite/`. If introducing an artifact-directory variable, set it only for that child process; do not relax inherited-VLITE cleanup. Extend log sanitization/artifact packaging to this subdirectory and exclude capability/key files outright. Existing sed patterns cannot be assumed to recognize a random raw control token.

Do not pass `ha-fault-barriers` to Docker release/published builds, live S8, or production images. Keep `tests\graph_build_boundary.py`'s test-only feature exclusion and release defaults [PRD D-S8-1]. Update misleading S8 qualification-image comments when implementing S7, but this report changes no source/comments. The full integrated compile check, once owners land wiring, is `cargo check --locked --features server,ha-fault-barriers --tests`; it proves type/build compatibility only, not the matrix.

## 6. Risks, flake controls, uncertainties and validation (STATIC except executed ledger)

### Synchronization and failure containment

- **No sleeps as synchronization.** Arm before continue/dispatch, wait exact arrival, capture authority observation, perform T, verify exact readback, release and await resume. Use channels, explicit journal predicates, process-exit watches and bounded HTTP completion. A bounded readiness probe may poll an external condition, but elapsed time alone never proves a scheduling order. Existing AZ1/AZ2 polling/sleeps and the emulator startup loop are not the S7 interleaving protocol.
- **Absolute monotonic deadlines.** Suggested control command server wait is 10 seconds, never above 30; client 35 seconds; pre-listen/attempt gate work must finish inside the server's 30-second gate; each steady-state case 60 seconds, restore/crash case 90 seconds, hard target watchdog 12 minutes. A clock budget is not an RTO claim. Parallelize stdout/stderr drain and outstanding HTTP with the driver, not scenario tests. An outer watchdog must terminate/reap children and package evidence even if a fixture wait wedges.
- **One-shot semantics.** Transfer is consumed even when rejected after dispatch begins. Distinguish `authority_mismatch`, `authority_cas`, `authority_readback`, `readback_changed`, and `transfer_unresolved`; no retry after a lost reply. Exact readback before B starts prevents B's claim from racing the hook's readback and producing an expected-but-misclassified changed record [CTL].
- **Port races.** Both control and data listeners bind `127.0.0.1:0` themselves; parse their stdout, never pre-bind/drop/reuse a selected port. Verify only loopback URLs with valid ports and child PID correlation. Do not interpret a different child's LISTENING line as readiness. CI's fixed Blob port 10000 remains job-owned; fail clearly if occupied or if emulator health/version differs.
- **Independent event capacity.** Limit concurrent control waits well below the server's 16-worker bound; one pending wait must not exhaust release capacity. Std client uses independent connections and 128-KiB reply bound; server frames are 16 KiB [CLIENT, CTL]. Reject oversized/malformed output instead of allocating unbounded memory. Keep logging from blocking stdout/stderr drains.
- **No hidden monitor race.** `park` delays future scheduling, not an in-flight store check. Establish/observe its gate before releasing the commit/final-check window; do not declare fencing impossible merely because the flag was set. Keep shutdown parked only while collecting exact responses, then unpark or reap promptly before gate expiry.
- **No live database opens by the harness.** Read witnesses and closed-file metadata offline. Inspect vector absence and sequence through B's real HTTP surface; do not call `Database::open` on B's file to check it. For hash stability, use a closed/barrier-stable snapshot or metadata designed for this purpose; a concurrent raw hash is not a coherent state proof.
- **Replay corpus.** A plain snapshot with no checkpoint tail cannot reach `during-restore-replay@2`. Build a real archived chain, pin exact head/index/manifest/sequence, and validate the fixture before attempting a kill. Never wait for a nonexistent second frame and relabel timeout as crash coverage.
- **Space faults.** No filling host disks, global quotas, shared tmpfs changes, or treating EFBIG/permission denial as ENOSPC. Single-use scoped I/O injection demonstrates error-path translation, **not** physical disk exhaustion under real ACA load. S8 production-only capacity measurements remain independent.
- **Cleanup ordering.** Kill/reap old owners before container deletion; do not treat a higher E as proof handles closed. Preserve every partial allocation/intent for classification during assertions. Never call retention/collect as fixture cleanup; delete exact owned emulator containers only after assertions/evidence extraction. Cleanup failure changes the overall result to failed/incomplete, even if functional assertions passed.
- **Quarantine-only is not zero local writes.** B08-B10 intentionally allow old private mutations after T. Their failure condition is a changed successor database/state, authoritative head, reused identity, improper eligibility, or destructive cleanup, not any old-root mtime change. Keep base/head/pin protections and late-upload debt in S6 assertions [S6].

### Open contracts to settle before calling the design implemented

Decision 22(a) settles the A01 oracle that was open at the inspected base: with `--archive-policy-file` and no `VLITE_ADMIN_DIR`, exact POST `/v1/admin/cloud-backup/run` is ownership-admitted (12a) and returns 201 once baseline publication is allowed; a pending run never opens the latch. Its runtime comes from the archive policy (`src/server/admin.rs:423-445`). Exact GET `/v1/admin/cloud-backup` returns 200 (12c, `writer_fence.rs:355-361`), while vector GET/PUT, search, database, `/v1/admin/cloud-backup/sets` and `/ready` return 503 `writer_archive_not_ready` with the E header; health and diagnostics return 200. A wrong method/path gets no exemption. The 409 `admin_directory_disabled` occurs only in router fixtures without a runtime, not this integrated A01 setup.

Finalize S2d's attach-before-gate/bootstrap ordering, request-site propagation and offline AttemptView visibility. Implement the placements frozen by decision 22(d), the post-bind first-head worker from 22(e) and S2c's typed JSON startup refusals from 22(c), rather than treating those contracts as open. These are concrete integration dependencies rather than reasons to invent protocol capabilities. Decision 22(b) accepts the test-only StorageFull command under S2d; it must remain impossible in ordinary binaries, with an unknown-command default-build test and the D-S8-1 build boundary. S6 needs real adapters, not just a successful `Assessment` from supplied enum evidence.

### Checks actually executed

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | `git status --short` and `git rev-parse HEAD` before report creation | Clean initial worktree; revision `eaabcdecdfcafddfd2eae2d540ed734f2e02bd3f`. Read-only repository checks, not runtime validation. |
| **EXECUTED** | Tool availability and versions | Cargo and rustc available, both 1.99.1; Node available; no `azurite` executable found on PATH. The tool/target probe returned exit 1 because optional paths/commands were absent; it was not a test failure or a compile attempt. |
| **EXECUTED** | Named-file/source inspection using view/rg | Confirmed interim binary refusal, authority-init allowlist, private witness types, actual accepted commands and missing target; static evidence only, not behavior execution. |
| **EXECUTED** | Report structural and scope checks; `git diff --check` | Passed: strict UTF-8 decode, nonempty file below 1 MiB, six requested sections, all eleven barrier names with explicit occurrences, no trailing whitespace, and only the permitted report path changed. `git diff --check` alone does not inspect the untracked report; the independent text check does. These checks validate report delivery, not the harness. |
| **STATIC / NOT RUN** | Optional `cargo check --locked --features server,ha-fault-barriers --tests` | Not run. This report-only assignment makes compile checking optional; no build/cache tree was created or shared machine configuration changed. No claim of compile success. |
| **STATIC / NOT RUN** | All eleven-site and two-process Azurite scenarios, existing Azurite suites and fixture-only unit tests | Not run. New target/startup/hook/receipt/fault integration is missing; Windows additionally fails closed for real control-file activation. These required **runtime acceptance checks remain INCOMPLETE**. Existing unit results in design docs are not transferred as this worker's passes. |
| **STATIC / NOT RUN** | Azure/ACA/live S8 | Not run, as required; not a permitted substitute for S7, no live qualification claim. |

Report delivery does not make runtime validation pass. No server/emulator process was started by this task, no temporary runtime data was created, and no credentials are included here.

## S7a implementation

**Status (2026-12-02, coordinator decision 29 amending decision 22(g)): harness infrastructure delivered and EXECUTED on Linux; no scenario row is implemented.** S7a is the support layer `tests/support/ha_disposable_writer/`, the target `tests/ha_disposable_writer_azurite.rs` holding only harness self-tests, and section 5's CI lane. No row B01-B11, C01, R01-R03, N01, F01-F02, A01 or A02 exists, as a stub or otherwise: each lands only after its D0-D8 dependencies, as decision 22(g) still requires. **PENDING (D2, harness side):** driving the real control handshake (`go`, `wait-attempt`, `continue`, barriers). S2d's server side is in HA as of `d386fc1b`: with `VLITE_HA_CONTROL`, a fault-barrier `vlite-server` prints `CONTROL_READY <port>` and holds its startup at `go` (`tests/ha_control_startup.rs`). No S7a self-test spawns a writer with `VLITE_HA_CONTROL`; one builds such a command to check its argv and environment and never runs it. The harness has no control-client method. S7a parses `CONTROL_READY`, announced sites and journal frames from synthetic input only. **INCOMPLETE:** every D6 assertion, until the S6 wiring lands. S7b (below) has since delivered the control client and its no-base self-tests. The review fixes F1-F9 amend contracts 2, 3, 5, 6 and 7 below, as marked.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/` | `endpoint` (the gate), `blob` (create, delete and probe of exactly named containers; no list call), `fixture` (`Fixture`, `Roster`, `Retained`, `run_case`), `evidence` (`SecretSet`, the secret scan, durable JSON), `capability`, `process` (`WriterSpec`, `ChildCell`, `WriterProcess`, the drains), `http` (`DataPort`, `RequestCounter`), `frames` (`FrameReader`, `Ring`, stdout and journal parsers) and `watchdog`. Std plus existing dependencies; `tests/support/ha_control` is included unchanged. |
| `tests/ha_disposable_writer_azurite.rs` | 32 individually named tests, all `#[ignore]`d, crate-gated by `cfg(all(unix, feature = "server", feature = "ha-fault-barriers"))`, so the target is empty on Windows. `EXPECTED_TESTS` is the static name and count registry. |
| `Cargo.toml` | `[[test]] ha_disposable_writer_azurite` with `required-features = ["server", "ha-fault-barriers"]`, so its lane never compiles it empty. |
| `.github/workflows/ci.yml`, ha-azurite job only | Section 5 as written: 60-minute job, 45-minute run step, the new target last in `HA_AZURITE_TARGETS`, `server,ha-fault-barriers` for it alone. In addition, `VLITE_HA_S7_EVIDENCE_DIR=$logs/ha_disposable_writer_azurite` is set for that cargo process only, and `*.capability` and `*.key` files are deleted before log sanitization. |
| `tests/ci_workflows.py` | `test_the_s7_harness_joins_the_azurite_lane_with_only_its_own_feature` pins that job wiring. |

### Contracts as implemented

1. **Endpoint gate.** `endpoint::gate` reads `VLITE_AZURITE_BLOB_ENDPOINT` and then `VLITE_AZURITE_ACCOUNT_KEY`, and nothing else. It accepts only `http://<loopback IP literal>[:<port>]/devstoreaccount1[/]`: 127.0.0.0/8 or `[::1]`, a nonzero port, no user information, query or fragment. A key, if given, must be Azurite's published development key and is never echoed. An absent endpoint refuses ("refusing instead of skipping"). Every refusal is `Kind::Gate` and names its variable. A child inherits no `VLITE_*`, `AZURE_*`, `AZURITE_*`, `IDENTITY_ENDPOINT`, `IDENTITY_HEADER`, `MSI_ENDPOINT` or `MSI_SECRET`.
2. **Containers.** The pair is `dd009-<pid hex>-<8 random hex>-data` and `-coord`. `containers.roster` (`vlite.ha-s7-roster/1`) is written durably: a private temporary file, fsync, rename, then a directory fsync. Both names are recorded as `intended` before the first create, and each outcome before the next create. 201 means created. 409 means foreign: the fixture refuses and never deletes it. Any other status means not created, and so does a call that failed before anything was sent. A call that failed after its request may have reached the emulator means unknown. Nothing proves the fixture created that container, so it is never deleted: it is retained and reported as a possible leak, in the returned error and in `possible_leaks` in `manifest.json` and `cleanup.json` (review fix F1; S7a kept it owned). Cleanup deletes only created and cleanup-failed entries, and accepts only 202 or 404. The client has no list call, and it journals every request.
3. **Tree and evidence.** The root is `$TMPDIR/dd009-s7-<case slug>-<pair id>`, mode 0700. It is created, never `create_dir_all`ed, and refused inside the checkout. It holds `logs/`, `control/`, `secrets/` and `secrets/emulator.key` (mode 0600, for later authority rows). The fixture, and so its guard, exists before the first container operation. A create error or a panic during setup therefore takes the failure path below: the evidence is retained, the secret files are removed and exactly the owned containers are cleaned (review fix F4). On success, every child is reaped (TERM, 20 s, then KILL, 10 s), the watchdog is cancelled, secret files are removed and the owned containers deleted. Only then is `remove_dir_all(root)` called; it removes a symlink, never its target. Any problem on the way turns success into a retained failure. On failure, the children are reaped first and the capability and key files removed, even if cleanup fails later. Then `manifest.json` (`vlite.ha-s7-evidence/1`) records the containers as owned at that moment, and the tree is scanned. `secret-scan.json` is written and scanned too. Only after a passing scan are the manifest, scan report, roster and logs (never a database) copied to `$VLITE_HA_S7_EVIDENCE_DIR/<root name>/`, and the copy is scanned again. Containers are deleted after packaging, and only once every child is reaped; `cleanup.json` records their final states. A final scan then covers every retained file, the late ones included, with or without an artifact copy. Its report records the phase and every path it read. The copy gets the late files (`cleanup.json`, the final roster and the final report) only if they pass, and is scanned again; otherwise it is withdrawn (review fix F7). The scan looks for the key as text and as bytes, and for every token as lowercase hex, uppercase hex and bytes, in file names and contents. A diagnostic never names a secret-bearing entry, only its redacted parent directory. Every returned or printed diagnostic is redacted, the errors added after the manifest included (review fix F2). It streams with an overlap between chunks. It fails closed on any entry that is not a regular file or a directory, on a tree with no file, and when its self-check fails: each needle planted across a chunk boundary, plus a clean canary.
4. **Capability file.** `control/<run>.capability` is opened with `create_new` and `O_NOFOLLOW`, set to mode 0600 with `fchmod`, and holds exactly `{"run","token"}`: a fresh nonzero 32-byte token and a run ID `s7-<label>-<8 hex>` (1-64 of `[A-Za-z0-9-]`). The file is then verified to be regular, 0600, singly linked and owned by the effective user. A refused `create_new` never touches the existing file. A child gets only the path (`VLITE_HA_CONTROL`). `Debug` redacts the token, and drained output is redacted before it is logged. `finish` removes the file, and so does the last handle's drop.
5. **Process guard.** `WriterProcess::spawn` installs the guard (the owned `ChildCell` and its exit watcher) before any fallible step; the self-test's injected failure fires after it. The watcher waits with `waitid(WEXITED | WNOWAIT)` and reaps under the lock that every signal takes, so a reaped PID is never signalled. If the watcher's `waitid` fails with ECHILD, something else reaped the child and its PID may be reused. The child is then lost and never signalled again. After any other failure the owner kills the child and reaps it within 5 s. Verification only observes (`observe_child`, with `WNOHANG | WNOWAIT`), and a self-test reaches a child only through its owner (`owner_of`) (review fix F3). Without a watcher, every wait reaps inline by polling `try_wait` under the lock. The drop therefore stays bounded, and a child still unreaped after it stays owned and is reported (review fix F6). stdout and stderr drain on separate threads through 16 KiB frame readers into 8 MiB private logs and a 512-frame, 512 KiB ring that reports its dropped and truncated counts. The stdout drain, the stream's single consumer, validates every stdout frame of the whole stream. The waits and `finish` surface the first violation (review fix F9, which replaced S7a's bounded event queue). `WriterSpec::legacy_local` runs the real `vlite-server` (`env!("CARGO_BIN_EXE_vlite-server")`) as `<db> --create-if-missing 2 --create-format 4 --serve-mode writer --durability full --insecure-local --bind 127.0.0.1:0`, without authority, archive, gateway, gRPC or control. `wait_listening` validates the loopback port and returns a `DataPort`. The port serializes calls and refuses a second call while one is pending. It validates each `x-request-id` as `<pid>-<next counter>`. After a mismatch, or an exchange with an unknown outcome, it refuses every later call and never resynchronizes. `terminate` sends TERM, waits a bounded grace, then sends KILL. `terminate` and `kill` reap the child, and record how it stopped and its exit status (S7b). A stop is observed with `wait_stopped`, never assumed (review fix F8). `Drop` kills at once, waits at most 5 s for the reap and 2 s for the drains, and never panics. Each fixture's watchdog (default budget 60 s) terminates and reaps every watched child (TERM, 5 s, KILL, 5 s), and its firing fails the case.
6. **Frames (synthetic only at S7a).** `parse_listening` and `parse_control_ready` accept only exact, canonical lines. `StdoutProtocol` allows one data listener and one distinct control port. S7a accepted them in any order. Review fix F9 makes the order the child's: a child spawned with a control capability announces `CONTROL_READY` before any `LISTENING`, and one spawned without never announces it. The order-free form serves synthetic frames only. It never trusts a truncated, unterminated or stderr protocol line. `parse_announced_site`, `parse_journal_frame` and `announced_site` require exact keys, a nonzero lowercase 32-hex-digit nonce, the expected tenant and E, a null request, and the expected run and PID. By inspection, these shapes match `src/server/writer_authority/barrier/control.rs` at `b417e420`: `CONTROL_READY {port}`, the journal object (`schema` `vlite.ha-control/1`, `event`, `run`, `pid`, `id`, `site`, `command`, `detail`), and `WireSite` (`tenant`, `attempt`, `epoch`, `request`). `site` is null until an attempt is announced, and `attempt_announced` carries the same site in `site` and `detail`. S7a parsed no real control frame; S7b does.
7. **Registry.** `registered_tests_match_the_static_expectation` lists the binary's tests with and without `--ignored`, and requires exactly the sorted names in `EXPECTED_TESTS`: 32 at S7a, 49 with S7b, 50 with the refusal list, 57 with R02 and its support step, 67 with tranche 2a, 72 with tranche 2b, 73 with the probe-driven capacity test, 74 with C2d's flip, 76 with request 13, 77 with request 12, 78 with request 9, 80 with request 7, 83 with R01 and R03, 84 with N01, 86 with the E=3 seeding, and 89 with B03, C01 and B11. A row lands by adding its name there.

Deviations from section 3's original sketch, which now uses these names: `Fixture::with_options(case, FixtureOptions)` and `run_case` replace `Fixture::new(case, deadline)`. `wait_listening` returns the `DataPort` rather than a URL, and `call` and `begin_call` live on it. `terminate` and `kill` replace `kill_and_reap`; by ruling, both reap the child and record its exit status (S7b). S7b adds the control client: `wait_control`, then `Control`'s `go`, `wait_attempt` (the sketch's `announced_attempt`), `arm`, `continue_attempt`, `wait_arrival`, `release` and `disarm`. It also adds `journal_event` (the sketch's `wait_event`). Still unimplemented, because they need D0-D5: `park_monitor_and_shutdown`, `trigger_archive`, `transfer_once`, `bootstrap_epoch_two`, the authority observation and `AttemptView`.

### Row requirements (from S2d)

Coordinator notes (2026-12-02) for the row implementers; they are not S7a work.

1. **A01** arms `after-claim-before-first-head` at occurrence 2 **before** `continue`. Occurrence 1 is the pre-bind reach, and the post-bind worker reaches occurrence 2 as soon as it is spawned, so arming after `LISTENING` can miss it (ruling (a) on the S2 interface's section 11).
2. S2d left two mutants alive that only a real process can kill: **J6** (seam registration after announce), which **F01** must kill, and **E2** (the binary awaits the first baseline instead of spawning the post-bind worker), which **A01** must kill. Those rows' evidence must show both killed.
3. **N01** (S2d review G6, in S2 `6fd6ff4a`, going into batch 25). A disposable start now runs in this order: the plan; the nonce and the attempt's paths, with no filesystem effect; the restore's injection registration; the announcement and the continue gate; the create-new allocation of the intent `<root>/<fp>/e-<E:020>/intents/a-<nonce>.json` and then of the directory `<root>/<fp>/e-<E:020>/a-<nonce>/`; and the restore. Neither path exists at the continue gate, and the row asserts that before it occupies them. A collision refuses the start with `writer_image_attempt_exists` (409) and keeps the occupied bytes; the start never opens, adopts or writes them. The intent is created first, so an occupied intent stops the start before it writes anything, and the whole tree stays unchanged. That is the case the scenario table's N01 row sets up, by occupying both paths. An occupied directory alone leaves B's own new intent beside it, as S2's own test asserts. Either way B binds no listener and the authority record is unchanged. The scenario table's N01 row now names it, with a note that G6 superseded its `writer_authority_unavailable` (503).

### Row requirements (from the S7/S8 dependency-gap audit)

Pool c4c34fb9 at base `57a30379`; report `reports/c4c34fb9e64247899e78d002aa8029d5/a2cd93e3529243e29c0b94bc44d52a84.md` on commit `2bc99d57`, as the coordinator relayed it (2026-12-02). It found no unowned gap.

1. The first process row is **R02**: an authentic seed and base, A parked at the pre-bind claim, and B's already-claimed refusal (B refuses before allocating). The audit's section 6(a) has the steps.
2. **N01**: S2 moves the nonce announcement before allocation. The row waits for the attempt, pre-occupies the attempt directory, continues, then asserts S2's typed refusal and byte and tree preservation. S2 has done so (review G6); item 3 of the S2d requirements above gives the refusal, `writer_image_attempt_exists` (409), and what the row asserts.
3. `during-restore-replay` is reached once per verified archived checkpoint, before its batch applies. Injection occurrences count writes within their phase, and `replay-write` counts batch writes. **B11** needs a seed with at least two real checkpoints; **F02** uses `replay-write` occurrences.
4. **B04**, **R01** and **R02** arm after `wait-attempt` and before `continue`; the go gate refuses every other operation before `go`.
5. **B10** sends no archive-status GET to a server parked at `before-backup-state-write`: the parked worker holds `Runtime::state`, and `Runtime::view` would block an async worker on it.
6. After a park timeout, the control transport currently leaves barriers armed and the parked work stuck. The control-failure disarm fix (pool f98ac2ce), which arrives through S2's branch in batch 22, makes `fail()` disarm the run's barriers. Until it lands, the fixture watchdog's kill is the backstop, and such a run fails; it never passes (S7a's `finish` and `run_case` already fail a case whose watchdog fired).
7. Bootstrap uses the authentic seed-publish path (S5 facade plus S2 CLI), not section 1's legacy seeder on a marked record. Until seed-publish lands, support code fabricates no authority JSON (S7a writes none).
8. D7 (`inject-storage-full`; pool plan 9332c024, commit 12e367e5) arrives through S2's branch in batch 22. Its control command shape is in `dd009-s2-image.md`, section "D7 control command".

### Row notes (from batch 21)

S3 (e) is in HA as of `b417e420`. As the coordinator relayed it (2026-12-02), rows will observe its archive position-unknown triggers U1-U4 and its `writer_archive_position_recovered` event.

### Startup refusals the rows assert

A start that a row expects to fail must exit nonzero without binding a data listener. Its decision-22(c) refusal line must carry exactly the expected code and status, which the harness surfaces as `Kind::Refused` with `code()` and `status()` (S7b contract 8), and the row compares both exactly. The statuses below are the ones `refusal_status` in `src/server/writer_authority.rs` assigns at HA `700a5a96`.

| Code | Status | Who refuses |
|---|---|---|
| `writer_authority_claimed` | 409 | R02's B, before it allocates (decision 22(f)) |
| `writer_authority_conflict` | 409 | B03's A, R01's loser and both of R03's stale claims |
| `writer_authority_unavailable` | 503 | B04's A at `@1`, its pre-bind park: a transfer during that park fails the archive policy's ownership check before A binds. This is B04's re-frozen `@1` oracle (the coordinator's ruling on S3's `b14ee0a8`, point 1). |
| `writer_image_attempt_exists` | 409 | N01's B (item 3 of the S2d requirements) |
| `writer_image_space_insufficient` | 507 | F01's and F02's A |
| `writer_image_base_missing` | 409 | S7b's self-test, which has no base |

The list is `ROW_REFUSALS` in `tests/support/ha_disposable_writer/refusals.rs`, with one named constant per pair. A row asserts a refusal as `assert_eq!(refusals::reported(&error), WRITER_AUTHORITY_CLAIMED.expected())`. `row_refusals_match_the_servers_refusal_lines` checks each pair against the server's own `WriterAuthority::refusal_line`, the line the binary prints, and reads that line back through the strict parser. A row that needs another code adds it to the list, so the code is checked too. S7b's self-test asserts `WRITER_IMAGE_BASE_MISSING` through a real refused start.

### Evidence ledger

Linux runs used WSL2 Ubuntu 24.04.5 LTS (kernel 6.18.58.1-microsoft-standard-WSL2, bash 5.2.21), rustc and cargo 1.100.1, `CARGO_BUILD_JOBS=4` and an ext4 target directory. Azurite 3.38.0 came from the `mcr.microsoft.com/azure-storage/azurite:3.38.0` image (package version 3.38.0). It ran as `azurite-blob --blobHost 127.0.0.1 --blobPort 10117 --skipApiVersionCheck`, on loopback only, with `VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:10117/devstoreaccount1`, no account key and no cloud credential. Target runs used `cargo test --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite -- --ignored --test-threads=1`. The base moved during the work, from `2fe62062` to `617be8f1`, `d386fc1b` and finally `b417e420`; each row names the base it ran on. Leftover checks looked at the temporary directory and at a signed List Containers call with prefix `dd009`. That call is an external check; the harness itself never lists.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red first (`2fe62062`) | The final 32 tests, against a skeleton support layer with no behaviour: 1 passed (`registered_tests_match_the_static_expectation`), 31 failed. The new `ci_workflows.py` test failed against the base `ci.yml`. |
| **EXECUTED** | Green | `2fe62062`: 32 passed in 41.75 s. `617be8f1`: 32 passed in 30.70 s, as the campaign baseline. `d386fc1b`: 32 passed in 25.37 s. `b417e420`: 32 passed in 49.17 s, and in 51.03 s on a rerun, while the Windows host's CPU sampled at 100 % from other work. After the standalone runs, no fixture root and no `dd009` container remained. |
| **EXECUTED** | Mutants on the support layer | 43 mutants. Each was written into a copy of the tree, so that cargo rebuilt, and its named tests were run. All 43 were killed at `2fe62062`, at `617be8f1` and at `d386fc1b`, the last two campaigns with every case on its first attempt. The campaign was not rerun at `b417e420`. That merge changed no file in S7a's scope and not `src/bin/vlite-server.rs`. Its source changes are in archive admission, backup policy, cloud backup and the writer fence's archive events, paths the archive-less legacy writer does not run. Each required family is covered: the roster before the second create (M01, M02), the cleanup scope (M03-M05), mode 0600 (M06; M07 for `create_new`, M08 for a fixed token), the token scan (M09-M12; M39 and M40 for secret files), counter validation (M14-M17; M18 for the pending-call hold) and drop without blocking (M19, M20). The others cover the gate (M25-M27), the child environment (M28), the guard (M21), the drains (M22), redaction (M13), reaping (M42, M43), the watchdog (M23, M41), the frames and the frame reader (M29-M34, M44, M45), the ring (M35, M36) and the registry (M37). Two notes. At `2fe62062` the runner first reported M01 and M13 as errors, because a fixture's uncaptured drop note had split libtest's `... FAILED` line; the classifier now reads the final `failures:` block, and the saved logs reclassify both as killed. The first campaign at `617be8f1` was discarded when a Docker restart stopped the emulator during its baseline. The emulator was restarted with a restart policy, the runner now reruns a case whose emulator restarted, and the campaign was run again from the start. |
| **EXECUTED** | `python tests/ci_workflows.py` | 72 tests, OK, at `617be8f1`, `d386fc1b` and `b417e420` (Windows). |
| **EXECUTED** | CI replay of the ha-azurite job | A session script, not committed, ran the job's build, run and sanitize scripts verbatim from `ci.yml`. It substituted three things only: `RUNNER_TEMP=/tmp/s7a-ci`, the already running emulator on port 10117 for the npm-started one, and toolchain 1.100.1. **Build** (`617be8f1`, `d386fc1b`, `b417e420`): the five existing targets built with `server`, and S7 with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite` (`617be8f1`, `d386fc1b`, `b417e420`): `All 2 HA Azurite targets passed.` (1 and 32 tests). No S7 evidence directory was created, and `TMPDIR` held no fixture root. **Failure** (`617be8f1`): a labelled panic was injected at the end of the `capability-file` and `data-port` cases, in the WSL copy only. The step reported `FAIL (exit 101)`, with 30 passed and 2 failed, and exited 1. Each case's copy under `ha-azurite-logs/ha_disposable_writer_azurite/<root>/` held `manifest.json` (the owned pair, the removed secret files and the reason), `secret-scan.json` (self-check passed; 8 needles for `capability-file`), `containers.roster` and `cleanup.json` (both containers deleted). The `data-port` copy also held the writer's two logs. The artifact directory held no database, capability or key file, and no run of 64 hex digits. The retained trees stayed under `TMPDIR`, with `control/` and `secrets/` empty. **Sanitize** (`617be8f1`): planted `*.capability` and `*.key` files were deleted, and a SharedKey signature was redacted. |
| **EXECUTED** | fmt and clippy | `cargo +1.100.0 fmt -- --check` and `git diff --check` were clean at `617be8f1`, `d386fc1b` and `b417e420`. At `d386fc1b` and `b417e420`, `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` on Linux finished with no warning. |
| **EXECUTED** | MSRV | At `d386fc1b` and `b417e420`, `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite` on Linux finished with no warning. CI's `native` jobs build every target on 1.89.0. |
| **EXECUTED** | Windows | `cargo check --features server,ha-fault-barriers --tests` was warning-free at `2fe62062`, `617be8f1`, `d386fc1b` and `b417e420`. Its `cfg` leaves the target empty there. |
| **STATIC** | S2d agreement | By inspection, the parsers' formats match `control.rs` at `b417e420` (contract 6). No real control frame was parsed. |
| **STATIC / NOT RUN** | macOS | Not run here; CI's macOS `native` jobs compile the target. All 18 `libc` items it uses exist in libc 0.2.191's Apple bindings, and it reads no `siginfo_t` field. |
| **NOT RUN** | GitHub's ha-azurite lane | `ci.yml` runs on pushes to `main`, pull requests and dispatch. The branch push starts no run, and none was dispatched. |
| **NOT RUN** | Azure, ACA and S8 | Never, by assignment. |
| **INCOMPLETE** | Rows, D2's harness side and D6 | No row exists. The harness does not drive the control handshake, and every D6 assertion stays incomplete until S6's wiring lands. |

## S7b implementation

**Status (2026-12-02; coordinator rulings on `a8b14447` and review plan 8f2d80bd): the control client, its no-base self-tests and the review fixes F1-F9 are delivered and EXECUTED on Linux. Still no scenario row exists.** By ruling, control-client wiring is its own S7 infrastructure step before R02, and its self-tests need no base. They cover a spawn with `VLITE_HA_CONTROL`, `CONTROL_READY` and token authentication, the go gate, and bounded `wait-attempt` timeouts. They also cover a startup refusal before any announcement surfacing through the client, and the control journal as evidence. `arm`, `continue`, `wait-arrival` and `release` exist, but R02 is the first to run them end to end; it arms after `wait-attempt` and before `continue` (decision 22 addendum). **INCOMPLETE:** every D6 assertion, until S6's wiring lands.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/control.rs` (new) | `Control`, one per controlled child, over `ha_control::Client` unchanged. `BarrierPoint` lists S2d's eleven barriers in `parse_barrier` order, each with its scope and whether it precedes `continue`. Also `BarrierScope`, `check_arm`, `wait_budget`, the `Ledger` and `ArmedBarrier`. |
| `tests/support/ha_disposable_writer/capture.rs` (new) | `Capture`: what a child's stderr drain keeps beyond its log. That is the validated control journal, bounded and with its own log, and the decision-22(c) startup refusal line. |
| `process.rs`, `frames.rs`, `fixture.rs`, `evidence.rs`, `blob.rs`, `error.rs`, `mod.rs` | The control wiring: `WriterSpec::control`, `wait_control`, `journal_event`, recorded stops, and `Kind::Control` and `Kind::Refused` with an exact code and status. The operator commands (`WriterSpec::tool`, `wait_tool`, `authority init` and `show`). The review fixes below. |
| `tests/ha_disposable_writer_azurite.rs` | 49 tests: S7a's 32, 10 for S7b and 7 for the review fixes, all named in `EXPECTED_TESTS`. Self-test children other than the server (`/bin/sh`, `sleep`, and the test binary itself for the F2 canary) are reachable only through `WriterSpec::self_test_program`. |
| `.github/workflows/ci.yml` (ha-azurite job only) and `tests/ci_workflows.py` | F5, below. |

### Contracts as implemented (S7b)

1. **Spawn.** `WriterSpec::control(&capability)` sets `VLITE_HA_CONTROL=<capability path>`, the child's only `VLITE_*` variable; the token is in neither argv nor the environment. `wait_control` waits for `CONTROL_READY` and hands out the child's one `Control`. A second request, or one for a child without a capability, is refused.
2. **Startup order.** A controlled child must print `CONTROL_READY` before any `LISTENING` (F9 below), and its startup holds at `go`. The real server journals `control_bound`, its first stdout frame is `CONTROL_READY <port>`, and no database exists before `go`. This certifies the startup order that the review found the order-free `StdoutProtocol` could not.
3. **Authentication.** The client sends the capability's run and token. A wrong token is refused `unauthorized`, and a foreign run `run_mismatch`. Both are journaled, neither reaches a command, and neither uses up `go`.
4. **Go gate.** `go` is one-shot: it is sent at most once and never retried, even after a lost reply. Before `go` the harness refuses to send `wait-attempt`, and the server refuses every command but `go` (`not_started`).
5. **Bounded waits.** A wait's `timeout_ms` is what is left of its deadline, never more than the server's 30 s bound (`SERVER_WAIT_MAX`). A wait is never sent with less than 1 ms left, so a passed deadline is refused locally. Each command's client deadline is 35 s. Without an announcement, `wait-attempt` answers `timeout` (`Kind::Control`, code `timeout`), and the run goes on.
6. **Announced attempt.** `wait_attempt` requires the reply to be exactly the expected site and to match the journal's `attempt_announced` frame. No real announcement has been parsed yet: it needs a base (R02).
7. **Arming.** `check_arm` runs before anything is sent. The four request-scoped barriers take a `Request(<pid>-<counter>)` scope: `after-final-authority-check-before-ack`, `before-new-write-admission`, `after-commit-check-before-local-mutation` and `before-local-flush`. The request must be this child's, with a canonical nonzero counter, and every other barrier takes the attempt's own site. The four startup barriers are armed after `wait-attempt` and before `continue`: `after-restore-before-claim`, `during-restore-replay`, `after-claim-before-first-head` and `after-first-head-before-ready`. `continue` is one-shot. A release succeeds only when the server acknowledges it. A release whose reply was lost stays unresolved and is never retried. An `ArmedBarrier` names its run, so it never acts on another child.
8. **Refusals.** A server refusal keeps its exact code. Suppose a command fails on the transport because the child refused its startup and exited. Then the failure surfaces as that refusal: `Kind::Refused`, with the exact code and HTTP status of the child's decision-22(c) line, such as `writer_image_base_missing` and 409. The harness waits up to 10 s for the exit and up to 10 s more for the output to drain, and says so if the drains did not finish. A wait for `CONTROL_READY` or `LISTENING` that ends at a refusal does the same. All of this is harness-side; nothing in `src` changed.
9. **Journal capture.** The stderr drain validates every `vlite.ha-control/1` frame against the child's run and PID, and keeps up to 4096 events (it counts the rest). It writes each valid frame to `logs/<label>.control.jsonl`, which the manifest names and the artifact carries. These fail the case at `finish` or `fail`: a malformed, truncated, unterminated, foreign-run or foreign-PID frame; a journal frame from a child without a capability; a second refusal line.
10. **Ledger and finish.** The ledger records the control port, `go`, the attempt, `continue` and each barrier's state. The manifest carries it with the journal's summary. A live child with an armed or release-unresolved barrier fails the case and is killed, not terminated. No self-test can arm without a base, so the first arming row is the first to exercise this.
11. **Stops.** `terminate` and `kill` reap the child, and record how it stopped (`term`, `kill` or `already-exited`) and its exit status. The first stop that settled is the one kept, and the manifest carries both. This is the coordinator's condition on the section 3 deviations.
12. **Operator commands.** `WriterSpec::tool` runs the binary's operator CLI as an owned, watched child, and keeps its whole stdout, which must hold no truncated line. `Fixture::authority_files`, `init_authority` and `show_authority` use it. A failed command is `Kind::Refused` with the code its error line names. The harness itself writes no authority JSON (audit item 7).

### Review fixes (plan 8f2d80bd)

Each fix has a named test and, apart from F5, mutants that it kills (the evidence ledger below lists them).

| Fix | Resolution | Proof |
|---|---|---|
| F1 (major) | Every container call reports whether its request may have been sent. `sent` is false only when no connection opened. An unsent create is `not-created`. A sent create whose outcome was lost is `unknown`. Nothing proves the fixture made it, so it is not owned and never deleted. It is retained and reported as a possible leak, in the returned error and in `possible_leaks` in `manifest.json` and `cleanup.json`. | `uncertain_container_creates_are_retained_and_never_deleted`. A real 409 answer is lost behind another owner's container, and a create fails unsent. The test asserts the exact request journal: there is no DELETE of the uncertain name. A probe shows that no connection means unsent and a silent peer means sent. Mutants F1a-F1e. |
| F2 (major) | A scan diagnostic never names a secret-bearing entry; it names only that entry's redacted parent directory. Every returned or printed diagnostic is redacted. That covers the reason, the problems, `describe()`, `finish`'s error, `run_case`'s failure and panic notes, and errors added after the manifest, such as a container cleanup error. | `secret_bearing_names_never_reach_diagnostics_or_stderr`. A canary child (the test binary) plants a token in a file name, a directory name or a container cleanup error, and names it in a case's error. It then fails fixtures through `fail`, `run_case` (an error and a panic) and a drop. The child asserts that the token is absent from every diagnostic returned to it, the scan's own error included. The parent asserts that the child passed, that the token is absent from the child's whole stdout and stderr, and that every path printed. Mutants F2a-F2d. |
| F3 (major) | Verification only observes: `observe_child` uses `waitid(WNOHANG \| WNOWAIT)`. Cleanup goes through the child's owner (`owner_of(pid).kill`), and the test's own reaper is gone. When the exit watcher's `waitid` fails with ECHILD, the child is lost and never signalled again. Any other failure kills the child and reaps it within 5 s. | `verification_never_reaps_and_a_foreign_reap_is_never_signalled`. A zombie is observed twice under the owner's lock and stays unreaped, and its status reaches only the owner. With an injected ECHILD the live child stays unsignalled and lost. With an injected EINVAL it is killed and reaped. Mutants F3a-F3d. |
| F4 (major) | The fixture, and so its guard, exists before the first container operation. A create error and a panic during setup, an observer's included, take the ordinary failure path. Evidence is retained, secret files are removed and exactly the owned containers are cleaned. The key file goes even when cleanup fails. | `setup_failures_and_panics_retain_evidence_through_the_fixture_guard` and `forced_second_create_failure_cleans_up_the_first`. Mutants F4a and F4b, and S7a's M39. |
| F5 (major, CI lane) | The sanitize step (`id: sanitize`, `set -euo pipefail`) works on a staged copy. It copies the logs, drops entries that are not regular files or directories, drops `*.capability` and `*.key` files, and redacts. It then fails if anything forbidden is left. The upload runs only `if: failure() && steps.sanitize.outcome == 'success'`, and uploads only the staged copy. A sanitizer failure fails its step, withholds the upload and keeps the job failed. | `tests/ci_workflows.py` pins the id, the condition, the order and the path. It failed against `a8b14447`'s `ci.yml` and passes now. A replay of the step runs on planted entries. |
| F6 (minor) | Without an exit watcher, every wait reaps inline by polling `try_wait` every 10 ms under the owner's lock. The guard's drop is bounded (5 s for the reap, 2 s for the drains). A child still unreaped after that stays owned (`owner_of`) and is reported, and every error is reported. | `unwatched_children_are_reaped_inline_within_a_bound`. A killed child is reaped as it exits, inside the 5 s bound. When a child's KILL is lost, the drop still returns within its bounds and the owner reaps the child later. Mutants F6a-F6c. |
| F7 (minor) | After cleanup, a final scan covers every retained file, with or without an artifact copy. Its report records the phase and every path it read. The copy gets the late files (`cleanup.json`, the final roster and the final report) only if they pass, and is withdrawn otherwise. | `final_secret_scan_covers_every_retained_file_with_or_without_an_artifact`: the no-artifact case, and a secret planted while the containers are deleted, which fails the final scan and withdraws the copy. `failure_retains_the_tree_outside_the_checkout_with_a_container_manifest`: the copy holds the final roster and the final report. Mutants F7a-F7c. |
| F8 (minor) | A stop is observed, never assumed from SIGSTOP's delivery. `wait_stopped` sees `WSTOPPED` without consuming it, polling every 5 ms under the lock until a deadline. The elapsed-time bounds derive from the configured graces. | `reap_is_bounded_term_then_kill` (a running child is never reported stopped), `drop_during_panic_neither_panics_nor_blocks` and `outer_watchdog_terminates_and_reaps`. Mutant F8a. |
| F9 (minor) | The stdout drain is the stream's single consumer, and it validates every frame of the whole stream. The waits, `wait_tool` and `finish` surface the first violation. The protocol depends on how the child was spawned. A controlled child announces `CONTROL_READY` before any `LISTENING`. An uncontrolled child never announces `CONTROL_READY`. The order-free form serves synthetic frames only. | `stdout_protocol_holds_for_each_childs_whole_stream`. It makes the order checks on synthetic frames, then runs scripted children: a duplicate `LISTENING` printed only after the wait returned, a late `CONTROL_READY`, and an unexpected one. `control_session_spawns_with_only_the_capability_path_and_control_ready_first` checks the real server's order. Mutants F9a-F9e. |

### Decisions taken under the coordinator's delegation

1. Refusal surfacing is harness-side (contract 8). No `src` change was needed.
2. A setup failure is a failure, so its evidence is retained. `forced_second_create_failure_cleans_up_the_first` now expects a retained root without the key file.
3. Polling `try_wait` every 10 ms (F6) and observing a stop every 5 ms (F8) are bounded observations of the real condition, which the review itself proposed for F6. They are not sleeps used as synchronization.
4. The F2 canary reruns the test binary as a child, which is the repository's child-process pattern for checking a whole stderr. The harness scrubs `VLITE_*` from every child, so the canary passes the endpoint explicitly.
5. A roster `detail` may hold raw error text. The final scan covers it and fails closed.
6. The `outstanding_in_live` finish path (contract 10) cannot be killed by a mutant today, because no S7b self-test can arm without a base. The first arming row must show it.

### Not yet

- Arm, continue, wait-arrival and release end to end: R02.
- Wrappers for park and unpark, the archive trigger, transfer and `inject-storage-full` (D7): their rows.
- A generator for the `--writer-image-capacity-file` fixture (`vlite.writer-image-capacity/1`). Its `binary_sha256` must be the SHA-256 of the exact binary spawned, and its filesystem the root's measured statfs name. It is planned for after S2's slice C2, when every disposable start needs it.

### Evidence ledger (S7b)

The environment, Azurite and the target command are as in S7a's ledger. The S7b code commit is `0c661008`, on base `b417e420`, and the commit after it changes only this document. Rows that cite `0c661008` ran on a local predecessor (`99afb189`), whose tree differs only in the indentation of two comment lines in `ci.yml`. `ci_workflows.py`, which reads that file, was rerun on `0c661008` itself. A scratch merge into `origin/mahpate-ha-batch24` (`6e2434c7`) brings in batch 22's `control.rs` (`149f0c21`: D7, and every control failure disarming the run's owned barriers) and batch 23 (`d609b886`). It ran in its own tree and target directory and was never committed. The scratch merge's full checks ran on the code as it was before two later test-only changes (see Mutants). Its green run was then repeated with `0c661008`'s code.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | Per behaviour, by mutation (see Mutants): every review fix and every S7b behaviour has mutants that remove it, and its named test killed each one. F5: the new `ci_workflows.py` expectations failed against `a8b14447`'s `ci.yml`. S7b's code and tests were written together, so there is no separate skeleton red run. |
| **EXECUTED** | Green | `0c661008`: 49 passed in 45.64 s, and in 37.87 s in a run checked for leftovers. Scratch merge into batch 24: 49 passed in 45.97 s. After each checked run, no fixture root, no `dd009` container and no harness process remained. |
| **EXECUTED** | Mutants | 95 mutants in all. 43 are S7a's, re-anchored where the code moved (M03, M19, M20, M22). 27 are for the review fixes (F1a-F1e, F2a-F2d, F3a-F3d, F4a, F4b, F6a-F6c, F7a-F7c, F8a, F9a-F9e), and 25 for S7b (S01-S25). Each was written into a copy of the tree, so that cargo rebuilt it, and its named tests were run. Every case ran on its first attempt. The first campaign killed 94; F2a survived. The fixture's later redaction had masked a scan error that named a secret-bearing entry in full, so the canary now also checks the scan's own returned error, as the F2 ruling asks. A second test-only change replaced the self-test child `tail -f /dev/null` with `sleep infinity`, because `tail` can exit by itself once its output pipe closes. After these two changes, the 11 mutants whose killers they touched (F2a-F2d, F3a-F3d, F6a-F6c) were rerun on `0c661008`, and all 11 were killed. The two changes left the killer tests of the other 84 byte-identical, and none of those 84 mutates the changed lines. So all 95 are killed on `0c661008`. Every child a run spawns carries a run tag, and after each case any process with that tag was killed by its PID. Only F6a's blocked writer and F6b's ownerless `sleep` leaked, as those mutants must. |
| **EXECUTED** | `python tests/ci_workflows.py` | 72 tests, OK (Windows). |
| **EXECUTED** | CI replay (scratch batch-24 merge) | A session script ran the job's build, run and sanitize scripts verbatim from `ci.yml`, with S7a's substitutions. **Build:** the five existing targets built with `server`, and S7 with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite`: `All 2 HA Azurite targets passed.` (1 and 49 tests), and no fixture root or container remained. **Sanitize**, on planted entries (a capability file, a key file, a symlink, a fifo and a SharedKey signature): the staged copy held none of the files, and the signature was redacted. The original logs were untouched, and the step exited 0. A directory named `secrets.key` made the step fail (exit 1), which under `ci.yml`'s condition withholds the upload. |
| **EXECUTED** | fmt and clippy | `cargo +1.100.0 fmt -- --check` and `git diff --check`: clean. `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` on Linux: no warning, on `0c661008` and on the scratch merge. |
| **EXECUTED** | MSRV | `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite` on Linux: no warning, on `0c661008` and on the scratch merge. |
| **EXECUTED** | Windows | `cargo check --features server,ha-fault-barriers --tests`: warning-free on `0c661008`. |
| **STATIC / NOT RUN** | macOS | Only CI's macOS jobs compile the target. A text search of libc 0.2.191's Apple bindings found every item the new code uses: `waitid`, `P_PID`, `WEXITED`, `WSTOPPED`, `WNOHANG`, `WNOWAIT`, `CLD_STOPPED`, `siginfo_t::si_pid()` and `si_code`, `id_t`, `mkfifo`, `waitpid`, `ECHILD` and `EINVAL`. |
| **NOT RUN** | GitHub's ha-azurite lane | Not dispatched; batch 24's CI is the coordinator's. |
| **NOT RUN** | Azure, ACA and S8 | Never, by assignment. |
| **INCOMPLETE** | Rows and D6 | No row exists. R02 is the first to run arm, continue and release end to end. The first arming row is the first to exercise the finish-time kill of a child with an outstanding barrier. Every D6 assertion stays incomplete until S6's wiring lands. |

## After S7b: the refusal list, the batch 25 merge and the row split

**Status (2026-12-02, coordinator rulings): EXECUTED on Linux. Still no scenario row exists. R02 comes next, once S2's `authority prepare-transfer` lands (see Bootstrap).** The branch merges HA batch 25 (`700a5a96`) and S2 `6988d6b7`, which wires `authority seed-publish` over S5's facade. S5's `4716f71c` changes only `dd009-s5-prefix.md`, so the branch does not take it. The code commit is `bef7e86b`. It adds the named list of the startup refusals the rows assert, with its check against the server, and prepares the support layer for a second target. This document applies the G6 ruling to section 2's N01 row.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/refusals.rs` (new) | `Refusal`, an exact code with its HTTP status; one constant per pair; `ROW_REFUSALS`; and `Refusal::expected` with `reported`, for exact `assert_eq!` comparisons. |
| `tests/support/ha_disposable_writer/mod.rs` | `s7_test!`, moved from the target, and `registered_tests`. A second target declares its tests and checks its own static list the same way. |
| `tests/ha_disposable_writer_azurite.rs` | 50 tests. `row_refusals_match_the_servers_refusal_lines` is new. `refusal_before_announce_surfaces_through_the_client` asserts `WRITER_IMAGE_BASE_MISSING` through `reported` and `expected`. |
| This document | Section 2's N01 row, "Startup refusals the rows assert" and the S7a contract 7 count. |

### Row split (coordinator, 2026-12-02)

- This branch takes 12 rows: R01, R02, R03, N01, F01, F02, B01, B02, B03, B10, B11 and C01. They cover the claim, restore and transfer races.
- S3 (`c53ed173`) takes 8: A01, A02, B04, B05, B06, B07, B08 and B09. They cover admission, receipts, commits and caps.
  - They go in a new target, `tests/ha_disposable_writer_admission.rs`, gated in-file like this one, with no `Cargo.toml` edit.
  - It loads this support layer read-only through `#[path]`. It declares its tests with `s7_test!` and checks them with `registered_tests` against its own static list.
  - It sends extension requests to this branch.
- This branch keeps the support layer, this target and the ha-azurite job's hunks. When S3's first row lands, this branch adds S3's target to the job, with `server,ha-fault-barriers` and its own evidence directory, and to `ci_workflows.py`.
- Planned after R02: S7 rows for the S8 scenario table's S8-10 (unknown outcomes) and S8-04's faults, whose Applied and Unresolved cases section 2 defers.
  - A new row ID enters section 2 only together with `VLiteS8ScenarioSuites.S7` in `deploy/azure-container-apps/ha/s8-scenarios.ps1`.
  - The reason: `s8-scenarios.test.ps1` requires the IDs in this document that match `^\| ([A-Z]\d\d) [A-Za-z]` to equal that list, in order.

### Bootstrap (ruling, 2026-12-02)

The rows reach E=2 through the real binary:
1. `authority seed-publish` gives E=1, serving, with the seed head and the seed publisher's claim.
2. `authority show`.
3. S2's `authority prepare-transfer --expected-epoch N --expected-revision R --expected-etag E`. It exists only in `ha-fault-barriers` builds. It is one shot with no retry, and an unknown outcome is reported as unresolved.
4. `show` again.

The fixture's bootstrap helper takes every expectation from `show`, never from a constant, and `show` gains the observed ETag for this. Rejected alternatives:
- S5's managed verbs: they bring control-state and slice-E machinery into writer races, and S8 covers that path live.
- `failover execute`: it needs fabricated zero-replica evidence, and it admits only unmanaged targets.
- The S2d control's `prepare-transfer`: its store is attached at the announcement, and a start on the seeded record refuses `writer_authority_claimed` before announcing.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | On the tree before the merge: `ff615997` plus this change, whose server was `b417e420`'s. `row_refusals_match_the_servers_refusal_lines` failed at `WRITER_IMAGE_ATTEMPT_EXISTS`: the server's line was `{"error": ...}`, with no code or status. `writer_authority_claimed` and `writer_authority_conflict` passed before it. `registered_tests_match_the_static_expectation` passed with 50. |
| **EXECUTED** | Green | The merged tree with the refusal list: 50 passed in 80.31 s. `bef7e86b`, with the helpers moved: 50 passed in 55.72 s. No fixture root, `dd009` container or harness process remained. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On `bef7e86b`: `cargo +1.100.0 fmt -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) and `cargo +1.89.0 check` of the target on Linux each report no warning. The Windows `cargo check --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` | 72 tests, OK. |
| **EXECUTED** | `deploy/azure-container-apps/ha/s8-scenarios.test.ps1` | 565 checks passed on pwsh and on Windows PowerShell 5.1. It reads section 2's row IDs, which are unchanged. |
| **EXECUTED** | Mutants R01-R08 and the CI replay | Run after the push. 8 of 8 mutants killed: the list's statuses and codes and a repeated entry, by `row_refusals_match_the_servers_refusal_lines`; `expected` and `reported`, by `refusal_before_announce_surfaces_through_the_client`. The replay of the job on `bef7e86b` passed both targets (`cloud_backup_azurite` 1, `ha_disposable_writer_azurite` 50) and the sanitizer check; no fixture root or `dd009` container remained. |
| **INCOMPLETE** | Rows and D6 | As in S7b's ledger. |

## R02, the seed-publish bootstrap and S3's first tranche

**Status (2026-12-03; coordinator rulings of 2026-12-02): EXECUTED on Linux. R02 is the first scenario row, and it runs without a D6 assertion.** The branch merges HA batch 27 (`43222806`) and S2 `449725ac`, which adds `authority prepare-transfer` (barrier builds only) and the ETag in `init` and `show`. After this section's evidence it also merges HA batch 28 (`8d2c7cd5`, in `5af435e7`), which puts S3's section after this one; the ledger's last EXECUTED row checks that merge. This step adds the bootstrap of the ruling above, R02, and S3's requests 1, 2, 5, 8, 11 and 14 with request 9's readers ("Requests to S7a" in S3's section). It also runs the control's transfer and the finish-time kill end to end for the first time. The code commits are `fd8b494a` (the support tranche, before the merges) and `c5711bf8` (R02, the two self-tests below, the installation fix, the transfer's guards and the signal record).

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/bootstrap.rs` (new) | Strict parsers: `AuthorityView`, with `Head` and `Phase`, for `authority show`; `Observation` and `Transfer` for a transfer's `{"cas","readback"}`; `SeedReceipt` for `seed-publish`. Pure checks: `staged_receipt`, `check_seeded` and `check_transferred`. `Fixture::seed_publish`, `show`, `prepare_transfer` and `bootstrap`, each a real child of the binary. `SeedPublication::database()` is the staged `.vlite` that H1 publishes. |
| `tests/support/ha_disposable_writer/image_root.rs` (new) | `tree`, a snapshot of an image root's names and exact witness bytes. `attempts`, the server's offline `read_attempts` for one authority's identity, lineage and epoch. |
| `frames.rs`, `capture.rs` and `process.rs` | The server's structured stderr events (request 5): `LogEvent`, and `wait_event`, `wait_event_from`, `event_cursor` and `events_after_exit` on `WriterHandle` and `WriterProcess`. They replace `wait_log_event`. Each child's evidence summary adds `log_events` and `log_missed`. `ChildCell::signals` records every signal delivered to a child, and each process's manifest entry carries it as `signals`. |
| `fixture.rs` | `PolicyOptions` and `Fixture::authority_files_with` (request 11). The installation ID is now 16 lowercase hex digits; contract 1 says why. |
| `control.rs` | `Control::prepare_transfer` (request 2), recorded in the ledger as `transfer`. |
| `refusals.rs` | `WRITER_AUTHORITY_UNAVAILABLE`, 503 (request 14). `ROW_REFUSALS` holds six pairs. |
| `tests/ha_disposable_writer_azurite.rs` | 57 tests. New self-tests: `bootstrap_checks_refuse_any_single_field_mismatch`, `seed_publication_prints_its_staged_receipt_and_show_reads_it_back`, `log_events_are_kept_in_order_bounded_and_complete_only_after_exit`, `image_root_tree_keeps_every_name_and_witness_byte_and_refuses_links`, `finish_kills_a_child_parked_at_an_outstanding_barrier` and `control_transfer_is_conditioned_one_shot_and_read_back`. The row: `r02_an_already_claimed_start_is_refused_before_it_allocates`. `control_journal_is_captured_into_evidence` checks the two new summary counts, and `terminate_and_kill_reap_and_record_the_exit_status` the signals. |
| This document | Section 2's PUT erratum, the 503 row in "Startup refusals the rows assert", R02's row in section 4, the S7a contract 7 count, and the refusal list's mutants and replay, now executed. |

### Contracts as implemented

1. **Bootstrap.** `Fixture::bootstrap(label, &files)` runs four owned operator children: `authority seed-publish`, `authority show`, `authority prepare-transfer` and `show` again. It leaves R(2) with H1 as its base.
   - The seed publication gets a fresh 16-byte hex seed ID, a private (0700) `seed-staging` directory under the authority's files, and `SEED_DIMENSIONS` (3). The receipt it prints must equal the one it staged.
   - `check_seeded` requires the fixture's installation and scope, the `disposable-v1` profile, E=1 and the receipt's epoch, phase serving with a writer present, no base, and the receipt's head.
   - The transfer takes its expected epoch, revision and ETag from the `show` before it. A `show` without an ETag is refused before anything is sent. The transfer is sent once and never retried. S2's refusals (exit 1: `authority_read`, `authority_mismatch`, `authority_cas`, `readback_changed`) and its unknown outcome (exit 4, `transfer_unresolved`) come back as `Kind::Refused` with that code and fail the bootstrap.
   - `check_transferred` requires the CAS to equal the readback; the same identity, lineage and profile; the next epoch, recovering; no writer and no claim time; no head; the seeded head (else its base) frozen as the base; a new revision and a new ETag; and `show` reading back exactly the CAS record and ETag.
   - The parsers refuse a missing or an unknown field. They check set IDs, digests, revisions, lineages and writer IDs by their exact formats, and an ETag as 1-256 printable characters.
   - The seed's lineage is an output of the publication. Rows use `Bootstrap::lineage()`, never `files.lineage`, which only `authority init` takes.
   - The installation ID is 16 lowercase hex digits, fresh per authority. A writer's archive runtime accepts no other form (`seed_installation` in `src/server/backup_policy.rs`). `seed-publish` and the claim accept `s7-<id>`, so the first R02 run failed only at A's first head.
   - H1 holds no vectors: seed publication supports only the empty initialization. See "Rulings".
2. **Control transfer.** `Control::prepare_transfer(&current)` sends S2d's control `prepare-transfer` once, conditioned on `current`'s epoch, revision and ETag.
   - The server attaches the attempt's authority only once `continue` has released the announcement, so before `continue` the transfer is refused without sending. It then waits, at most `JOURNAL_LAG`, for the journal's `authority_attached`. A row transfers while its attempt is parked at a barrier.
   - It also requires an ETag, and `current` at the attempt's epoch and scope. A second call is refused without sending.
   - A refusal, a lost reply or `transfer_unresolved` (the CAS may still apply) is never retried. `transfer_unresolved` comes back as `Kind::Control` with that code.
   - The reply goes through the same strict `Transfer` parser, and its CAS must equal its readback. A row applies `check_transferred` to its own `show`s.
   - The ledger records `sent`, then `answered`, `refused` or `unresolved`, then `applied`.
   - It takes no deadline, unlike request 2's sketch: the client bounds every command itself (the server's bound plus a margin), and a CAS is not a wait.
3. **Events.** A server log event is a whole stderr line, never a control journal frame, that parses as a JSON object with a string `event` field.
   - A capture keeps the first 4096 in stderr order and counts any later one as missed. It also counts as missed a line that starts as an object but is truncated or is not JSON; that line still goes on to the refusal check.
   - `wait_event(deadline, name, predicate)` returns the first kept match. `wait_event_from(cursor, ...)` looks only at the events kept from `cursor`, an `event_cursor()`, on.
   - A wait fails at once when stderr has closed without a match, or once any event was missed, since that one could have matched.
   - `events_after_exit()` is the complete list, for absence and count checks. It is refused while the child runs, before its drains finish, and when any event was missed.
4. **Policy.** `PolicyOptions` sets the snapshot and archive intervals and the disposable writer's caps. The policy and archiving are always enabled, `retention_enabled` is always false and `drill_every` is 0. The defaults are a one-day interval for both and caps of 32 commits and 8 MiB. The server validates the document at every disposable start and seed publication (`read_writer_policy`); mutants P26-P28 show the seed-publish test fails on a policy the server refuses. The policy has no installation field.
5. **Image root.** `image_root::tree(root)` maps every path under a root to a directory, a JSON witness with its exact bytes, or another file by name only. A link, a special file, a witness over 1 MiB or more than 4096 entries fails it, rather than giving a partial view. It never follows a link and never writes. `image_root::attempts(files, lineage, epoch)` is the server's own offline reader (D5). Request 9's scratch copy of an attempt's database comes in the next push, readable only after that attempt's writer has exited.
6. **Refusal.** `WRITER_AUTHORITY_UNAVAILABLE` (503) is B04's A's refusal at `@1`, its pre-bind park: a transfer during that park fails the archive policy's ownership check before A binds. The coordinator has re-frozen B04 with this as its `@1` oracle (its ruling on S3's `b14ee0a8`, point 1). The pair is checked against the server like the others.
7. **Finish-time kill.** S7b's ledger left this to the first arming row, but R02 releases its barrier before finish. A live child with an armed or releasing barrier at finish is killed at once, never sent TERM, and finish fails with "still had outstanding barriers at finish, so it was killed" and retains the evidence. A parked disposable start ignores TERM: with finish's KILL replaced by TERM then KILL (mutant X05), finish waits the whole 20-second TERM grace. The manifest's `signals` (`["KILL"]`, never `["TERM","KILL"]`) is the evidence.

### R02

`r02_an_already_claimed_start_is_refused_before_it_allocates` runs section 2's row on the bootstrap. It has no D6 assertion.
- A, armed at `after-claim-before-first-head@1` after `wait-attempt` and before `continue`, parks at the pre-bind claim. The row asserts C_A(E) exactly (the claim changed the revision and the ETag), A's `writer_authority_claimed` event for its attempt, R_A bound to A's nonce, H1 and the claim with no Q_A through the offline reader, and no listener.
- B starts on the same authority and image root. Its refusal is exactly `WRITER_AUTHORITY_CLAIMED` (409), from B's PID. B exits 1; its journal shows a successful `go_gate` and no `attempt_announced`, `continue_gate` or `authority_attached`; it binds nothing and logs no claim. `show` is still exactly C_A(E), and the image-root tree and the attempts are unchanged.
- Released, A binds and confirms its baseline at E (`writer_archive_baseline_confirmed` for its attempt), and `/ready` answers 200 with `x-vlite-epoch` E. `show` is then S_A(E,H_A): serving, a new head of epoch E, and H1 still the base. The attempts are unchanged: R_A, no Q_A.
- Server mutants in a scratch copy show the row catches what it claims: no claimed check (SV1, caught at "B announces no attempt"), a write into the image root before the check (SV2, caught by the tree), and the refusal labelled `writer_authority_conflict` (SV3).

### What this push delivers of S3's requests

S3's section records the 14 answers. This push delivers requests 1, 2, 5, 8, 11 and 14, and request 9's readers, and S3's rows can start from `Fixture::bootstrap`. Request 2 takes no deadline, and the transfer needs the continued attempt (contract 2). Requests 3, 4, 6, 9's scratch copy, 10, 12 and 13 come in the next push, and 7 last.

### Rulings

1. **The seed's content (coordinator, 2026-12-02): keep the seeding epoch (E=3) for rows that need seed data.** H1 is empty, with no archived checkpoint after it. B01-B03 and B10 read a seed vector in B's probe, and B11 and F02 need at least two verified archived checkpoints in the base (decision 22 addendum (iv)). Those rows start at E=3: a disposable writer at E=2 writes the seed vectors and archives the checkpoints, then a second transfer takes the authority to E=3. That seeding step is support work for those rows, and is not in this push. S3's rows need no seed data.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | Each new test first ran against a skeleton swapped into a scratch copy, and failed for its reason. `bootstrap_checks_refuse_any_single_field_mismatch` failed at "skeleton: staged_receipt", and `seed_publication_prints_its_staged_receipt_and_show_reads_it_back` at "skeleton: seed_publish is not implemented". The event-log test, then `log_events_are_whole_stderr_json_objects_and_never_journal_frames`, failed at its first `is_log_event` assertion, and R02 at "skeleton: bootstrap is not implemented". The tree test fails against an always-empty tree (mutant I01). Against the real server, R02 first failed at A's first head: `archive_policy_invalid: installation-id must be 16 lowercase hexadecimal characters` (contract 1). |
| **EXECUTED** | Green | `fd8b494a` alone, on HA `700a5a96` and S2 `6988d6b7`: 54 passed in 61.66 s. The merged tree with R02 and the finish-time kill: 56 passed in 59.94 s. `c5711bf8`, the final tree: 57 passed in 148.19 s on a host shared with other builds, and in 77.66 s in the CI replay. No fixture root, `dd009` container or harness process remained. |
| **EXECUTED** | Mutants | 67 of 67 killed, each by its named test. P01-P28: the bootstrap's parsers and checks, the staging directory's mode and the policy. E01-E12: the event log; E06 and E09 fail at the wait's deadline. R09: `writer_authority_unavailable` listed as 409. I01-I10: the tree. X01-X06: the bootstrap's transfer epoch, the attempts' lineage, the finish-time kill (X05 survived until the signal record, and is killed by it), and `show`'s ETag. SV1-SV3: the server mutants under R02. T01-T05: the control transfer's guards and its ledger. G01-G02: the signal record. P01-P28, E01-E12, R09 and I01-I10 first ran on `fd8b494a`'s tree, and again on `c5711bf8`'s: 51 of 51 killed. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On `c5711bf8`: `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) and `cargo +1.89.0 check` of the target on Linux each report no warning. The Windows `cargo check --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` | 72 tests, OK. |
| **EXECUTED** | `deploy/azure-container-apps/ha/s8-scenarios.test.ps1` | 559 checks passed on pwsh and on Windows PowerShell 5.1. Batch 27 changed the suite, which had 565 checks before. It reads section 2's row IDs, which are unchanged. |
| **EXECUTED** | CI replay | On `c5711bf8`, the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** the five existing targets built with `server`, and S7 and S2's `authority_bootstrap_azurite` with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite authority_bootstrap_azurite`: `All 3 HA Azurite targets passed.` (1, 57 and 1 tests). No fixture root or `dd009` container remained. **Sanitize:** on planted entries the staged copy held no capability or key file and the SharedKey signature was redacted; a directory named `*.key` still fails the step (exit 1). |
| **EXECUTED** | The batch 28 merge (`5af435e7`) | Batch 28 changes `src/server/control_state.rs` (S5's E4 and E5), docs, among them S3's section below, and a deploy test. It changes no support file, no test target and no CI file. On the merge: the target passed 57 in 103.77 s, and `authority_bootstrap_azurite` passed 1, both with no warning. Neither left a fixture root or a `dd009` container. `ci_workflows.py`: 72 tests, OK. The S8 suite: 559 checks passed on pwsh and on Windows PowerShell 5.1. fmt is clean, and the Windows `cargo check --features server,ha-fault-barriers --tests` is warning-free. Clippy, MSRV, the mutants and the CI replay were not repeated on the merge. |
| **NOT MUTATED** | The transfer's wait for `authority_attached` | No deterministic mutant: in every correct use the authority is attached before the transfer is sent, so removing the wait changes nothing observable. It guards a row that transfers right after `continue`. |
| **INCOMPLETE** | D6 | R02 has no D6 assertion. Every D6 assertion stays incomplete until S6's wiring lands. |

## Tranche 2a: the capacity file and S3's requests 6 and 10

**Status (2026-12-03): EXECUTED on Linux, except the probe-driven capacity test, which waits for S2's next push (C2a with its Linux fix).** The coordinator's order was the capacity generator with its pure tests first, then tranche 2 in S3's order (6, 10, 13, 3, 4, 12, 9's scratch copy, then 7), with 6 and 10 pushed alone first if small. The commits are `6d7599e7` (the capacity generator, opt-in until C2d), `4089d3f5` (requests 6 and 10) and `96e5f5eb` (two type aliases clippy required in the capacity tests). A helper agent built requests 6 and 10 in an isolated worktree as `63aae95e`, on `4e9e4605`; its diff was reviewed here and cherry-picked, and the only conflict was the expected-test list.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/capacity.rs` (new) | `Measurement::parse`, the probe's line parsed strictly (`vlite.writer-image-measurement/1`). `Envelope`, `Scenario` and `CapacityOptions`, with the defaults below. The pure checks `journal_bound`, `least_budget`, `envelope_need` and `document`, and `encode`. `Fixture::capacity_file(label, &files, &options) -> CapacityFile`, and `CapacityFile::apply(spec)`. `check_probe`, `binary_sha256`, `filesystem_name` and `sha256_hex`. |
| `process.rs` | `WriterSpec::capacity_file(path)` adds `--writer-image-capacity-file`. `WriterSpec::self_test_tool`. An operator command's stdout is also kept as its exact bytes (a raw tap beside the sanitized frames, under the same bound), read with `WriterProcess::wait_tool_bytes`. |
| `fixture.rs` | `Fixture::operator_bytes`. `Fixture::blobs`, `list_blobs` and `get_blob` (request 10). |
| `http.rs` | Request 6: `Method` (GET, HEAD, POST, PUT, DELETE and PATCH, and no other), `RequestSpec::new(method, path)` with `.json(body)`, and `head`, `delete`, `post_empty` and `post_json` beside `get` and `put_json`. A HEAD answer ends at its headers: the read never waits for the body they announce, and any byte after them is a protocol error. Every method's `x-request-id` is validated and advances the counter. `Framing` and `exchange_framed`. |
| `blob.rs` | Request 10: `BlobReader`, with `list(container, prefix)` (name, quoted ETag and length, every page) and `get(container, name)` (exact bytes and ETag). `parse_list_page`, a strict reader of List Blobs pages. `canonicalized_resource` and `percent_encode` for SharedKey. |
| `tests/ha_disposable_writer_azurite.rs` | 67 tests. The capacity file's: `capacity_probe_measurements_parse_strictly`, `capacity_documents_hold_the_servers_rules_and_the_31b_bounds`, `capacity_probe_must_agree_with_the_harness_own_observations` and `operator_stdout_bytes_are_kept_exactly_as_printed`. Requests 6 and 10: `data_port_requests_encode_each_method_with_and_without_a_json_body`, `head_responses_end_at_their_headers_and_never_wait_for_a_body`, `data_port_sends_every_method_with_a_json_body_or_none`, `blob_listing_xml_parses_strictly_with_entities_and_markers`, `blob_reader_refuses_short_bodies_partial_lists_and_stuck_markers` and `blob_reader_lists_and_gets_only_the_fixtures_own_containers`. |

### Contracts as implemented

1. **The capacity file (decision 24(d), the coordinator's contract of 2026-12-03).** `Fixture::capacity_file` writes `authority-<label>/capacity-<label>.json`, beside the authority's other files and never inside the image root, since a fresh root may hold nothing but the server's own volume file.
   - It refuses a file that already exists before it probes. It then runs the read-only `vlite-server writer-image-probe --writer-image-root <root>` of the exact `CARGO_BIN_EXE_vlite-server` binary the writers launch, as an owned operator child, and parses its one stdout line strictly: exactly the schema's fields, printable ASCII, a trailing newline, lowercase hex digests, and at most as many bytes available as total.
   - `check_probe` compares the probe's platform with the harness's own observation: the OS and the architecture (`std::env::consts`), the measured directory's filesystem as the server names it (`statfs`: `ext4`, `xfs`, `tmpfs`, `overlay` or `btrfs`, else `0x<hex>`), and the SHA-256 of the binary. The probe must have measured the root itself when it exists, and its parent when it does not, and must not have created it. A path inside the root is refused.
   - The document copies the probe's platform block exactly. `measurement_profile_id` is `s7-harness-fixture-v1`. `measurement_sha256` is the SHA-256 of the probe's exact stdout bytes, newline included, taken from the raw tap, never from the sanitized frames.
   - `document` checks, in order, and fails loudly at the first that does not hold, never skipping or defaulting around one: the digests; a nonzero budget; a nonzero inode reserve; a restored size no smaller than the database; an overhead H of at least 2 MiB; the envelope's own permit, peak ≥ 2(D + S_seg) + B + 64 MiB, as the server's `restore_peak` requires; decision 31(b)'s bound C ≥ U₀ + E + (S+1)·L + H + J, with J = n·64 KiB + r·16 MiB and r = max(⌈n/4096⌉, ⌈n·64 KiB/1 MiB⌉); and available bytes ≥ C + free reserve.
   - The defaults are C = 2 GiB, H = 64 MiB and a 256 MiB free reserve; an envelope of D = 96 MiB, B = 128 MiB, S_seg = 64 MiB, 160 MiB restored, and a 512 MiB / 4096-inode peak; and a scenario of S = 4 spools of L = 96 MiB and n = 64 journal records. Their least budget is 1284 MiB (160 + 512 + 480 + 64 + 68).
   - **One deviation from the contract's example numbers.** D = B = 256 MiB with a 512 MiB peak fails the envelope's own permit (2(256 + 64) + 256 + 64 = 960 MiB > 512 MiB), so the server would refuse such a restore. The defaults use D = 96 MiB and B = 128 MiB, whose need is exactly 512 MiB.
   - `encode` writes compact JSON and a newline, at most 16 KiB. The file is created new with mode 0600, synced and read back, and its digest is the evidence's `capacity_profile_digest`.
   - It is opt-in until C2d: a writer takes it only through `WriterSpec::capacity_file`. The coordinator routed the 16-hex installation-ID gap (R02's contract 1) to S2. (Superseded by C2d's flip, below: every disposable start now takes a file.)
2. **Data-port methods (request 6).** A request is one of six methods with a JSON body (`application/json`) or none (`Content-Length: 0`, no type). The path must be origin-form, with no whitespace or control byte. Every answer, HEAD's and 405's too, must carry the next `x-request-id`. Behaviour observed on the real binary: HEAD on a GET route answers the GET status and `content-length` with no body; `/v1/admin/cloud-backup/run` answers a bare 405 with `allow: POST` for every other method; PATCH on a format-4 database answers 409 `upgrade_required`.
3. **Blob reads (request 10).** `BlobReader` reads exactly the fixture's two containers with SharedKey-signed GETs through the fixture's client, whose request journal it shares. Any other container is refused (`Kind::Fixture`) before anything is sent or journaled, and it never writes, deletes or lists containers.
   - `list` follows `NextMarker` to the last page. A failed or malformed page, a repeated name, a name outside the prefix, another container's listing or a marker that does not advance fails the whole listing; it never returns a partial list.
   - `get` requires a 200 with exactly one `Content-Length`, no `Transfer-Encoding`, a body of exactly that length, at most 16 MiB (a larger blob is an error, never truncated), and one strong ETag. The name is percent-encoded with `/` kept.
   - Azurite lists an unquoted `Etag` and sends a quoted `ETag` header; `BlobItem` keeps the quoted form, so the two compare equal.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The capacity tests first ran against a skeleton: "skeleton: Measurement::parse is not implemented", "skeleton: binary_sha256 …", and J for n = 0 (left `None`, right `Some(0)`). Requests 6 and 10 first ran against `todo!()` stubs: all six failed with "not yet implemented: S3 request 6" or "… request 10". With the methods and the encoding in place but no HEAD framing, the every-method test failed with "a body shorter than its content-length", and the HEAD test failed at its 10 s deadline. |
| **EXECUTED** | Green | The capacity tests: 5 of 5 on `6d7599e7`'s tree, with no warning. Requests 6 and 10 on `63aae95e`: 63 passed in 44.91 s. `4089d3f5`, both together: 67 passed in 64.54 s. `96e5f5eb`'s tree: 67 passed in 81.58 s, with no warning. After each run, no fixture root of the run, `dd009` container or harness process remained. |
| **EXECUTED** | Mutants | 58 of 58 killed, each by its named test, on the tree it was written for. The capacity file (`6d7599e7`): 31 of 31; they cover J and 31(b)'s terms, the volume check, the envelope's permit, the zero-budget, inode, overhead, restored-size and size-bound checks, the platform copy, the measurement digest, the probe line's strictness, the binary hash, the filesystem names, the measured directory and the raw tap. Requests 6 and 10 (`63aae95e`): 27 of 27; they cover HEAD's framing and counter, the method tokens, the body's length and type, the foreign-container refusal, paging, entities, the ETag and its quoting, lengths, short and oversized gets, weak ETags, the signature's parameter order, stuck markers, repeated names, partial lists, the prefix, and the name's encoding. |
| **EXECUTED** | The probe, on a scratch merge | S2's C2a (`27fb9ac4`) is not merged; the coordinator ruled to wait for S2's next push. On a scratch copy that applied its `src` diff, never committed, a probe-driven test generated the file from the real probe and checked it. Its first run failed only when the same label was used twice: the operator's log name collided. The fix refuses an existing file before probing, and the rerun passed in 57.34 s. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On `4089d3f5`: `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean; `cargo +1.89.0 check` of the target on Linux reports no warning; the Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) failed there with two `type_complexity` errors, in the capacity tests' tables of edits and drifts; the target is unix-only, so the Windows check never compiles them. `96e5f5eb` names the two table types, and on its tree clippy is clean and `cargo +1.89.0 check` reports no warning. |
| **EXECUTED** | `python tests/ci_workflows.py` and the S8 suite | `ci_workflows.py`: 72 tests, OK, on `4089d3f5` (Windows). `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 559 checks passed on pwsh and on Windows PowerShell 5.1, with this section in place. |
| **EXECUTED** | CI replay | On `4089d3f5`, the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** the five existing targets built with `server`, and S7's and S2's `authority_bootstrap_azurite` with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite authority_bootstrap_azurite`: `All 3 HA Azurite targets passed.` (1, 67 and 1 tests). No fixture root of the run or `dd009` container remained. **Sanitize:** on planted entries the staged copy held no capability or key file and the SharedKey signature was redacted; a directory named `*.key` still fails the step (exit 1). |
| **NOT MUTATED** | The ⌈n/4096⌉ term of J | It never binds while a record is at most 64 KiB: ⌈n·64 KiB/1 MiB⌉ = ⌈n/16⌉ is always at least ⌈n/4096⌉. |
| **NOT MUTATED** | The probe-created-root check | A correct probe never creates the root, so no row can tell the check's removal apart; C2a's own PM1 covers it. |
| **PENDING** | The probe-driven test | It lands with S2's next push (C2a with its Linux fix, and C2b), together with process mutants for the existence check, the file's mode, a path inside the root and a probe pointed at the parent. C2d's flip makes the file mandatory for every disposable start, in the same batch. Landed after tranche 2b: see "The batch 33 fast-forward and the probe-driven capacity test". |

## Tranche 2b: S3's requests 3 and 4 (parks and the archive trigger)

**Status (2026-12-03): EXECUTED on Linux.** S3's request 3 (park and unpark for the monitor and the shutdown, `wait_parked` and `monitor_rechecked`) and request 4 (the archive trigger, waited to its consumption) are built on S2d's hook items 4 and 5, as `src/server/writer_authority/barrier/control.rs` implements them at this base. They come before request 13, whose self-test will park A's monitor so that A cannot fence before B starts. No file outside the support layer, the target and this document changes. The checks below ran on `200c0dbb`'s tree plus this change. The branch then fast-forwarded to HA `ee1d9ac7` (batch 33, which changes no S7 file), and the next section's checks cover the combined tree.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/control.rs` | `ParkTask` (`Monitor`, `Shutdown`), `ParkState` (`Parked(entry)`, `Pending`, `Unsettled(entry)`) and `Parked { task, applied, entered }`. The pure journal readers `park_state`, `entered_before`, `entry_completed`, `command_completed`, `rechecked` and `trigger_consumed`. `Control::journal_cursor`, `park`, `wait_parked`, `unpark`, `monitor_rechecked` and `archive_trigger`. The ledger lists each task parked or unresolved in `outstanding()`, and its summary records `parks` and `archive_triggers`. |
| `capture.rs` | `Capture::journal_len`, and `Capture::decide(deadline, decided)`: a bounded wait on the journal that fails at once if an event was dropped (`Incomplete`) or stderr closed (`Closed`). |
| `fixture.rs` | Finish names parks beside barriers: a live child "still had outstanding barriers or parks". |
| `tests/ha_disposable_writer_azurite.rs` | 72 tests. New: `park_states_are_decided_from_the_journal_alone` and `journal_reads_find_commands_rechecks_and_consumed_triggers` (pure), `parks_settle_a_raced_entry_and_a_lost_reply_through_the_journal` (a scripted control child, the test binary itself), and `parks_hold_the_monitor_and_shutdown_until_unparked` and `archive_trigger_waits_for_its_consumption_at_the_attempt_site` (the real binary). |

### Contracts as implemented

1. **The journal decides.** S2d journals every line under the lock that guards its park flags. It sets a park's flag before it journals the park's `command_completed`, and journals that completion before it replies. A park point journals `park_point_entered` (command `{"task"}`, a null detail), waits while its task's flag is set, then journals `park_point_completed` (detail `{"ok": bool}`); any other shape is a protocol error. So:
   - an entry journaled after the park's completion waits (`Parked`);
   - an entry before it that has not completed raced the park (`Unsettled`): it may wait, or be about to pass;
   - a failed park point (the control failed), a completion of an entry made after the park (the task passed while parked), and an entry or a completion out of turn are protocol errors.
2. **`park(task, deadline)`** sends `park` once and returns the `Parked` the server applied.
   - The monitor's park returns once the monitor waits at an entry after the park's completion, given in `entered`. S3 asked for an entry after the reply; an entry after the journaled completion is the exact condition, and it also decides the race. A raced entry is settled by an unpark, a wait for that entry's completion, and the park sent again.
   - The shutdown enters its park point only once the writer stops, on a signal or after a fence. Its park returns once applied, and `wait_parked` waits for the entry. A shutdown that entered its park point before its park is refused as not parked (`Kind::Protocol`).
   - It is refused locally, with nothing sent, before `go`, while the task is parked, and while its last park or unpark is unresolved.
3. **A lost reply is settled by the journal.** A `park` or `unpark` whose reply is lost leaves its task unresolved until its `command_completed` is journaled, within a bounded wait. A successful completion applies it. A journaled refusal restores the previous state and fails with its journal index. No completion fails the call. A definite refusal changes nothing.
4. **`unpark(task)`** is refused unless the task is parked or unresolved, and returns the unpark's journal index. **`monitor_rechecked(cursor, deadline)`** returns the second monitor completion at or after `cursor`: the first may complete an entry made before `cursor`, but the recheck after it starts after `cursor`, and the next completion comes only once that recheck ended. It is refused while the monitor is parked. **`journal_cursor()`** is the journal's length.
5. **`archive_trigger(deadline)`** needs the announced site, and is refused before it with nothing sent. It sends `archive-trigger` once, and returns the index of the next `archive_trigger_consumed`, which must name that site. A busy runtime leaves a trigger pending, and the server refuses another meanwhile, so the harness sends one at a time.
6. **Finish.** A live child still parked, or with a park or unpark unresolved, fails the case and is killed, as one with an outstanding barrier is.
7. **Behaviour observed on the real binary** (this base, rechecks every 500 ms):
   - While the monitor is parked, a transfer to E+1 leaves A serving: `/ready` answers 200 at E, and no fence is logged.
   - Unparked, the monitor completes its entry only after the unpark arrived, and its recheck fences A (`writer_fenced`, local E, observed E+1).
   - The fence stops A. Its parked shutdown then waits at its park point while `/ready` answers 503 `writer_authority_unavailable`, and A exits, with code 1, only once unparked.
   - A trigger is consumed at the attempt's site, and its cycle reaches `after-upload-before-response@1`. A second trigger, sent after the first cycle's release, is consumed after the first: one consumption per trigger.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The five new tests first ran against a skeleton of `control.rs` and `capture.rs` whose new bodies did nothing. Each failed for its reason: "skeleton: park", "skeleton: journal_cursor", "skeleton: archive_trigger", "skeleton: park_state is not implemented", and `command_completed` returning `None`. `registered_tests_match_the_static_expectation` passed. |
| **EXECUTED** | Green | The five new tests and the registry test: 6 passed in 9.71 s, with no warning. The three process tests, ten times in a row: 10 of 10, each run 4.58 to 5.44 s. The whole target: 72 passed in 97.13 s. No fixture root of these runs, `dd009` container or harness process remained. |
| **EXECUTED** | Mutants | W01-W33: 33 of 33 killed, each by its named test, on the first attempt, with no stray process. They cover the park point's exact shape (its command, its entry's detail and its completion's detail) and every decision of `park_state`: an entry before the park's completion, a failed park point, an entry after the park that completed, a second entry, a completion with no entry, and a park index that is no completion. They also cover `entered_before`, `entry_completed`, `command_completed` (its cursor, its command and a refusal), `rechecked` (its count, the shutdown's completions and a failed one), `trigger_consumed` (its site and cursor), and `decide` on a journal that dropped events or closed. Last come the lost reply and the journaled refusal, the raced park's unpark, the early shutdown, the ledger's parks, the three local refusals, the trigger's wait for its consumption, the monitor's wait for its entry, and the shutdown's. E09 (R02's `wait_event`) was re-anchored, since `decide` repeats its lines. The first run stopped after W12 on a transient `rsync` read error on the Windows mount ("Cannot allocate memory"), not a verdict; the runner now retries a failed mirror, and W13-W33 ran from a fresh baseline. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On `200c0dbb`'s tree plus this change: `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean, after rustfmt reflowed four of the target's new helper functions. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) and `cargo +1.89.0 check` of the target on Linux report no warning. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the S8 suite | `ci_workflows.py`: 72 tests, OK. `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 568 checks passed on pwsh and on Windows PowerShell 5.1, with this section in place; HA's batches since tranche 2a grew the suite from 559 checks. |
| **EXECUTED** | CI replay | On the same tree, the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** the five existing targets built with `server`, and S7's and S2's `authority_bootstrap_azurite` with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite authority_bootstrap_azurite`: `All 3 HA Azurite targets passed.` (1, 72 and 1 tests). No fixture root of the run or `dd009` container remained. **Sanitize:** on planted entries the staged copy held no capability or key file and the SharedKey signature was redacted; a directory named `*.key` still fails the step (exit 1). |
| **NOT MUTATED** | The wait for a raced entry's completion | The scripted child journals that completion before its unpark's reply, so removing the wait changes nothing it can observe; on the real binary the race is microseconds wide. |
| **NOT MUTATED** | An OK reply whose journaled completion failed | Unreachable with a correct server: S2d journals the outcome it replies with. |
| **NOT MUTATED** | `wait_parked`'s raced-entry arm, for the shutdown | `park` already refused a shutdown entry before its park, and every line before the park's completion was captured by then. |

## The batch 33 fast-forward and the probe-driven capacity test

**Status (2026-12-03): EXECUTED on Linux.** HA batch 32 (`d38a57d3`) carried S2's `000d4bb4`: C2a, the read-only `vlite-server writer-image-probe` with its Linux fix, and C2b. Batch 33 (`ee1d9ac7`) carried tranche 2a, so the branch fast-forwarded to it, and tranche 2b (`14f4b053`) sits on top. This step adds the probe-driven test that tranche 2a left pending. C2d's flip, which makes the capacity file mandatory for every disposable start, is still to come: the binary at this base does not know `--writer-image-capacity-file`.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/capacity.rs` | `Fixture::capacity_file` refuses a file that would be inside the image root first, before the existing-file refusal, so neither refusal runs the probe. |
| `fixture.rs` | `run_case_with(case, options, body)`; `run_case` is it with the default options. |
| `tests/ha_disposable_writer_azurite.rs` | 73 tests. New: `capacity_file_is_generated_from_the_probe_of_the_exact_binary`, with a 240 s budget. |

### What the test proves

1. The probe of an absent root measures its parent and creates nothing: the parent's tree, names and witness bytes, is unchanged. The file is `authority-<label>/capacity-<label>.json`, mode 0600, outside the image root, exactly its document and its digest, and the document is `capacity::document` of the measurement.
2. The platform is the harness's observation of the same binary and directory. The test hashes the binary with coreutils' `sha256sum`, independently of the harness and of the probe.
3. A label whose file exists is refused before the probe runs, with the file unchanged. A budget below decision 31(b)'s bound is refused, and writes nothing. A file inside the image root is refused before the probe runs (no operator log for it exists), and is written nowhere. Once the root exists, the probe measures the root itself, with the same platform.

**Cost.** Every probe hashes the whole binary, and so does the harness. The debug `vlite-server` is 418 MB here. One probe took 9.43 s where `sha256sum` takes 0.63 s, because `sha2` is not optimized in the dev profile. The test runs three probes, so its case gets four times the default budget. C2d's startup check hashes `current_exe` the same way, so every disposable start in a debug build will cost about as much. A ruling is requested on `[profile.dev.package.sha2] opt-level = 3`, as `Cargo.toml` already does for `argon2` and `blake2`.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | Its first run, on a scratch merge of `200c0dbb` and `d38a57d3`, with the default 60 s budget and no reorder, failed when the case's watchdog expired and killed the fourth probe. With the 240 s budget and the old order (the inside-root check after the probe), it failed at "no probe ran" (123.21 s). |
| **EXECUTED** | Green | The scratch merge, with the reorder: 2 passed in 112.22 s (the test and the registry test). The final tree (`ee1d9ac7`, tranche 2b and this step): 73 passed in 145.23 s, with no warning; no fixture root of the run, `dd009` container or harness process remained. |
| **EXECUTED** | Mutants | K32-K35: 4 of 4 killed by the test, on the first attempt, with no stray process. K32 (no existing-file refusal) probed again and failed creating the probe's log (`Kind::Process`, not `Fixture`). K33 (the file and its own check at 0644) failed the mode assertion. K34 (no inside-root refusal) wrote `capacity-inside.json`. K35 (the probe pointed at the root's parent) failed with "the probe measured the Root, not the Parent". |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree: `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) and `cargo +1.89.0 check` of the target on Linux report no warning. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the S8 suite | `ci_workflows.py`: 72 tests, OK, on the final tree. `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 568 checks passed on pwsh and on Windows PowerShell 5.1, with this section in place. |
| **EXECUTED** | CI replay | On the final tree, the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** the five existing targets built with `server`, and S7's and S2's `authority_bootstrap_azurite` with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite authority_bootstrap_azurite`: `All 3 HA Azurite targets passed.` (1, 73 and 1 tests; the target took 228 s). No fixture root of the run or `dd009` container remained. **Sanitize:** on planted entries the staged copy held no capability or key file and the SharedKey signature was redacted; a directory named `*.key` still fails the step (exit 1). |

## C2d's flip: a generated capacity file for every disposable start

**Status (2026-12-03): EXECUTED on Linux.** S2's C2d part 1 (`b651e6b9` on `mahpate-ha-s2-disposable-image`, which merges HA `ee1d9ac7`) makes `--writer-image-capacity-file` mandatory for every `--writer-profile disposable-v1` start. Without it, the start refuses before the root: `invalid_arguments: --writer-profile disposable-v1 requires --writer-image-capacity-file (its measured capacity profile)`. Under the coordinator's process change, the branch merged `b651e6b9` directly (`cefa6718`), with no HA batch in between. This step pairs it: every disposable start the fixture spawns now takes a capacity file, and batch 34 carries both. It also records the `sha2` ruling, and fixes a race in tranche 2b's park client that the first green run exposed.

### Delivered

| Path | Content |
|---|---|
| `Cargo.toml` | `[profile.dev.package.sha2] opt-level = 3`, by the coordinator's ruling: a scope exception for exactly that stanza, with the comment above the `argon2` and `blake2` stanzas extended to say why. `Cargo.lock` is unchanged. |
| `tests/support/ha_disposable_writer/process.rs` | `WriterSpec::disposable` records its image root as needing a capacity file. `capacity_file(path)` gives the start its own file and clears that need. `needs_capacity()` returns the root while the need stands. |
| `fixture.rs` | `spawn_writer` meets the need before it spawns. `generated_capacity(root)` generates a root's file once and returns the same file for every later start on that root. Any root outside the authority layout is refused. |
| `capacity.rs` | `capacity_file` keeps its contract. Its probe, checks and write move into `write_capacity`, which both paths share. |
| `control.rs` | The park client's deflake (below). |
| `tests/ha_disposable_writer_azurite.rs` | 74 tests. New: `disposable_starts_take_their_roots_generated_capacity_file`. `refusal_before_announce_surfaces_through_the_client` now expects the refused start's root to hold only `capacity-v1`. The probe test is back on the default 60 s budget. The scripted control gains one step for the deflake. |

### Contracts as implemented

1. **Generated.** A disposable-v1 start spawned through `Fixture::spawn_writer` without a file of its own takes its image root's generated file. The root's first start runs `vlite-server writer-image-probe` on that root as the operator `probe-<label>-<name>`. It writes `authority-<label>/capacity-<name>.json` with the default `CapacityOptions` (C = 2 GiB, H = 64 MiB, a 256 MiB free reserve and the approved envelope) and every check of tranche 2a. Later starts on the same root reuse that file, as R02's B does. A second root gets its own file and probe; that is request 13's `b`. The flag is appended once, after the spec's other arguments.
2. **Explicit.** A start given its own file, through `WriterSpec::capacity_file` or `CapacityFile::apply`, keeps exactly that file, and nothing is generated for it. A row that needs other numbers, such as a scenario with more snapshots, generates its own file this way.
3. **Layout.** The root must be `<fixture root>/authority-<label>/<name>/writer-images`, with a label of 1-24 of `[a-z0-9-]` and a name of 1-8 of `[a-z0-9]`. That is how `AuthorityFiles` lays roots out. Any other root is refused with `Kind::Fixture` before anything is probed, written or spawned.
4. **What rows see.** A start that passes C2d's checks opens the volume's capacity ledger (C1) before it reads the authority. Its root therefore holds `capacity-v1/` (`ledger.lock`, `volume.json`) beside any attempt, even when the start refuses afterwards. `image_root::tree` keeps the ledger like any other entry. R02's exact tree equality across B's refused start still holds: B opens the existing ledger and leaves its bytes unchanged.
5. **S3.** The flip needs no change in S3's target: `files.disposable()` gets the file at spawn.

### The park client's deflake

The first green run of the full target failed once in tranche 2b's scripted test. The rest passed: 73 of 74. The machine's load average was about 15, with other sessions' builds. The first park was refused with its reply, as scripted. The second park's reply is lost by script, and its settle reported "refused park shutdown (journal event 3)", the first park's completion, where event 5 was expected.

**Cause.** `task_command` returned a refusal the server had sent at once. The next park then took its journal cursor, which could still precede that refusal's `command_completed`: S2d journals the completion before it replies, but the harness's stderr drain had not captured it yet. The settle of the next park's lost reply matches its completion by command, and so found the earlier one.

**Fix.** A park or unpark the server refuses now returns only once its journaled completion is captured. Every task command therefore leaves the cursor past its own completion. A refusal whose completion never comes is a protocol failure after the journal lag (10 s). The scripted child gains a last step that breaks S2d's contract on purpose: it replies with a refusal but journals no completion. That exercises the new path deterministically. An unsent command (`InvalidInput`) still returns at once.

### The `sha2` ruling

On Linux, before the ruling, one probe of the 418 MB debug binary took 9.43 s. After it, three probes took 0.54, 0.50 and 0.73 s. `cargo build --locked` passes, and the probe's hash equals `sha256sum`'s. The probe test's 240 s budget is gone, and no row budget was raised. The harness keeps no hash cache: its own hashing uses the same optimized `sha2`.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red, the flip | At `cefa6718` (`b651e6b9` merged, no flip): 67 passed and 6 failed, all six on S2's refusal `invalid_arguments: --writer-profile disposable-v1 requires --writer-image-capacity-file`. The six were `archive_trigger_waits_for_its_consumption_at_the_attempt_site`, `control_transfer_is_conditioned_one_shot_and_read_back`, `finish_kills_a_child_parked_at_an_outstanding_barrier`, `parks_hold_the_monitor_and_shutdown_until_unparked`, `r02_an_already_claimed_start_is_refused_before_it_allocates` and `refusal_before_announce_surfaces_through_the_client`. S2 saw the four without tranche 2b's. |
| **EXECUTED** | Red, the deflake | On `cefa6718` with the flip and the new scripted step, but the old `control.rs`, the scripted test failed at the new step: `left: Control`, `right: Protocol`, because "refused unpark: conflict" was returned at once. |
| **EXECUTED** | Green | The final tree: 74 passed in 143.17 s (the full verify's run), with no warning. An earlier run of the tree, before the simplification of the deflake's wait, also passed 74 in 187.19 s. No fixture root of these runs or `dd009` container remained; the other roots in `/tmp` were S2's and S3's. |
| **EXECUTED** | Mutants | Y01-Y14: 14 of 14 killed on the first attempt with no stray process, each for its own reason. Y01 and Y13 (no file, or a file made but not given) failed on S2's refusal. Y02 and Y03 (no reuse) failed with "capacity-a.json already exists". Y04 (an own file does not clear the need) and Y05 (a disposable spec without the need) failed the `needs_capacity` assertions. Y06-Y08 (a root outside the fixture's root, not named `writer-images`, or with a name over eight characters accepted) let the probe run and fail as `Refused`. Y09 (an invalid label accepted) failed with the wrong message. Y10 (the root's parent probed) measured the Root, not the Parent. Y11 (the file named for the authority) failed the argv assertion. Y12 (the probe labelled for the root alone) listed `a`, not `flip-a`. Y14 (a refusal that does not wait) returned `Control`, not `Protocol`. K32 and K35, re-anchored for `write_capacity`, were killed as before. All 279 mutant anchors apply (`--check`). |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree: `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) and `cargo +1.89.0 check` of the target on Linux report no warning. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the HA PowerShell suites | `ci_workflows.py`: 72 tests, OK, on the final tree. Every suite of CI's HA PowerShell job passes on this tree, on pwsh and on Windows PowerShell 5.1, **except `s8-scenarios.test.ps1`**. That suite fails identically at S2's `b651e6b9` alone: its fingerprint of `prepare_image`'s gates ("re-derive S8-03's refusals") does not know C2d's new gates (`NEEDS_CAPACITY`, `CapacityFile::load`, and the platform and ledger checks). At HA `ee1d9ac7` it passes 568 checks. Its owner must re-derive S8-03's refusals for C2d; that is outside this scope. A scratch copy with only that assertion skipped passes the other 567 checks on both shells with this tree and section. |
| **EXECUTED** | CI replay | On the final tree, the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** the existing targets built with `server`, and S7's and S2's `authority_bootstrap_azurite` with `server,ha-fault-barriers`, with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite authority_bootstrap_azurite`: `All 3 HA Azurite targets passed.` (1, 74 and 2 tests, in 47, 117 and 9 s). No fixture root of the run or `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). |

## Request 13: the successor B

**Status (2026-12-03): EXECUTED on Linux.** This is S3's request 13: the successor B of rule 11 in S3's section, which S3's B04-B09 and S7a's B01-B03 and B10 share. It is built on the branch at `0475d889`, which is `a3b40378` (C2d's flip) plus one lane change. That change touches only `ci.yml`'s ha-azurite job and `tests/ci_workflows.py`. It runs S3's `ha_disposable_writer_admission` exactly as this target: built with `server,ha-fault-barriers`, and run with `--ignored --test-threads=1` and `VLITE_HA_S7_EVIDENCE_DIR=$logs/$target`. No file outside the support layer, the target and this document changes here.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/successor.rs` | New. `SuccessorProbes`, `Successor` and `Fixture::start_successor`. Its pure oracles are `successor_base`, `check_answer`, `check_record`, `strong_etag`, `check_read_back`, `check_attempt` and `check_serving`. |
| `fixture.rs` | `AuthorityFiles::writer_root(root)`: the authority's files for another writer, on its own image root `<root>/writer-images`. |
| `mod.rs` | `pub mod successor`. |
| `tests/ha_disposable_writer_azurite.rs` | 76 tests. New: `successor_oracles_are_exact` and `successor_starts_at_the_next_epoch_from_the_frozen_base`. |

### Contracts as implemented

1. **X.** `start_successor(label, files, root, transferred, probes, deadline)` takes `transferred`, which is `authority show` after the transfer. That record must be recovering, have no writer, and name a base, X (`successor_base`). Otherwise the call fails with `Kind::Fixture` ("…; nothing was started") before it creates a root or spawns anything.
2. **B's root.** `files.writer_root(root)` creates `<authority dir>/<root>`, new and owner-only (0700). B's image root is `<root>/writer-images`, beside A's `a/` (section 1: ordinary A/B cases share no image state). `root` is 1-8 of `[a-z0-9]`. Any other name is refused with `Kind::Fixture`, and so is any existing root, A's `a/` included; nothing is created. B's start takes its root's generated capacity file, `capacity-<root>.json`, under C2d's contract 1.
3. **S_B, in order.** B is `files.disposable()` with no control, so it has no go gate. The helper waits for `LISTENING`, then for `writer_archive_baseline_confirmed`. Then it makes one call at a time through B's data port:
   - `GET /ready`: 200.
   - `GET /v1/vectors/{absent}`: 404 `not_found`.
   - Each seed's `GET`: 200 with its vector.
   - The designated `PUT`: 204 with one strong `ETag`.
   - Its `GET`: 200 with that vector and the same `ETag`.

   Every answer carries exactly one `x-vlite-epoch`, equal to E+1 (`check_answer`, rule 2). Vectors are compared as `f32` bits. IDs are decimal strings, as the server prints them.
4. **R_B and no Q_B.** On B's root, at E+1 and with the seed's lineage, the server's offline reader must find exactly one attempt. It is claimed at E+1 and restored from X's set, epoch and sequence (`check_attempt`). A quarantined or unresolved attempt fails the check.
5. **The record.** `show`, run as the operator `show-<label>`, must be S_B(E+1,H_B;X) (`check_serving`). That is: the same installation, scope, lineage and profile; epoch E+1; serving, with a writer present; base X; and a head at E+1, H_B. `Successor` returns the record as `record` and H_B as `head`. A row then compares a later `show` with `record` exactly.
6. **Failure.** The first oracle B fails comes back as `Kind::Protocol` ("successor <label> at E=<n>: …"), with B's PID. B stays owned by the fixture, which reaps it at finish. `deadline` bounds B's waits and data calls; the operator `show` keeps the operator budget.
7. **Rule 6.** A row that starts B while A is parked must keep B's start inside the control timeout. The self-test bounds everything after A's park, B's whole start included, to 25 s.

### Behaviour observed on the real binary

The self-test bootstraps E=2 and starts A with a control. It waits for A's `writer_archive_initial_base_published`; `show` then names A's initial base H_A, at E=2. The test parks A's monitor and transfers to E=3 from A's control host, and the record is exactly T(H_A). Then:

- A record with no base starts nothing. The root names `a`, the empty name, `B`, `b-1`, `b.1`, `123456789`, `..` and `b/c` are each refused, and the authority directory is unchanged.
- B starts on `b/` and reaches S_B(3,H_B;H_A):
  - Its designated `PUT` of ID 7 is 204 with an `ETag`. The `GET` returns that `ETag` and the vector `[0.25, -1.5, 3.0]` bit for bit.
  - R_B is restored from H_A. H_B is at E=3 and is not H_A.
  - `b/` is 0700, and B took `capacity-b.json`.
- A, still parked, answers `GET /ready` with 200 at E=2.
- Unparked, A's monitor fences A (`writer_fenced`, `local_epoch` 2, `observed_epoch` 3), and A exits 1. `show` is still exactly B's S_B, revision and ETag included.
- A second start on `b/` is refused with `Kind::Fixture` and spawns nothing.
- B's next request is its fifth, so its start made exactly its four calls.

### Not yet exercised

- **Seeds.** No live run restores a seed record yet. H1 is empty, and S3's rows need none (rule 14). `check_record` runs live on the designated read-back, and on synthetic records. The seed loop runs live once E=3 seeding lands, with S7a's B01-B03 and B10.
- **Unkillable steps.** Two kinds of step cannot be killed against a correct server, which always satisfies them:
  - The wait for B's baseline. Without it the probes race the latch rather than fail.
  - Any one of the helper's oracle calls. Dropping a call changes nothing while the server is correct.

  Those oracles are killed in the pure self-test instead.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The two new tests ran, in a mirror only, against a skeleton: every oracle accepts anything, `start_successor` starts nothing, and `writer_root` creates nothing. Both failed. `successor_oracles_are_exact` failed at its first deviation ("another status" was accepted). The live test failed at its no-base refusal ("successor writer-b0: not implemented"). `check_serving` came after that run, so its red is its mutants, V33-V39. |
| **EXECUTED** | Green | The full verify ran on a scratch merge of this commit with S3's `18ef86c3` (below): 76 passed in 130.68 s, with no warning. The tree on its own, before the commit's comment-only last edits, also passed 76 in 150.36 s. No fixture root of these runs and no `dd009` container remained. The other roots in `/tmp` were S2's and S3's. |
| **EXECUTED** | Mutants | V01-V39: 39 of 39 were killed on the first attempt, each for its own reason, and no stray process was left. Two runner instances ran on separate mirrors and target directories. **Oracle mutants** (V01-V22 and V33-V39) each fail `successor_oracles_are_exact` at their own deviation. One example: V07, a case-sensitive epoch header, refuses the valid `X-VLite-Epoch` answer. Another: V15, a read-back that never reads the PUT's tag, passes "another tag". **Live mutants** (V23-V32) each fail the live test. V23 (B on A's root) fails the image-root assertion, after B started on `a/writer-images`. V24 and V25 (a probe dropped) fail the call count, 4 rather than 5. V26 (the attempt read at E=2) fails with "B's root holds 0 attempts". V27 (B held to E=2) fails because `/ready`'s `x-vlite-epoch` is `["3"]`. V28 (the root created before the record check) fails "no root was created". V29 (an existing root reused) accepts `a`. V30 (the default mode) fails the mode assertion with `0755`. The server accepts that parent, so only the harness's check catches it. V31 and V32 (a nine-character name, or any byte but a slash) accept `123456789` and `B`. All 318 mutant anchors apply (`--check`). |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree, `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. On the scratch merge, clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) reports no warning, and neither does `cargo +1.89.0 check` of the target on Linux. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the HA PowerShell suites | `ci_workflows.py`: 72 tests, OK. Every suite of CI's HA PowerShell job passes on this tree, on pwsh and on Windows PowerShell 5.1, except `s8-scenarios.test.ps1`. That suite fails as it did for C2d's flip, on S8-03's `prepare_image` fingerprint; the coordinator re-derives it in batch 35. A scratch copy with only that assertion removed passes its other 567 checks on both shells, with this section in the document. |
| **EXECUTED** | CI replay | This ran on a scratch merge of this commit with S3's `18ef86c3`, as batch 35 pairs them; the merge was never pushed. It used the job's build, run and sanitize scripts, verbatim from `ci.yml` with S7a's substitutions. **Build:** every `HA_AZURITE_TARGETS` entry built with no warning, S3's `ha_disposable_writer_admission` included. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`: `All 4 HA Azurite targets passed.` They ran 1, 76, 6 and 2 tests, in 48, 180, 33 and 6 s. No fixture root of the run and no `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). Before the lane change `0475d889` was pushed, it was replayed the same way on its own merge with `18ef86c3`: the same four targets passed, with 1, 74, 6 and 2 tests. |

## Request 12: a legacy writer on an existing file, and group commit

**Status (2026-12-03): EXECUTED on Linux.** This is S3's request 12, for A02. After request 13 (`e5ee4e93`), the branch merged HA `8c422bb1` (batch 35, which carries `a3b40378` and `0475d889`), and this step's checks ran on that merge. With S3's target now in the branch, the lane's replay runs on the branch itself. No file outside the support layer, the target and this document changes.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/process.rs` | `WriterSpec::legacy_existing(database)` and `WriterSpec::group_commit(requests, delay_ms)`. |
| `fixture.rs` | `Fixture::private_copy(source, name)`. |
| `tests/ha_disposable_writer_azurite.rs` | 77 tests. New: `a_private_copy_of_h1_serves_a_legacy_writer_that_never_creates`. |

### Contracts as implemented

1. **A legacy writer on an existing file.** `WriterSpec::legacy_existing(database)` is `legacy_local` without `--create-if-missing` and `--create-format`: `<database> --serve-mode writer --durability full --insecure-local --bind 127.0.0.1:0`. The server opens the file as it is. A missing file fails the start, with `startup_or_shutdown_failure`, a nonzero exit and no listener, and nothing creates it.
2. **Group commit.** `group_commit(requests, delay_ms)` appends `--group-commit --group-commit-requests <requests> --group-commit-delay-ms <delay_ms>`, with the limits after the flag, as the server requires. It applies to any writer spec; the server refuses it only for a reader. A02's grouped test puts it on a disposable A. A spec takes it once, because the server refuses a second `--group-commit`.
3. **Private copies.** `private_copy(source, name)` copies a regular file to `copies/<name>` in the fixture's root. The directory is 0700, and the file is created new, 0600 and synced. `name` is 1-64 of `[a-z0-9.-]`, starting with a letter or a digit. The following are refused with `Kind::Fixture`, and leave no copy: a taken name, any other name, a link, a directory, a missing source, and a read that fails. A row works on the copy, never the original; A02's calibration serves a copy of `seed.database()`. The copy is in the fixture's tree, so it is retained with a failed case's evidence and removed with a passing one. Request 9's scratch copy of an attempt's database will use the same helper.

### Behaviour observed on the real binary

- A private copy of H1's database, with group commit (8 requests, delay 0), serves a legacy writer. `PUT` of ID 1 with an 8-byte payload is 204, and its `GET` returns the vector. The copy grows, and H1's original stays byte for byte as published.
- A legacy writer on a missing file exits nonzero with `startup_or_shutdown_failure` and no listener, and the file still does not exist afterwards.
- `/proc/self/mem` is a regular file whose read at offset 0 fails (EIO). Its copy is refused, and leaves nothing behind.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The new test ran, in a mirror only, against skeletons: `legacy_existing` as `legacy_local`, `group_commit` doing nothing, and `private_copy` returning its source. It failed at its first assertion: the copy's path was H1's original. |
| **EXECUTED** | Green | The full verify on the branch, with HA `8c422bb1` merged: 77 passed in 145.79 s, with no warning. The new test also passed alone, with the registry test, in the tranche-2 mirror. No fixture root of these runs and no `dd009` container remained. The other roots in `/tmp` were S2's and S3's. |
| **EXECUTED** | Mutants | U01-U12: 12 of 12 were killed on the first attempt, each for its own reason, and no stray process was left. U01 (a missing database created), U02 (the limits without the flag) and U03 (the delay dropped) fail the exact argv assertions. U04 (a taken name overwritten), U07 (an uppercase byte after the first), U08 (a leading dot) and U09 (a 65-byte name) are each accepted where they must be refused. U05 (a 0644 copy) and U11 (a 0755 `copies/`) fail the mode assertion. U06 (no type check) lets a directory reach the copy, which then fails as "Is a directory" instead of the type check's refusal. U10 (the copy in the fixture's root) fails the path assertion. U12 (a failed copy left behind) leaves `mem.vlite` in `copies/`. All 330 mutant anchors apply (`--check`). |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree, `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) reports no warning, and neither does `cargo +1.89.0 check` of the target on Linux. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the HA PowerShell suites | `ci_workflows.py`: 72 tests, OK. Every suite of CI's HA PowerShell job passes on this tree, on pwsh and on Windows PowerShell 5.1. `s8-scenarios.test.ps1` passes 584 checks now that batch 35 re-derived S8-03's guard for C2d. |
| **EXECUTED** | CI replay | On the branch itself, the job's build, run and sanitize scripts ran verbatim from `ci.yml`, with S7a's substitutions. **Build:** every `HA_AZURITE_TARGETS` entry built with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`: `All 4 HA Azurite targets passed.` They ran 1, 77, 6 and 2 tests, in 108, 257, 39 and 11 s, at a load average of up to 25 from other sessions' builds. No fixture root of the run and no `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). |

## Request 9: an attempt's scratch copy

**Status (2026-12-03): EXECUTED on Linux.** This is the rest of S3's request 9, for B07, B08 and B09: a scratch copy of an attempt's database, read with the library. Request 9's readers (`image_root::attempts` and `image_root::tree`) came with R02. After request 12 (`6a5e2237`), the branch merged HA `82bc8c28` (batch 36: S2's C2d part 2 with S3's flip, S3's rows B05 and B06, and request 13), and this step's checks ran on that merge. No file outside the support layer, the target and this document changes.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/image_root.rs` | `attempt_database(files, attempt)`, and `ScratchDatabase`: `path`, `attempt`, `database`, `sequence`, `record`, `revision` and `log_after`. |
| `fixture.rs` | `Fixture::attempt_copy(files, attempt, name)`, and a record of every child's image root. |
| `process.rs` | `WriterSpec::image_root()`. |
| `tests/ha_disposable_writer_azurite.rs` | 78 tests. New: `scratch_copy_of_an_attempt_waits_for_every_writer_on_its_root`. |

### Contracts as implemented

1. **Where an attempt's database is.** `image_root::attempt_database(files, attempt)` names it as S2's frozen layout does: `<root>/<sha256(installation \0 scope \0 lineage)>/e-<E:020>/a-<nonce>/database.vlite`. The attempt must be of `files`' installation and scope, with a nonce of 32 lowercase hex digits; anything else is refused with `Kind::Fixture`. The server's offline reader (`read_attempt`) must still read the attempt. A view it refuses, such as an unknown nonce, epoch or lineage, is refused with `Kind::Protocol`. Otherwise the reader's view at that moment is returned with the path. The database must be a regular file. Nothing is opened or written.
2. **Only after every child on the root has exited.** `Fixture::attempt_copy(files, attempt, name)` checks every child this fixture started that named `files.image_root` as its `--writer-image-root` (`WriterSpec::image_root`): disposable writers, refused starts and operators such as the capacity probe alike. If any of them has not exited and been reaped, or if no child ever named that root, it refuses with `Kind::Fixture` and copies nothing. Children on other roots do not hold it back, B's included, so B07 and B08 copy A's database once A has exited, while B still serves.
3. **The copy, never the original.** The copy is `copies/<name>`, made by request 12's `private_copy`: created new, 0600 in a 0700 directory, and never through a link. `ScratchDatabase` opens it with `Database::open_read_only`, which validates every frame and rejects an incomplete tail rather than repairing it, and never writes the file. The harness still opens no live database (section 6): the original is read only as bytes, and only after its writers have exited. A copy the library refuses stays in `copies/`, and the error names it. Like any copy, it is retained with a failed case's evidence and removed with a passing one.
4. **What a row reads.**
   - `sequence()` is the copy's committed sequence (`read_snapshot().sequence()`).
   - `record(id)` is the record, and `revision(id)` the sequence of its latest put (`Database::get`, `Database::revision`).
   - `log_after(sequence)` is `Database::export_log(sequence, <the copy's length>)`. Its bound is the file's own length, so the cut leaves out no commit after `sequence`.
   - `attempt()` is the attempt as the offline reader read it when the copy was taken, and `database()` is the library's read-only handle.
   - B07's oracle is `record(1)` absent and `sequence()` equal to C0. B08's and B09's is `revision(1)` equal to C0+1, with `log_after(C0)` cut from C0 to C0+1: ID 1 is the only commit after C0.

### Behaviour observed on the real binary

- When a disposable A at E=2 has published its initial base H_A, its committed sequence is H_A's, C0, and nothing else commits before its PUTs. Here C0 is 0, H1's own sequence, since the seed is empty. A's two PUTs are C0+1 and C0+2. A copy taken after A exits holds both, with exactly those revisions. `log_after(C0)` cuts from C0 to C0+2 and holds both frames, `log_after(C0+1)` cuts from C0+1 to C0+2, and nothing follows C0+2. A one-byte bound would cut after the first whole commit (mutant D20), which is why the bound is the copy's length.
- While A runs, its attempt is claimed (R_A). A's exit on SIGTERM leaves it exactly as the offline reader read it then.
- A disposable start whose capacity file does not exist is refused at the precheck: it exits nonzero, with no listener, and its image root still does not exist afterwards.
- Reading the copy with the library changes none of its bytes, and A's own file stays as A left it.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The new test ran, in a mirror only, against skeletons: `attempt_copy` and `attempt_database` refusing as not implemented, and `WriterSpec::image_root` naming no root. It failed at its first `attempt_copy` assertion: the refusal while A ran said "skeleton: attempt_copy is not implemented", not "still runs". That run used the test's first form, with one PUT. The second PUT and its cuts came afterwards, and their red is mutant D20. |
| **EXECUTED** | Green | The full verify ran on the branch, with HA `82bc8c28` merged: 78 passed in 291.85 s, with no warning, at a load average of up to 15 from other sessions' builds. The new test also passed on its own: in 5.55 s, then in 4.28 s with its second PUT, and with the registry test in 6.30 s after its last two assertions. No fixture root of these runs and no `dd009` container remained. The other roots in `/tmp` were S3's, and those that mutant runs' failed cases keep. |
| **EXECUTED** | Mutants | D01-D21: 21 of 21 were killed on the first attempt, each for its own reason, and no stray process was left. The two assertions added after the run (A's attempt claimed while it runs, and no root left by the refused start) only add checks. All 351 mutant anchors apply (`--check`). **The exit gate (D01-D04, D21).** In D01 a running child is not checked; in D02 the first exited child ends the check; D03 checks only the last child on the root, and D04 only the first. Each takes the copy while A runs, and fails the "A runs" refusal. D21 (the copy taken before the check) leaves `a.vlite` behind after the refusal. **The root record (D05-D09).** D05 (children on every root checked) refuses the copy while the writer on no root runs ("still runs"). D06 (a root no child used passes) reaches the offline reader, which refuses with `Kind::Protocol` rather than the harness's own refusal. D07 (the flag recorded as the root), D08 (the capacity root recorded, which a start given its own file lacks) and D09 (nothing recorded) each refuse the copy as "no child of this fixture used the image root". **The path (D10-D14).** D10 (another installation or scope passes) copies the forged view's attempt. D11 (no nonce check) and D12 (an uppercase digit passes) leave the nonce to the offline reader, whose refusal is `Kind::Protocol`. D13 (the reader's refusal ignored) answers "has no database" for an unknown nonce. D14 (the lineage left out of the fingerprint) finds no database. **The copy and its reads (D15-D20).** D15 (the original opened) fails the path assertion, and D16 (opened for writing) the read-only one. D17 (the base sequence reported) answers 0, not 2. D18 (the sequence reported as every revision) answers (2, 2), not (1, 2). D19 (the cut one commit later) cuts from 1, not 0. D20 (a one-byte bound) cuts from 0 to 1: the library includes the first whole commit and stops, which is why the bound is the copy's length. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree, `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) reports no warning, and neither does `cargo +1.89.0 check` of the target on Linux. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the HA PowerShell suites | `ci_workflows.py`: 72 tests, OK. Every suite of CI's HA PowerShell job passes on this tree: all 19 runs, on pwsh and on Windows PowerShell 5.1. `s8-scenarios.test.ps1` passes 584 checks on both shells. |
| **EXECUTED** | CI replay | On the branch itself, the job's build, run and sanitize scripts ran verbatim from `ci.yml`, with S7a's substitutions. **Build:** every `HA_AZURITE_TARGETS` entry built with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`: `All 4 HA Azurite targets passed.` They ran 1, 78, 10 and 2 tests (S3's target now holds B05 and B06), in 64, 174, 75 and 8 s. No fixture root of the run and no `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). |

## Request 7: calls beside a pending request

**Status (2026-12-03): EXECUTED on Linux.** This is S3's request 7, the last of its requests, for A01's full form (its step 4). It was accepted as follows: the proof is `wait_arrival`'s arrival, with an expected ID for each call. It builds on request 9 (`ad74a135`). Its first full verify exposed a latent race in request 3's live test, which this step also fixes (below). No file outside the support layer, the target and this document changes.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/control.rs` | `Arrival`, which `Control::wait_arrival` now returns. It used to return `()`. Every existing call, S3's six included, is a `?;` or `.unwrap();` statement, so it compiles unchanged. |
| `http.rs` | `PendingHttp::request_id`, `arrived` and `arrived_at_exclusive_site`, and an expected ID for each call. |
| `tests/ha_disposable_writer_azurite.rs` | 80 tests. New: `data_port_calls_beside_a_pending_request_only_after_its_arrival` and `a_request_paused_at_its_barrier_lets_calls_pass_beside_it_and_keeps_its_id`. `parks_hold_the_monitor_and_shutdown_until_unparked` now waits for A's output drains before it reads A's journal after A's exit. |

### Contracts as implemented

1. **The proof.** `Control::wait_arrival(armed, deadline)` answers with an `Arrival`: the child's pid, the barrier, and its site, which is either a request's `<pid>-<counter>` or the attempt's own. Outside self-tests, only `wait_arrival` makes one. `Arrival::self_test` exists for the data port's own tests against a fake writer.
2. **Until the proof, the port stays serialized.** `DataPort::begin_call` predicts the call's ID, the port's next counter (`PendingHttp::request_id`). So a row arms a request-scoped barrier on `port.next_request_id()` before it begins the call. Until the call is shown to have reached the server, any other call is refused as busy, as before.
3. **`arrived(arrival)`.** The arrival must name this call's own predicted request ID, and this writer's pid. The port is then free. Calls beside the pending one take the IDs after its own, and `next_request_id` names the next of them. An arrival of another request or another child, or at the attempt's own site, is refused, and so is a second one. A refusal leaves the port as it was.
4. **`arrived_at_exclusive_site(arrival)`.** This is for an arrival at the attempt's own site that, by the row's design, only this call can reach. A01's is `after-first-head-before-ready`, reached only through its pending `POST /v1/admin/cloud-backup/run`. The harness cannot check that claim, but a wrong one shows: a call beside the pending one then answers with the pending call's ID, which refuses the port. A request-scoped arrival is refused here, because `arrived` checks it.
5. **An expected ID for each call.** The pending call, once finished, must answer with exactly its predicted ID; any other refuses the port. Each call beside it must answer with the next counter, as every serialized call must. A proven pending call no longer holds the port, so its answer, a missed deadline or a drop never clears another call's busy flag. Dropped unfinished, or past its deadline, it refuses the port, as any pending call does.
6. **A01's step 4.** Begin the run, wait for the `after-first-head-before-ready` arrival, and call `arrived_at_exclusive_site` with it. Then make the step's probes, release the barrier, and read the run's answer with `finish`.

### Behaviour observed on the real binary

- A PUT paused at `before-new-write-admission` on its own request ID holds nothing that reads need. `GET /ready` (200) and a `GET` of the PUT's ID (404 `not_found`) pass beside it, with the next two IDs. Released, the PUT answers 204 with its own predicted ID. The record is then there, and the next call takes the ID after the two beside it.
- The barrier is reached in the request middleware, after authorization and before the writer fence's admission (`src/server.rs`), so a request paused there holds no database lock.

### A latent race in request 3's live test

The first full verify of this step passed 79 of 80 tests. `parks_hold_the_monitor_and_shutdown_until_unparked` failed at a journal lookup after A's exit, with "the journal holds the event", yet every event it looks for is in the journal log it retained. `WriterProcess::wait_exit` returns once the child is reaped, while A's stderr drain, which captures the journal, can still hold A's last frames: here the shutdown's `park_point_completed`, written just before A exits. The test now waits for A's drains (`handle().drains_done`) before that read, as the target's other reads after an exit already do. `terminate`, `kill`, `wait_tool` and `events_after_exit` wait for the drains themselves. The test's lookups before A's exit cannot race: one drain takes stderr's journal and log frames in order, and the frames they look for come before the `writer_fenced` event the test waits for. A row that reads a journal or log events after `wait_exit` must wait for the drains in the same way.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red | The two new tests ran, in a mirror only, against skeletons: `PendingHttp::request_id` answering "skeleton", and `reserve`, behind `arrived` and `arrived_at_exclusive_site`, refusing as not implemented. Both failed at their first assertion, on the predicted ID: "skeleton", not `4242-1` or the PUT's `<pid>-1`. |
| **EXECUTED** | The race in request 3's test | In a mirror only, a 2 s delay in the stderr drain on the shutdown's `park_point_completed` frame makes the race deterministic. Without the new wait, the test failed exactly as the verify had (`tests/ha_disposable_writer_azurite.rs:4336`, "the journal holds the event"), in 9.61 s. With it, the test passed in 5.86 s. |
| **EXECUTED** | Green | The full verify ran on the branch, with HA `82bc8c28` merged and request 9 on it: 80 passed in 102.07 s, with no warning. Its first run, before the race fix, passed 79 (above). The two new tests also passed on their own, with the registry test: 3 passed in 17.26 s. The roots that the failed runs kept (the first verify's and the race's red) were removed after inspection. No other root of these runs and no `dd009` container remained. The 59 other roots in `/tmp` predate these runs: 50 of S3's rows, and 9 of this target's cases from earlier runs. |
| **EXECUTED** | Mutants | J01-J15: 15 of 15 were killed on the first attempt, each for its own reason, and no stray process was left. **The arrival checks (J01-J05).** J01 (an arrival of another request passes), J02 (another child's) and J03 (one at the attempt's own site) each let one of the synthetic test's three wrong arrivals through. J04 lets `arrived_at_exclusive_site` take a request-scoped arrival, and J05 lets a second arrival through. Each fails at the refusal it removes. **The counter and the busy flag (J06-J11).** J06 (the counter not moved past the pending call) names `4242-1` as the next ID, not `4242-2`. On the real binary, the call beside the PUT answers with the ID after the PUT's, which the unmoved counter refuses. J07 (the port left busy) refuses the call beside it as busy, on both. J08 (a proven call settled as one that holds the port) checks the pending call's answer against the running counter, which expects `-4`, so its own `-1` is refused, on both. J09 (any answer of a proven call accepted) passes an answer with another ID, `4242-3`. J10 (a proven call's answer clears the busy flag) frees the port while the `GET /health` beside it is pending. The next call is then sent, and the fake writer, which has answered every call it expected, refuses the connection, where the port should have refused the call as busy. J11 (a proven call dropped unfinished leaves the port usable) lets `next_request_id` answer `4242-3` after the drop. **The arrival `wait_arrival` makes (J12, J13).** On the real binary, J12 (an arrival at the attempt's own site) and J13 (another child's pid) fail the arrival assertion. **The predicted ID (J14, J15).** J14 (`request_id` one past the prediction) and J15 (the prediction taken as the last counter, not the next) fail the predicted-ID assertion on both tests, with `-2` and `-0`. **Earlier mutants.** The 32 earlier mutants in `http.rs` and `control.rs` (M14-M18, Q01-Q09, S01-S04, S11-S13, S20, S21, S23, S25, T01-T05, X04 and Y14) were run again on the refactored code: all were killed, each by the test that targets it. M14's and Q08's anchors follow the refactored code. All 366 mutant anchors apply (`--check`) on the final tree. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree, `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) reports no warning, and neither does `cargo +1.89.0 check` of the target on Linux: in full in the first verify, and again for the fixed target. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py` and the HA PowerShell suites | `ci_workflows.py`: 72 tests, OK. Every suite of CI's HA PowerShell job passes on this step's code: all 19 runs, on pwsh and on Windows PowerShell 5.1. `s8-scenarios.test.ps1` passes 584 checks on both shells, also with this section in place. |
| **EXECUTED** | CI replay | On the branch itself, the job's build, run and sanitize scripts ran verbatim from `ci.yml`, with S7a's substitutions. **Build:** every `HA_AZURITE_TARGETS` entry built with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`: `All 4 HA Azurite targets passed.` They ran 1, 80, 10 and 2 tests, in 46, 184, 76 and 10 s. S3's target, built against this step's `Control::wait_arrival`, passed all 10. No fixture root of the run and no `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). |

## R01 and R03: same-E contenders and a second transfer

**Status (2026-12-04): EXECUTED on Linux.** These are the first two of S7a's own rows under decision 22(g), in the order the coordinator approved after a read-only mapping at HA `86ce6582`. At that base D0-D5, D7 and D8 have landed and all eleven barrier sites have production call sites, so each of S7a's rows (R01, R03, N01, F01, F02, B01-B03, B10, B11 and C01) is unblocked except for its D6 portion. The rows build on request 7 (`9e887ac7`), with HA `86ce6582`, `8cf10798` and `6e048e18` merged into this branch (`fc54f21e`, `192f49c0` and `8652def1`). Only the target and this document change.

### Delivered

| Path | Content |
|---|---|
| `tests/ha_disposable_writer_azurite.rs` | 83 tests. New: `r01_same_e_contenders_a_released_first`, `r01_same_e_contenders_b_released_first` and `r03_a_second_transfer_refuses_both_prepared_claims`, with the rows' helpers `Prepared`, `prepare`, `attempt_object` and `r01_same_e_contenders`. |

### Contracts as implemented

1. **A prepared contender.** `prepare` starts a disposable writer with a control on the given authority files, sends `go`, and waits for its attempt at the expected tenant and epoch. Before `continue` it arms `after-restore-before-claim@1`, and, for a contender that must park once it has claimed, the pre-bind `after-claim-before-first-head@1` (decision 22(h)). The arrival at `after-restore-before-claim` shows the contender prepared: restored from its one observation of the record, and parked before its one claim. A second contender runs on its own image root (`AuthorityFiles::writer_root`), so the roots and the nonces differ.
2. **Witnesses.** Every attempt is read with S2's offline reader (`image_root::attempts`) and compared whole as an `AttemptView`: installation, scope, lineage, epoch, nonce, the base H1's set ID, epoch and sequence, and the outcome. A prepared contender reads `Unresolved` at stage `restored`. A winner reads `Claimed`, with the claim's epoch and revision, the writer-ID prefix from its `writer_authority_claimed` event, and its claim time. A loser reads `Quarantined`, with reason `writer_authority_conflict`, stage `restored` and no claim.
3. **Published receipts.** The coordination container's objects under the target's prefix, `writer-attempts/v1/e-<E:020>/`, are listed whole. The one `claim.json` must hold exactly the winner's `receipt.json` bytes.
4. **A stale claim's release.** A stale claim can refuse and exit before release's own reply is written. So `Control::release` must answer either `Ok` or exactly the child's typed refusal, `writer_authority_conflict` (409). The contender must then exit with status 1, and the refusal line it printed must carry the same code and status. Its events are read only once its drains have finished (`events_after_exit`).

### R01: same-E contenders

`r01_same_e_contenders(case, winner)` runs once with A released first, and once, on a fresh fixture, with B released first.
1. After the bootstrap, A and B start at E=2 from R(2), each on its own root, and both are prepared. The record is still exactly R(2), with its revision and ETag. Each root holds exactly its own `Unresolved` attempt at `restored`. Neither contender has a listener, and no claim receipt is published.
2. Released first, the winner claims and parks before its first head. The record is C_W(2): R(2) with a writer present and a new revision and ETag. The winner's attempt is R_W, and the one published `claim.json` holds exactly its `receipt.json`. The winner has no listener.
3. Released next, the loser's claim, prepared from the same unclaimed version, loses its compare-and-swap. It refuses `writer_authority_conflict` (409), not `writer_authority_claimed`, and exits 1. It logs no `writer_authority_claimed` event, has no listener and no journal violation, and its attempt is Q_L(`writer_authority_conflict`, `restored`) with no receipt. The record is still exactly C_W(2), and `claim.json` is still the only receipt.
4. Released, the winner binds, confirms its baseline (`writer_archive_baseline_confirmed` with its attempt prefix), and answers `GET /ready` 200 with `x-vlite-epoch: 2`. The record is S_W(2,H_W;H1): Serving, with a head H_W of epoch 2 and a new set, and the base still H1. R_W and Q_L are unchanged.

### R03: a second transfer against a prepared successor

1. A starts at E=2 from R(2) and is prepared. A transfer from A's control host, conditioned on the `show` just before it, takes the record to T(H1) at 3, read back exactly (`bootstrap::check_transferred`). A second transfer from A's host is refused locally as one-shot, with nothing sent: the consumed transfer is never retried.
2. B starts at 3 from that record, on its own root, and is prepared, and the record is unchanged. A transfer from B's control host, while B is prepared, takes the record to 4, still with base H1, read back exactly.
3. Each root holds exactly its contender's `Unresolved` attempt at `restored`, at the contender's own epoch (A's at 2, B's at 3), with H1 as its base. Neither contender has a listener.
4. Released, both stale claims lose their compare-and-swap, each as R01's loser does: 409 `writer_authority_conflict`, exit 1, no claim event, no HTTP, and Q(`writer_authority_conflict`, `restored`) with no receipt. No claim receipt is published at 2, 3 or 4.
5. The record ends exactly as the second transfer left it, with its revision and ETag: (4, Recovering, head null, base H1, no writer).

### D6 (ruling (a))

Each row asserts the S2 witnesses that have landed, and labels its S6 portion. R01's D6 portion, the loser's classification (quarantined at its own E, and never eligible as a retired epoch), is **INCOMPLETE**. R03's, that neither stale attempt is ever resumed or resurrected, is **INCOMPLETE**. Neither row asserts any part of D6, so both stay classified INCOMPLETE.

### Behaviour observed on the real binary

- A prepared contender's claim is conditioned on its one observation. With both contenders prepared, the record keeps its revision and ETag. The loser's refusal is the lost compare-and-swap's, `writer_authority_conflict`. A claim that read the record again would see the winner's claim and refuse `writer_authority_claimed` instead (H02, below).
- The claim step quarantines its own failure with the failure's reason. Without that quarantine (H04), the drop of the startup's prepared image still quarantines the unclaimed attempt at `restored` (`PreparedImage`'s `Drop`), but with `internal_error` ("the writer startup stopped before its claim"). The rows' exact reason tells the two apart.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red, by mutation | Everything these rows assert is already in HA, so each row passed against the real server on its first run, and a first green run proves nothing by itself. As for S3's rows, the red evidence is by mutation of the server: H01-H10, under Mutants. The first runs: R01's two tests with the registry test, 3 passed in 13.62 s; R03 with the registry test, 2 passed in 24.13 s. |
| **EXECUTED** | Green | The full verify ran on the branch with HA `6e048e18` merged (`8652def1`): 83 passed in 173.53 s, with no warning. An earlier full verify, before that merge and before clippy's one finding (below), also passed 83, in 266.87 s, with the mutant runs alongside. No root of these runs and no `dd009` container remained. The roots that the mutant kills retained were removed after inspection, and so were the root and the two containers of a verify stopped mid-run for the merge. The 46 other roots in `/tmp` predate these runs: 37 of S3's rows, and 9 of this target's cases from earlier runs. |
| **EXECUTED** | Mutants | Ten server mutants, each written into a scratch copy of the tree, were run against the row named, and each was killed on its first attempt for its own reason, with no stray process left. **R01 (H01-H05), on `r01_same_e_contenders_a_released_first`.** H01 (the claim's compare-and-swap matches the record's current ETag, a blind write): the loser claims too, logs `writer_authority_claimed`, and fails "the loser never claimed". H02 (the claim reads the record again and refuses a claimed record as claimed): the loser refuses `writer_authority_claimed`, not `writer_authority_conflict`. H03 (a quarantine records stage `intent`, not the stage reached): Q_L's stage is `intent`. H04 (a failed claim is not quarantined by the claim step): Q_L's reason is `internal_error`. H05 (a lost compare-and-swap labelled `writer_authority_claimed`): the loser's refusal code. **R03 (H06-H10), on `r03_a_second_transfer_refuses_both_prepared_claims`.** Each fails on A, the first stale claim released. H06 (H01's blind write): A's stale claim succeeds, and A, with no barrier left, goes on to serve, so the row fails at A's exit deadline ("writer-a ... did not exit before the deadline"). H07 (H03's stage): A's Q is at `intent`. H08 (H04's missing quarantine): A's Q has `internal_error`. H09 (H05's label): A refuses `writer_authority_claimed`. H10 (a claim that adopts the record current at its compare-and-swap, not the prepared one): A's claim succeeds against the second transfer's record, at 4. A's own receipt step then refuses a claim of another epoch, `internal_error` (500, "only a restored attempt records its own epoch's claim, once"), and the row fails at A's refusal code. H01-H05 ran on the rows' first form, before `cargo fmt` reflowed the new code, and H06-H10 on the formatted code. Clippy's one change (below) came after both, and compares the same values. All 376 mutant anchors apply (`--check`) on the final tree. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On the final tree, `cargo +1.100.0 fmt --all -- --check` and `git diff --check` are clean. Clippy 1.100.1 (workspace, all targets, all features, `-D warnings`) reports no warning, and neither does `cargo +1.89.0 check` of the target on Linux. Clippy's one finding on the rows' first form, `cloned_ref_to_slice_refs` on `[claim_name.clone()]` in R01's receipt list, is fixed with `[claim_name.as_str()]`, which compares the same values. The Windows `cargo check --locked --features server,ha-fault-barriers --tests` is warning-free. |
| **EXECUTED** | `python tests/ci_workflows.py`, the HA PowerShell suites and `s8-scenarios` | `ci_workflows.py`: 72 tests, OK. Every suite of CI's HA PowerShell job passes on this step's code: all 19 runs, on pwsh and on Windows PowerShell 5.1. One of them, `qualify-disposable-writer.test.ps1` on Windows PowerShell 5.1, first failed when this shared machine ran out of resources (Windows refused a file removal with "Insufficient quota", and the WSL VM stopped). Run again alone, it passed all 2282 checks. `s8-scenarios.test.ps1` passes 584 checks on both shells, also with this section in place. |
| **EXECUTED** | CI replay and CI duration | On the branch itself, the job's build, run and sanitize scripts ran verbatim from `ci.yml`, with S7a's substitutions. **Build:** every `HA_AZURITE_TARGETS` entry built with no warning. **Run**, with `HA_AZURITE_TARGETS=cloud_backup_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`: `All 4 HA Azurite targets passed.` They ran 1, 83, 15 and 2 tests, in 89, 227, 158 and 14 s. No fixture root of the run and no `dd009` container remained. **Sanitize:** passed, and a directory named `*.key` still fails the step (exit 1). **CI duration (ruling (d)).** In HA's batch CI this target ran 76 tests in 41 s (run `47226841851`, batch 36), 77 in 44 s (`47239786552`, batch 38) and 78 in 41 s (`47247019076`, batch 39). Here, on a shared machine, R01's two tests and R03 took 13.62 s and 24.13 s in their first runs, each with the registry test. The target's CI time is about a fifth of its time here, so these rows should add well under a minute in CI (an estimate, not a CI measurement), far below ruling (d)'s 10 minutes. |

## N01: an occupied attempt is refused and kept

**Status (2026-12-04): EXECUTED on Linux.** N01 is the next row in the approved order, after R01 and R03 (`7789cb9b`). It builds on HA `db195bc0` (batch 43), which carries R01, R03 and the CI lib-tests commit (`d4951c33`): this branch fast-forwarded to it. Only the target and this document change.

### Delivered

| Path | Content |
|---|---|
| `tests/ha_disposable_writer_azurite.rs` | 84 tests. New: `n01_an_occupied_attempt_is_refused_and_kept`, with its helpers `file_digests`, `changes` and `occupy`. |

### Contracts as implemented

1. **A retained first allocation.** A is prepared at E from R(E) with R01's `prepare`, then killed by its pid while it is parked at `after-restore-before-claim@1`. The kill is SIGKILL after the grace (`Termination::AfterKill`, signal 9). S2's offline reader then reads one attempt: A's, `Unresolved` at stage `restored`, with no receipt and no Q.
2. **B's own nonce.** B starts at the same E on the same image root. No control sets a nonce: B's authentic `wait-attempt`, after `go`, announces its nonce at the expected tenant and epoch before its allocation, and B parks there until `continue`. B's nonce differs from A's.
3. **The collision fixture.** Before B continues, `occupy` copies A's intent `intents/a-<A>.json` and its whole attempt directory `a-<A>/` to B's names in the same epoch directory. In every JSON witness A's nonce is replaced by B's, and every other file is copied byte for byte. Each entry keeps its source's mode and is created new, never over an existing name. The server's own offline reader then reads two attempts, A's and one of B's nonce, identical but for the nonce. This is the strict retained-attempt fixture N01's row asks for. It is fixture-induced, not two natural draws of one nonce.
4. **Witnesses.** Just before B continues, the harness takes the root's tree (`image_root::tree`, every name with each witness's bytes), the SHA-256 of every regular file under the root (`file_digests`, which fails on a link or a special file), the capacity ledger, and the record, which is exactly R(E). After B exits, `changes` lists each name added, removed or changed.

### The row

1. Continued, B refuses. `Control::continue_attempt` must answer either `Ok` or exactly B's typed refusal, since B can refuse and exit before continue's own reply is written. B exits 1, and its refusal line has `writer_image_attempt_exists` (409) with "the attempt's intent already exists": the create-new intent collides, before the attempt directory is reached. B logs no `writer_image_restored`, `writer_authority_claimed` or `writer_image_quarantined` event, and has no listener and no journal violation.
2. Under the root, exactly two names change, in the tree and in the bytes. B's history registration, `<fp>/e-<E:020>/history/<B>.json`, is added, and `capacity-v1/ledger.json` changes. Everything else is kept byte for byte: the occupied intent and directory, A's attempt and `capacity-v1/volume.json`. Nothing is overwritten, adopted or claimed, and no Q is written into the occupied attempt.
3. The ledger's revision moved by exactly 2, for B's restore reservation and its one release (`release_unused`, review F1). Without its revision the ledger is unchanged: the reservation is released, and nothing else is charged or released.
4. The offline reader still reads exactly the two attempts it read before. The record is still exactly R(E), with its revision and ETag, and no claim receipt is published at E.

### D6 (ruling (a))

- **Asserted:** C2c's per-nonce history, as no-resume history. B's registration has schema `vlite.writer-image-history/1`, operation `start-<B>` and child `a-<B>`. Its attempt is exactly the attempt record that the occupied intent names, its volume is `capacity-v1/volume.json`'s, and its process is B: `linux`, B's pid and this host's boot ID. Its binary SHA-256 is that of the `vlite-server` the harness launched. No claim request (`<B>.claim.json`) is written.
- **INCOMPLETE:** S6's classification, that the duplicate is inventoried as one and refused, never resumed.

N01 therefore stays classified INCOMPLETE.

### Behaviour observed on the real binary

- B registers before it allocates, and its registration stays after the refusal. So S6's inventory sees B's start, naming `a-<B>`, beside an intent and a directory at that name that B never created: exactly the duplicate S6 must classify.
- The collision is reported at the intent, the first create-new step, and the occupied directory is never reached. A start that wrote its intent over the occupied one (Z01, below), or adopted it (Z02), goes on to the directory and refuses there with the same code, 409 `writer_image_attempt_exists`, but "the attempt's directory already exists". The row's message tells the two apart.
- Before B continued, the ledger held no reservation: A's restore had released its own once the restore ended, before A parked (`release_restore`). B's restore reservation, taken after `continue`, is released once by the refusal, so the ledger ends with none again, two revisions on.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red, by mutation | Everything N01 asserts is already in HA, so the row passed against the real server on its first run: with the registry test, 2 passed in 10.74 s. As for R01 and R03, the red evidence is by mutation of the server: Z01-Z06, under Mutants. |
| **EXECUTED** | Green | The whole target on Linux, `-- --ignored --test-threads=1`: on HA `db195bc0` with N01, 84 passed, 0 failed, in 320.19 s, with the mutants' rerun (below) sharing the machine; on `d4951c33` with N01, before the fast-forward, 84 passed in 142.79 s. Neither run left a fixture root of its own or a `dd009` container. When the `db195bc0` run ended, the two roots under `/tmp` were Z01's and Z02's, retained by their kills, which had finished by then. |
| **EXECUTED** | Mutants | Six server mutants, each written into a scratch copy of the tree, were run against `n01_an_occupied_attempt_is_refused_and_kept`, and each was killed on its first attempt for its own reason, with no stray process left. Z01 (the intent is written over an existing one, not created new) and Z02 (an existing intent is adopted, not refused): B goes on to its attempt directory and refuses there, still 409 `writer_image_attempt_exists` but with "the attempt's directory already exists", so the row fails at its intent-collision message. Z03 (the history registration follows the allocation): the allocation refuses first, so no registration is written, and the root's changes hold only the ledger ("the names and witnesses"). Z04 (a refused allocation keeps its restore reservation): the ledger's revision moved by 1, not 2, and keeps B's reservation. Z05 (a collision writes a quarantine into the occupied attempt): the root's changes add `a-<B>/quarantine.json` into the occupied attempt ("the names and witnesses"). Z06 (the collision labelled `writer_authority_unavailable`, G6's old code): B's refusal line has 503 `writer_authority_unavailable`, not 409 `writer_image_attempt_exists`. The kills took 134 to 605 s each on this shared machine, build included. After the fast-forward to HA `db195bc0`, the six ran again from a frozen copy of the final tree, and each was killed again on its first attempt for the same reason, with no stray process (113 to 680 s each, the first with its build). The roots that the kills retained were removed after inspection, and no `dd009` container remained. All 382 mutant anchors apply (`--check`) on the final tree. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | On HA `db195bc0` with N01: `cargo fmt --all -- --check` and `git diff --check` clean; `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings` exit 0 on Linux (492 s); `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite` exit 0 on Linux (141 s); and on Windows, `cargo check --features server,ha-fault-barriers --tests` exit 0 with no warning (249 s). The same four were clean on `d4951c33` with N01. |
| **EXECUTED** | `python tests/ci_workflows.py`, the HA PowerShell suites and `s8-scenarios` | `ci_workflows.py`: 73 tests, OK; this step changes no workflow. Of the HA PowerShell job's suites, only `s8-scenarios` (`s8-scenarios.ps1` and its test) reads this target or this document, and `scripts/build_site_docs.py` reads only `docs/*.md`. `s8-scenarios.test.ps1` passes 584 checks on pwsh and on Windows PowerShell 5.1, with this section in place. The job's other suites read neither file and were not run again for this step: all 19 of the job's runs passed on the code it builds on (R01 and R03's ledger). |
| **EXECUTED** | CI replay and CI duration | The ha-azurite lane, replayed on Linux from `ci.yml` on HA `db195bc0` with N01 (`s7b_ci_replay.py`). The build step built every target in the lane, with no warning. The run step ran `cloud_backup_azurite`, this target, S3's `ha_disposable_writer_admission` and `authority_bootstrap_azurite`, and the lib row's 2 named tests, whose fresh `ha-lib-…` container was created (201) and deleted (202). All 5 passed, this target 84 of 84 in 292.37 s on this shared machine. No fixture root or `dd009` container was left. The sanitize step's replay removed the removable fixture's entries and refused the `*.key` directory, as it must. In CI, batch 43 (`db195bc0`) ran the target's 83 tests in 47.59 s. N01 adds about 10 s locally, so the target should stay near a minute in CI. |

## The E=3 seeded base (ruling (b))

**Status (2026-12-04): EXECUTED on Linux.** This is the seeded base of the coordinator's ruling (b), for the rows whose restore must replay archived frames: B11 and F02 at `during-restore-replay@2`. It is also the base of the rows whose B reads the seed records (ruling 1 of "R02, the seed-publish bootstrap and S3's first tranche"): B03 now, and B01, B02 and B10 later; C01 runs on it beside B11. Ruling (c) also named it for F01, if the empty H1 gave F01 fewer than two download writes. H_seed gives one, as H1 does, and the coordinator's ruling on (c) keeps F01 on H1. It builds on N01 (`72ddf981`) and the B04 lines (`4047b057`), which HA carries since batch 46: this branch fast-forwarded to `faee6bd4`. The seeding was developed, and its mutants run, on HA `db195bc0`; its last verify ran on `faee6bd4`. Only the support layer, the target and this document change.

### Delivered

| Path | Content |
|---|---|
| `tests/support/ha_disposable_writer/seeding.rs` | New: `Fixture::bootstrap_seeded`, which returns a `Seeded`; `SEED_RECORDS` and `SEED_ROOT`; and the pure checks `check_seed_head`, `index_key` and `check_seed_index`. |
| `tests/support/ha_disposable_writer/mod.rs` | Declares `seeding`. |
| `tests/ha_disposable_writer_azurite.rs` | 86 tests. New: `seeding_checks_refuse_any_single_field_mismatch` and `seeded_bootstrap_freezes_two_archived_checkpoints_as_the_base`. The target's module documentation now lists the rows that have landed. |

### Contracts as implemented

1. **The steps.** `bootstrap_seeded` runs the authentic bootstrap to R(2), with H1 as its base. Then a seeding writer, a disposable-v1 writer with a control on its own image root `seed` beside A's, restores H1 at E=2, claims, and publishes its own baseline (`writer_archive_baseline_confirmed`, then `writer_archive_initial_base_published`, once that first cycle ended). For each of the two seed records it sends one `PUT` (204), then two archive triggers. It stops the seeding writer on TERM (`AfterTerm`), checks the record and H_seed's index, and transfers from that record to R(3).
2. **No timed wait.** The archive runtime's poller takes the runtime's busy flag before it consumes a trigger (`backup_policy.rs`: `try_busy`, then `consume`), so a trigger is consumed only while no cycle runs. The first trigger after a record's 204 starts a cycle that cuts the log after that record's commit. The second trigger's consumption proves that cycle ended, so the next record commits after the cut, into a checkpoint of its own. With one trigger per record, the next `PUT` could commit before the first cycle's cut, and the two records could share one checkpoint, depending on timing.
3. **S_A(2, H_seed; H1).** Once the seeding writer has stopped, `show` reads the record serving at 2 with its writer present, H1 still the base, and a head of epoch 2 (`successor::check_serving`). `check_seed_head` also requires H_seed in the seeding writer's own baseline set, not H1's, and naming an archive index.
4. **H_seed's index.** An HA head names its archive index by digest: the object `<prefix>sets/<set ID>/objects/<index_sha256>` in the data container (`index_key`), with schema `vlite.cloud-backup-ha-archive/1`, written anew at each checkpoint. A legacy archive's `archive.json` is never the HA index. `check_seed_index` requires the object's bytes to hash to the head's `index_sha256`, H_seed's set, and exactly one checkpoint per seed record, each the seeding writer's (schema `vlite.cloud-backup-ha-checkpoint/1`, at E=2), contiguous from the baseline sequence to H_seed's sequence and chain.
5. **R(3).** `authority prepare-transfer`, conditioned on step 3's `show`, then `show`: (3, Recovering, head null, base H_seed, writer null), the transfer's CAS and readback identical (`bootstrap::check_transferred`). Seeded rows run at E=3 with E+1 = 4, and read H1 as H_seed in their oracles. `Seeded::records()` names the two records for a successor's probes.

### Self-tests: ruling (b)'s three pins

- `seeding_checks_refuse_any_single_field_mismatch`, on synthetic values. It runs the three pure checks on a valid head and index, then refuses each single-field mismatch with its reason. These are: H_seed in H1's set, or naming no index; bytes that do not hash to the head's digest; another count of records; the legacy schema; another set; no baseline sequence; no checkpoint list; one checkpoint fewer; a checkpoint's schema; a checkpoint of another epoch; an empty span; an overlap; a checkpoint with no chain; another chain; and a head whose sequence or chain the index does not end at.
- `seeded_bootstrap_freezes_two_archived_checkpoints_as_the_base`, against the real binary.
  1. **H_seed's index is present.** It is the one object listed at its key in the data container, and its bytes hash to H_seed's `index_sha256`.
  2. **Two checkpoints.** They span C0 to C0+1 and C0+1 to C0+2, one record and one commit each, where C0 is the baseline sequence, and H_seed is at C0+2.
  3. **prepare-transfer froze the base at H_seed.** The record is R(3), whose base is exactly H_seed.

  A writer at 3 then restores H_seed. Armed before `continue`, `during-restore-replay@2` arrives: the restore replays at least two frames, and the index lists exactly two. Released, the writer claims at 3, its attempt restored from H_seed, and serves both seed records with their exact vectors.

### Behaviour observed on the real binary

- The seeding writer publishes its own baseline, so H_seed is in a set of its own, not H1's: `writer_archive_initial_base_published` follows `writer_archive_baseline_confirmed`, as for any disposable writer's first start.
- Each record's `PUT`, followed by two consumed triggers, gave exactly one checkpoint of one commit: the index lists C0 to C0+1 and C0+1 to C0+2, where C0 is the seeding writer's baseline sequence, and H_seed sits at C0+2, at E=2.
- The index is a content-addressed object: the one name listed at `<prefix>sets/<set ID>/objects/<index_sha256>`, whose bytes hash to that name's digest.
- After TERM the record still serves at 2 and names the stopped writer. A stop releases nothing, so the transfer is what freezes H_seed.
- A writer at 3 restoring H_seed reaches `during-restore-replay@2` before its claim, so the base replays at least two archived frames. Released, it claims at 3, its attempt restored from H_seed, and both seed records read back 200 with their exact vectors.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red, by mutation | The seeding is new harness behaviour. Its pure checks and its real-binary test were written with it, so, as for request 13, the red evidence is by mutation. SD01 to SD07 each break one thing the seeding module checks or does, and SD08 breaks the server's transfer. Each fails the test that pins it (Mutants). |
| **EXECUTED** | Green | The whole target on Linux, `-- --ignored --test-threads=1`. On HA `db195bc0` with N01 and the seeding, after the two lint fixes below: 86 passed, 0 failed, in 437.24 s. Before the fixes, which change only two types in the checks test: 86 passed in 216.45 s; the seeding's two tests and the registry alone, built from scratch, 3 passed in 14.77 s; and on `d4951c33` with N01, during development, 3 passed in 17.67 s. On HA `faee6bd4`, with the rows built on the seeding, B03, C01, B11, F01 and F02: 92 passed, 0 failed, in 207.18 s. When it ended no `dd009` container remained, and the six fixture roots under `/tmp` were not its own: they were there before it began, retained by S2's validation runs of its membership wiring, against its own Azurite (port 10021). No run left a fixture root of its own or a `dd009` container. When the fixed 86-test run ended, the one root and two containers left carried the process ID of a live case of B03, C01 and B11's verify, which ran beside it. When the 216.45 s run ended, the two roots were B03's, retained by mutant kills of those rows. |
| **EXECUTED** | Mutants | Eight mutants, each written into a scratch copy of the tree and run against the seeding's tests, were each killed on their first attempt for their own reason, with no stray process left:<br>- SD01 (the index key names a legacy `archive.json`): the seeded test's `GET` of that key answers 404 `BlobNotFound`.<br>- SD02 (a head that names no index passes `check_seed_head`): the checks test finds that head accepted.<br>- SD03 (the index's bytes not checked against H_seed's digest): one flipped bit fails as "not JSON", not "do not hash".<br>- SD04 (one seed record): the index spans `[(0, 1)]`, not `[(0, 1), (1, 2)]`.<br>- SD05 (the count not checked): another count of records passes.<br>- SD06 (each record's `PUT` after its two triggers): the second record is not archived before the stop, and "the index lists 1 checkpoints, not 2".<br>- SD07 (contiguity not checked): the overlapping checkpoint passes.<br>- SD08 (server: `prepare-transfer` keeps an existing base instead of freezing the head): the seeded transfer's readback fails, "the base is not the seeded head".<br>A mutant that drops the proof trigger is not among them: whether its two records then share a checkpoint depends on timing (contract 2), so its outcome would not be deterministic. The kills of the pure checks took 6 to 9 s, those of the real-binary test 12 to 26 s, and SD08's, a server change, 564 s with its build. The four roots the real-binary kills retained were removed after inspection, and no `dd009` container remained. All 390 mutant anchors then applied (`--check`) on that tree. SD08's file, `src/server/authority.rs`, is byte-identical on `faee6bd4` (`git diff db195bc0 faee6bd4` does not touch it), and all 403 anchors, the later rows' included, apply there. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | `cargo fmt --all -- --check` and `git diff --check` clean. Clippy 1.100.1 first refused two lints in the checks test: `type_complexity` on the single-field cases' `Vec<(&str, Box<dyn Fn(&mut Value)>, &str)>`, now a `Change<'a>` alias, and `cloned_ref_to_slice_refs` on `[key.clone()]`, now `std::slice::from_ref`. On the fixed tree on `db195bc0`, clippy of this target with `server,ha-fault-barriers`, exit 0 (86 s). On `faee6bd4`, with the rows built on the seeding: `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`, exit 0 (394 s); `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite`, exit 0 (103 s); and on Windows, `cargo check --features server,ha-fault-barriers --tests`, exit 0 with no warning. |
| **EXECUTED** | `python tests/ci_workflows.py` and `s8-scenarios` | `ci_workflows.py`: 73 tests, OK, on `faee6bd4` (Windows). `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 596 checks passed on pwsh and on Windows PowerShell 5.1; HA's batches 44 to 46 grew the suite from 584 checks. |
| **EXECUTED** | CI replay and CI duration | The ha-azurite job's build, run and sanitize steps, replayed from `ci.yml` on Linux, on `faee6bd4` with the rows built on the seeding: the build, 903 s, with 0 warnings; the run, 528 s, every row passed: this target 92 in 273.09 s, `ha_disposable_writer_admission` 15 in 175.83 s, `cloud_backup_azurite` 1 in 62.61 s, `authority_bootstrap_azurite` 2 in 9.16 s, `writer_membership_azurite`, which batch 44 added, 1 in 0.66 s, and the lib row 2 in 0.64 s, its fresh `ha-lib-…` container created (201) and deleted (202). After the run no `dd009` container remained, and the six fixture roots under `/tmp` were still only S2's. The sanitize check passed, with its deliberate `*.key` refusal. In CI, batch 46 ran this target at 84 tests in 50.59 s (run 47295418837, job 144914580591). Locally the seeding's two tests take about 15 s (3 in 14.77 s with the registry). |

## B03, C01 and B11: attempts that never claim

**Status (2026-12-04): EXECUTED on Linux.** These are the next rows in the approved order, after the E=3 seeding (`c3bb59ea`), which they build on, on HA `faee6bd4`. They were developed, and their mutants run, on HA `db195bc0`; their last verify ran on `faee6bd4`. Only the target and this document change.

### Delivered

| Path | Content |
|---|---|
| `tests/ha_disposable_writer_azurite.rs` | 89 tests. New: `b03_a_transfer_refuses_a_restored_claim`, `c01_a_crash_before_the_claim_is_kept_not_resumed` and `b11_a_replay_crash_is_kept_not_resumed`. C01 and B11 share `killed_then_fresh` and its `Crash`, which names where A is killed. The module documentation lists the rows. |

### The rows

1. **B03, a restored attempt loses its claim to a transfer.** It runs on the seeded base, since B's probe reads a seed vector (ruling 1 of "R02, the seed-publish bootstrap and S3's first tranche", and ruling (b)), so H1 reads as H_seed. A starts at E=3 from R(3) and is prepared: restored, and parked before its claim (`after-restore-before-claim@1`), with I_A and its restored witness and no listener. A transfer from A's control host, conditioned on the `show` just before it, takes the record to exactly T(H_seed) at 4 (`bootstrap::check_transferred`). Released, A's claim, prepared from R(3), loses its compare-and-swap. A refuses `writer_authority_conflict` (409) in its structured startup error, not an HTTP reply, exits 1, never logs `writer_authority_claimed`, and never listens. It is quarantined at `restored`, Q_A(`writer_authority_conflict`, restored), with no receipt, and no claim object is published at 3 or 4. The record is still exactly T(H_seed). B then starts at 4 on its own root (`start_successor`, rule 11) and reaches S_B(4, H_B; H_seed) with R_B and no Q_B: `/ready` 200, an absent ID 404 `not_found`, each seed record 200 with its exact vector, and the designated `PUT` 204 and its `GET` 200. After B, `show` is exactly S_B, and Q_A is as it was.
2. **C01 and B11, A killed before it claims, then a fresh B (`killed_then_fresh`).** Both run on the seeded base (ruling (b)): `bootstrap_seeded` gives R(3) with H_seed frozen, two archived checkpoints. A starts at 3 with a control. It is armed at its row's barrier before `continue`, waits there, and is killed by its pid (SIGKILL, reaped). C01's barrier is `after-restore-before-claim@1`, once restored. B11's is `during-restore-replay@2`, at its second replayed frame. Then:
   - **A, as the kill left it.** No listener, and no `writer_authority_claimed`. The server's offline reader reads exactly one attempt, A's, `Unresolved` at C01's `restored` or B11's `intent`, from H_seed, with no receipt and no Q. A's `image.json` is at that stage. For C01, its `restored` witness names H_seed's commits and the exact length and SHA-256 of A's `database.vlite`. For B11, it names none, since the image is partial. A's history registration exists, with no claim request.
   - **The record.** It is still exactly R(3), revision and ETag included, and no claim object is published at 3.
   - **B.** B starts at 3 on the same root, with a control and a fresh nonce. It reaches its baseline (`writer_archive_baseline_confirmed` at 3, for B's nonce), then `/ready` 200, and each seed record 200 with its exact vector. `show` is S_B(3, H_B; H_seed) (`successor::check_serving`), with H_B in a set of B's own. The reader reads R_B, B's attempt claimed at 3 from H_seed (`successor::check_attempt`), and A's attempt exactly as before. A's attempt directory, its intent and its registration hash byte for byte as they did after the kill.

### D6 (ruling (a))

| Row | Asserted | INCOMPLETE |
|---|---|---|
| B03 | None: ruling (a) names no landed S6 piece for B03. B starts on its own root, so no-resume is structural here. | S6's classification of A's quarantined attempt. |
| C01 | **No-resume history (C2c):** B's registration names B's own start (`start-<B>`, `a-<B>`, B's pid), and B's claim request exists, while A's registration stays with no claim request. **Capacity:** A's restore released its whole reservation once restored (the restored bytes count in U), so the ledger names no charge of A's, before B and after it, while A's restored bytes stay on the volume byte for byte. | S6's classification of A's retained attempt. |
| B11 | **No-resume history**, as for C01. **Capacity:** A, killed mid-restore, keeps its restore's charge (decision 24(j)): the ledger names exactly one charge of A's, of work `restore`, and B's start, which reserved and released its own, leaves it exactly as it was. | S6's classification of A, with its process-death and provenance evidence. |

All three rows therefore stay classified INCOMPLETE.

### Behaviour observed on the real binary

- C01's A had opened its restored database before it parked: the claim checks the opened service's lineage and sequence against the image first. After the kill, `database.vlite` still hashes to the image witness's `restored.database_sha256`, so that open wrote nothing to it.
- A restore's charge is 512 MiB (536,870,912 bytes) and 4,096 inodes under the generated capacity profile. C01's A released it once restored, so the ledger held none of A's when A was killed. B11's A, killed mid-restore, kept it, and B's admission still had room beside it: B reserved its own and released it once restored, and A's charge stayed.
- B11's A, killed at its second replayed frame, leaves `image.json` at `intent` with no `restored` witness. The reader reads it as unresolved at `intent`.

### Evidence ledger

The environment, Azurite and the target command are as in S7a's ledger.

| Label | Check | Result and boundary |
|---|---|---|
| **EXECUTED** | Red, by mutation | Everything the three rows assert is already in HA, so they passed against the real server on their first run, on HA `db195bc0`: with the registry test, 4 passed in 62.18 s. B03 then moved from H1 to the seeded base, so that B reads the seed records, as ruling 1 of "R02, the seed-publish bootstrap and S3's first tranche" requires; on HA `faee6bd4` it passed on its first run, 2 passed with the registry in 20.88 s. As for R01, R03 and N01, the red evidence is by mutation of the server: BC01 to BC06, under Mutants. |
| **EXECUTED** | Green | The whole target on Linux, `-- --ignored --test-threads=1`. On HA `db195bc0`, with B03 still on H1: 89 passed, 0 failed, in 283.49 s, and when it ended no fixture root or `dd009` container remained. On HA `faee6bd4`, with B03 on the seeded base and F01 and F02 built on these rows: 92 passed, 0 failed, in 207.18 s. When it ended no `dd009` container remained, and the six fixture roots under `/tmp` were not its own: they were there before it began, retained by S2's validation runs of its membership wiring, against its own Azurite (port 10021). |
| **EXECUTED** | Mutants | Six server mutants, each written into a scratch copy of the tree and run against the row it targets, were each killed on their first attempt, at that row's own oracle, with no stray process left:<br>- BC01 (the claim reads the record again before its compare-and-swap) against B03: A's claim gets past its compare-and-swap at the transferred epoch, and A then refuses 500 `internal_error` ("only a restored attempt records its own epoch's claim"), not 409 `writer_authority_conflict`.<br>- BC02 (a refused claim is not quarantined) against B03: Q_A's reason is not `writer_authority_conflict`.<br>- BC03 (the claim request is written before the pre-claim barrier) against C01: A's claim request exists when A is killed.<br>- BC04 (a restored attempt keeps its restore reservation) against C01: the ledger names A's `restore` charge after A's restore.<br>- BC05 (the restore's reservation released before the restore, not once restored) against B11: A, killed mid-restore, has no charge ("A's one charge"). In its first form, BC05 left the release once restored in place as well, so every disposable start released twice and refused at the second release. B11 failed early, at the seeding writer's own start, not at its charge check, so BC05 was reshaped and run again.<br>- BC06 (an admission drops the ledger's other charges) against B11: B's admission removes A's charge ("A's charge, as it was").<br>After B03 moved to the seeded base, BC01 and BC02 ran again against it, on HA `faee6bd4`, and each was killed again on its first attempt at the same oracle: 500 `internal_error`, not 409, in 287.2 s, and Q_A's reason `internal_error`, not `writer_authority_conflict`, in 167.2 s, with no stray process.<br>The kills took 71 to 304 s each on this shared machine, build included. The roots the kills retained were removed after inspection, and no `dd009` container remained. All 396 mutant anchors then applied (`--check`) on that tree. The two server files BC01 to BC06 edit, `writer_authority/disposable.rs` and `image/capacity.rs`, are byte-identical on `faee6bd4` (`git diff db195bc0 faee6bd4` touches neither), and all 403 anchors, F's included, apply there. |
| **EXECUTED** | fmt, clippy, MSRV and Windows | `cargo fmt --all -- --check` and `git diff --check` clean. On `db195bc0`: clippy of this target with `server,ha-fault-barriers`, exit 0 (101 s); `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`, exit 0 (246 s); and `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite`, exit 0 (177 s). On `faee6bd4`, with F01 and F02 on top: `cargo +1.100.1 clippy --locked --workspace --all-targets --all-features -- -D warnings`, exit 0 (394 s); `cargo +1.89.0 check --locked --features server,ha-fault-barriers --test ha_disposable_writer_azurite`, exit 0 (103 s); and on Windows, `cargo check --features server,ha-fault-barriers --tests`, exit 0 with no warning. |
| **EXECUTED** | `python tests/ci_workflows.py` and `s8-scenarios` | `ci_workflows.py`: 73 tests, OK, on `faee6bd4` (Windows). `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 596 checks passed on pwsh and on Windows PowerShell 5.1; HA's batches 44 to 46 grew the suite from 584 checks. |
| **EXECUTED** | CI replay and CI duration | The ha-azurite job's build, run and sanitize steps, replayed from `ci.yml` on Linux. On `db195bc0`, with B03 still on H1: the build, 1352 s, with 0 warnings; the run, 575 s, every row passed: this target 89 in 322.04 s, `ha_disposable_writer_admission` 15 in 173.83 s, `cloud_backup_azurite` 1 in 63.70 s, `authority_bootstrap_azurite` 2 in 9.40 s, and the lib row 2 in 0.64 s, its fresh `ha-lib-…` container created (201) and deleted (202). After the run no `dd009` container remained. The six fixture roots under `/tmp` were not the run's: two were retained by F's mutant kills (SF03), and four by another session's run of this target, a validation of S2's unpushed membership wiring against its own Azurite (port 10021). The sanitize check passed, with its deliberate `*.key` refusal. On `faee6bd4`, with F01 and F02 on top: the build, 903 s, with 0 warnings; the run, 528 s, every row passed: this target 92 in 273.09 s, `ha_disposable_writer_admission` 15 in 175.83 s, `cloud_backup_azurite` 1 in 62.61 s, `authority_bootstrap_azurite` 2 in 9.16 s, `writer_membership_azurite`, which batch 44 added, 1 in 0.66 s, and the lib row 2 in 0.64 s, its fresh `ha-lib-…` container created (201) and deleted (202). After the run no `dd009` container remained, and the six fixture roots under `/tmp` were still only S2's. The sanitize check passed, with its deliberate `*.key` refusal. In CI, batch 46 ran this target at 84 tests in 50.59 s (run 47295418837, job 144914580591). Locally the three rows took 62.18 s with the registry. |

## S7 rows (S3)

**Status (2026-12-04): A01, A02, B04, B05, B06, B07, B08 and B09 implemented and green on Linux, A01 in its full form.** Their S6 (D6) portions are **INCOMPLETE**: B04 to B09 assert none of them (see "D6: the S6 portions"). The row split gives S3 (`c53ed173`) eight rows: A01, A02, B04, B05, B06, B07, B08 and B09. They go in a new target, `tests/ha_disposable_writer_admission.rs`, gated in-file with `#![cfg(all(unix, feature = "server", feature = "ha-fault-barriers"))]`, with no `Cargo.toml` edit. The target loads this support layer read-only with `#[path = "support/ha_disposable_writer/mod.rs"]`, declares its tests with `s7_test!`, and keeps its own sorted `EXPECTED_TESTS`, checked with `registered_tests`. Every row starts from the E=1 to E=2 bootstrap, S7a's `Fixture::bootstrap`.
- **Implemented**, on the S3 branch with S7a's requests 3 and 4 (`b2024845`), 12 and 13 (`6a5e2237`, which contains `e5ee4e93`), 9 (`ad74a135`) and 7 (`9e887ac7`) merged: `a01_admission_before_baseline` (its full form), `a02_byte_cap_is_exact`, `a02_byte_cap_is_exact_grouped`, `a02_count_cap_is_exact`, `a02_zero_caps_admit_no_write`, `b04_claim_is_not_readiness` (`@1`), `b04_post_bind_claim_is_not_readiness` (`@2`), `b05_late_first_receipt_never_opens_the_latch`, `b05_fenced_writer_refuses_its_first_receipt`, `b06_uploaded_checkpoint_is_not_a_head`, `b06_uploaded_snapshot_is_not_a_head`, `b07_new_write_admission_obeys_the_fence`, `b08_commit_check_residual_answers_outcome_unknown` and `b09_flush_residual_answers_outcome_unknown`, with `registered_tests_match_the_static_expectation`. Every B starts through S7a's `Fixture::start_successor` (request 13), on its own image root (rule 11); the row-local `successor` only names the rows' probes. B07, B08 and B09 read A's database through S7a's `Fixture::attempt_copy` (request 9), which copies it only once every child on A's image root has exited and been reaped, and opens the copy read-only with the library (rule 9). A01's step 4 probes beside its pending run (request 7). All 39 mutants are killed, A01-h now at A01's own step 4, and B07-s, the one expected survivor, survives. Linux fmt and clippy pass, and the rows pass with HA `8cf10798` (batch 39) merged into this branch. The evidence is in "Evidence ledger (S3 rows)" at the end of this section.
- **Next:** none of these rows waits on S7a.
- This section is the design the rows implement: each row's fixture, steps, exact oracles, the effects it watches and the mutants it must kill. The requests to S7a with S7a's answers, and the points that need a ruling, are at the end. The design's code facts are from the S3 branch at `5a4bf2a2`, which merges S7a `0865fd44` into S3 `78046b88`; both are on HA `700a5a96`.

**Failing first.** Everything these rows assert is already in HA, so each row passes against the real server on its first run, and a first green run proves nothing by itself. The red evidence is by mutation, as in S7b's ledger: each mutant listed below is written into a scratch copy of the tree, and its row must fail at the named step, with the real assertion output kept.

### Rules every row follows

1. **Fixture.** Each test owns its containers and its bootstrap, `Fixture::bootstrap(label, &files)`, which leaves R(2) = (2, Recovering, head null, base H1, no writer). E is 2 and E+1 is 3. A is `WriterSpec::disposable` with a control capability, `--durability full` and `--authority-recheck-ms 500`, and no `VLITE_ADMIN_DIR`. Its archive policy is S7a's `PolicyOptions` default: archiving enabled with a one-day snapshot and archive interval, `retention_enabled: false`, `drill_every` 0, and caps of 32 commits and 8 MiB, except in A02. The policy has no installation field; the installation is in the authority files. The startup installation of that policy stamps `policy_updated_unix_ms`, so no timer is due during a row.
2. **HTTP oracles are exact.** Each names the status, the body's `error.code` (the body is `{"error":{"code","message"}}`; a message is never asserted) and `x-vlite-epoch`. The response middleware sets that header on every response while the fence has an epoch, refusals and diagnostics included. `DataPort` checks `x-request-id`. A reset connection, a timeout or a closed port never stands for a refusal, and no assertion accepts one of several codes.
3. **A PUT succeeds with 204.** `PUT /v1/vectors/{id}` answers 204 No Content with an `ETag` (`put_in` in `src/server.rs`). The scenario table said "PUT 200" in A02, B02 and the successor probe; the coordinator accepted this 204 as the correction (its ruling on `b14ee0a8`, point 2), and section 2's erratum (2026-12-02) makes those cells say 204, for S7a's rows too.
4. **Events.** Server events are raw JSON lines on stderr with an `event` field (`logs::stderr`). A row waits for an event to appear. It asserts absence, and exact counts, only over A's whole stderr after A has exited and its drains have finished, never within a time window.
5. **After a fence.** A probe that expects `writer_authority_unavailable` goes out only after the `writer_fenced` event with `local_epoch` E and `observed_epoch` E+1. A row that probes A after the fence parks A's shutdown first. Once unparked, a fenced A exits with status 1. An A stopped by TERM without a fence exits 0: `WriterFence::exit_code` is 1 only once a fence has set `authority_stop`, and otherwise `vlite-server` exits 0.
6. **Bounded holds.** A barrier hold or a park ends within the server's control timeout (30 s). A park that outlasts it fails the control, which fences A (`ha_control_failed`). A row that starts B while A is parked keeps B's start inside that bound.
7. **Zero deletes.** At its checkpoints a row lists both of the fixture's containers, and every object listed persists to the end of the row. A data-container object is written only by create, so it also keeps its ETag and length. The coordination container's records (the authority record, set records and the catalog) are rewritten in place by conditional writes, so for them only presence is checked. The one conditional put on the data container (`cloud_backup/archive.rs`, the legacy archive index) is not on an HA writer's path. Decision 31(c) adds only local spool reclamations, so this Blob rule stands after it.
8. **Authority.** Every tuple is read with `authority show`, through S7a's strict `AuthorityView`, and compared whole with `assert_eq!`: epoch, phase, whether a writer is present (`show` never prints its ID), head and base, with the revision and ETag recorded. A transfer takes its expected epoch, revision and ETag from the `show` just before it, never from a constant.
9. **Witnesses.** R_A is A's claim receipt: `receipt.json` in A's attempt and `claim.json` in the coordination container. Q_A is A's `quarantine.json`. Both are read through `AttemptView`. S2 quarantines a failure inside its claim step. A start that fails after that step has returned, in the router's configuration for example, leaves the image at stage `claimed` with its receipt and no Q.
10. **Request-scoped barriers** are armed for the request ID that `DataPort::next_request_id` predicts, before the request is sent.
11. **The successor B** runs without a control, at E+1, from the base X the transfer froze. It must reach S_B(3,H_B;X): `LISTENING`, then `writer_archive_baseline_confirmed`, then `GET /ready` 200, `GET /v1/vectors/{absent}` 404 `not_found`, and a designated PUT 204 whose `GET` is 200, all with `x-vlite-epoch: 3`. R_B is present and Q_B absent. B starts through S7a's `Fixture::start_successor` (request 13), which checks all of this, on its own image root `authority-<label>/b/writer-images` (section 1): never A's, even once A has exited. Until request 13, B04 to B07 started B on A's root after A had exited. Their check that B leaves R_A as it was now reads a root that B never reaches, and `start_successor` checks R_B, the one attempt on B's root.
12. **Local frames.** `GET /metrics` is a diagnostic read, admitted in every fence state and before the baseline. Its `database_bytes` is the length of the writer's database file, which grows by exactly each frame appended (`commit_frame_with_sync` appends the metered output at `end`). A row never reads it while a parked request holds the database lock (B08, B09).
13. **A baseline from the worker** means waiting for `writer_archive_baseline_confirmed` and then `writer_archive_initial_base_published`, so the run slot is free again. `show` is then S_A(2,H_A), at the restored sequence C0.
14. **Reads.** H1 is empty: seed-publish supports only `{"mode":"empty"}`, with `SEED_DIMENSIONS` 3. A read probe is `GET /v1/vectors/{absent}`, an ID that no row writes. When refused, it answers the refusal. When admitted, it answers 404 `not_found`. A vector that a row writes is read back with 200. So these rows need no seed vectors and no seeding writer at E=2.

### A01: admission before the baseline

`a01_admission_before_baseline`, with A alone.

| Step | Action | Exact oracle |
|---|---|---|
| 1 | `go` and `wait-attempt` (E=2). Arm `after-claim-before-first-head@2` and `after-first-head-before-ready@1` on A's site, then `continue`. | Both arms are acknowledged before `continue` (decision 22(h), addendum (i)). |
| 2 | Wait for `LISTENING` and the `after-claim-before-first-head` arrival. | Both happen: the listener binds while the post-bind worker is parked before the run slot. `show` is exactly C_A(2). R_A is present and Q_A absent. |
| 3 | Probe, one request at a time. | 503 `writer_archive_not_ready` with `x-vlite-epoch: 2`: `GET /v1/vectors/{absent}`, `PUT /v1/vectors/{new}`, `POST /v1/search`, `GET /v1/database`, `GET /v1/admin/cloud-backup/sets` and `GET /ready`. A wrong method or path never gets an exemption, so these are also 503 `writer_archive_not_ready`: `PUT` and `GET /v1/admin/cloud-backup/run`, `POST /v1/admin/cloud-backup/run/`, `POST` and `PUT /v1/admin/cloud-backup`, and `GET /v1/admin/cloud-backup/`. `HEAD /v1/admin/cloud-backup` is 503 without a body. Exempt, also with epoch 2: `GET /v1/admin/cloud-backup` is 200, with `status.published` 0 and `policy.disposable_writer` equal to the caps, and `GET /health`, `GET /metrics` and `GET /v1/admin/serve-status` are 200. |
| 4 | Send `POST /v1/admin/cloud-backup/run` and leave it pending. Wait for the `after-first-head-before-ready` arrival, and pass it to `arrived_at_exclusive_site` (request 7): while the worker is parked, only the run reaches that occurrence. | While parked: `show` is exactly S_A(2,H_A), with H_A naming epoch 2 and sequence C0. Beside the pending run, `GET /v1/vectors/{absent}` and `GET /ready` are 503 `writer_archive_not_ready`, and `GET /v1/admin/cloud-backup` is 200. E=2's `first-head.json` does not exist yet. The event cursor is taken last. |
| 5 | Release `after-first-head-before-ready`, and finish the run. | The run answers 201, with its own predicted request ID and `set_id` H_A's set. After the cursor, stderr has `writer_first_head_published`, then `writer_archive_baseline_confirmed` with `archived_sequence` C0. With step 8's count, neither was kept while the run was parked, and no absence is asserted inside a window (rule 4). E=2's `first-head.json` exists in the coordination container and names H_A. |
| 6 | Release `after-claim-before-first-head`. | The worker takes its own baseline, as every disposable runtime does: `writer_archive_initial_base_published`, and `show` is S_A(2,H_A2). |
| 7 | Probe again. | `GET /ready` 200, `GET /v1/vectors/{absent}` 404 `not_found`, `PUT /v1/vectors/{new}` 204, then its `GET` 200, all with epoch 2. |
| 8 | TERM. | Exit 0. A's stderr has `writer_archive_baseline_confirmed` exactly once and no `writer_fenced`. Zero deletes. |

**The fallback is retired** (request 7, `9e887ac7`). Until then, step 1 armed only `after-claim-before-first-head@2`, and step 4 waited for the run's answer with nothing probed beside it. B05-c, the same change as A01-h, then killed A01-h through B05. A01 now kills it at its own step 4.

### A02: exact hard caps

Four tests. Each takes a baseline from the worker without a barrier (rule 13). In each, `show` changes only at a receipt, R_A is present, Q_A absent, and nothing is deleted.

**`a02_count_cap_is_exact`**, caps 3 commits and 8 MiB:
1. PUT ids 1, 2 and 3: 204 each.
2. `GET /ready`: 503 `writer_unarchived_budget_exceeded`. PUT id 4: 503 `writer_unarchived_budget_exceeded`, with `database_bytes` unchanged, and `GET` id 4 is 404 `not_found`. Reads stay open: `GET` id 1, `POST /v1/search` and `GET /v1/database` are 200.
3. Wait until the monitor has completed two park points after step 2, so that a whole recheck ran. PUT id 4 is still 503 `writer_unarchived_budget_exceeded`.
4. `show` is still S_A(2,H_A).
5. A snapshot receipt: `POST /v1/admin/cloud-backup/run` is 201, because decision 12a admits it at an exhausted cap. `show` is S_A(2,H_A2) at C0+3, and `writer_archive_baseline_confirmed` has still appeared once. `GET /ready` is 200 and PUT id 4 is 204.
6. A checkpoint receipt: PUT ids 5 and 6 are 204, and PUT id 7 is 503 `writer_unarchived_budget_exceeded`. `archive-trigger` answers `OK` and the journal shows `archive_trigger_consumed`. A bounded poll of the archive status view (`GET /v1/admin/cloud-backup`, admitted by decision 12c) then sees its archive `last_checkpoint_sequence` reach C0+6, with `baseline_set` H_A2's set. `show`'s head is that checkpoint: epoch 2, H_A2's set, sequence C0+6. PUT id 7 is 204. (`cloud_backup_archived` is written only to the admin audit log, never to stderr, so no stderr oracle can name it; S7a, 2026-12-03.)

**`a02_byte_cap_is_exact`:**
1. Calibrate. A legacy writer (request 12) serves a copy of `seed.database()`, H1's database file, through the same `put_in` path. It receives the PUTs that A will append, with the same IDs: ids 1 and 2 with 8-byte payloads (`payload_base64`), then id 3 with a 7-byte payload. Read `database_bytes` and `database_valid_bytes` around each PUT. Both 8-byte PUTs must grow each of them by the same f, and the 7-byte PUT by g = f - 1. Then the row stops that server. On this build f is 72 bytes; the calibration prints it, which a failing run's log shows.
   - The encoding makes this exact. Every frame is fixed-width little-endian (`format::wrap`): a 36-byte prefix, the body and a 16-byte footer, with the payload's length in a fixed `u32`. A timestamped file adds the same 60-byte time anchor before every frame (`format::time_anchor_frame`, from `commit_frame_with_sync`). So a PUT grows the file by a constant plus its payload's length, whatever its sequence.
   - `checkpoint_after_commit` writes only to a directory database, never to this single file.
2. Start A with caps 64 commits and 3f - 1 bytes. The caps need f, and f needs H1's file, so the row rewrites the policy file in place after the bootstrap and before A starts. A reads its policy only at its start, and H1's set keeps the capture of the policy it was published under. After A's baseline from the worker (rule 13), PUT ids 1 and 2, with 8 bytes each: 204, and each grows both fields by exactly f. A mismatch fails the row; the calibration is never adjusted to fit.
3. PUT id 3 with 8 bytes: 503 `writer_unarchived_budget_exceeded`. Request admission saw a backlog of 2f, below 3f - 1. The frame's reservation projected 3f, above it. `database_bytes` is unchanged, `GET` id 3 is 404, and `GET /ready` is 200.
4. PUT id 3 with 7 bytes: 204, and `database_bytes` grows by f - 1. The backlog now equals the cap, and equality is admitted.
5. `GET /ready`: 503 `writer_unarchived_budget_exceeded`. PUT id 4 with a 1-byte payload: 503 `writer_unarchived_budget_exceeded`, refused at request admission, with `database_bytes` unchanged, and `GET` id 4 is 404. `show` is still S_A(2,H_A).
6. `POST /v1/admin/cloud-backup/run`: 201, with `set_id` H_A2's set, and `show` is S_A(2,H_A2) at C0+3. `GET /ready` is 200 and PUT id 4 is 204. On TERM, A exits 0, with `writer_archive_baseline_confirmed` once and no `writer_fenced`.

**`a02_byte_cap_is_exact_grouped`:** the same calibration and steps 2 to 6, on an A started with `--group-commit --group-commit-requests 8 --group-commit-delay-ms 0`. The calibration needs no group commit: a group runs each request's own mutation inside `durable_group`, so each PUT still appends its own frame, and only the sync is shared. With a delay of 0 and one PUT at a time, each PUT is its own group, so step 3's refusal and step 4's equality are decided by the frame's reservation inside a group, under the database lock. A process row cannot prove that several frames shared one group: the group statistics are readable only through `/metrics`, which waits for the database lock that a held group keeps. Several queued frames in one group therefore stay covered in-process, by `server::writer_fence::meter_tests::disposable_group_and_queued_writes_cannot_oversubscribe`.

**`a02_zero_caps_admit_no_write`**, caps 0 and 0: the baseline confirms. `GET /v1/vectors/{absent}` is 404 `not_found` and `POST /v1/search` is 200. Every PUT, and `GET /ready`, is 503 `writer_unarchived_budget_exceeded`. `POST /v1/admin/cloud-backup/run` is 201, and a PUT after it is still 503. `database_bytes` never changes.

### B04: a claim is not readiness

Two tests, one for each placement of `after-claim-before-first-head` (decision 22(h)). Each arms it before `continue`, waits for the arrival, and checks that `show` is exactly C_A(2), R_A present and Q_A absent. Each then transfers from A's control host: the control answers `OK`, and `show` is exactly T(H1) = (3, Recovering, head null, base H1, writer null). After A, B starts from H1 and reaches S_B(3,H_B;H1). R_A is still present, the image is at stage `claimed`, and Q_A is absent (rule 9). Nothing is deleted, and `show` is exactly T(H1) until B claims.

**`b04_claim_is_not_readiness`**, at `@1`, the pre-bind occurrence:
1. At the arrival there is no `LISTENING`; stdout holds only `CONTROL_READY`.
2. After the transfer, release. A refuses its start and never binds. Its decision-22(c) refusal line names `writer_authority_unavailable` and 503 (`Kind::Refused`), and A exits 1. Before that line, stderr shows `writer_fenced` (local 2, observed 3). A disposable start installs its archive policy, with an ownership check, inside `configure_then_bind`, before the listener binds. After a transfer that check refuses, so no post-bind worker starts (see "Points for a ruling").
3. A's stderr has no `writer_archive_initial_base_failed`, `writer_first_head_published`, `cloud_backup_failed` or `writer_archive_baseline_confirmed`. (`cloud_backup_published` is audit-only, so it is not a stderr oracle.)

**`b04_post_bind_claim_is_not_readiness`**, at `@2`, the post-bind worker:
1. At the arrival, `LISTENING` has happened. Park the monitor and shutdown. `GET /v1/vectors/{absent}` and `GET /ready` are 503 `writer_archive_not_ready`.
2. After the transfer, the same two probes are still 503 `writer_archive_not_ready`: with the monitor parked, A still serves ownership, and its latch is closed.
3. Release. stderr shows `writer_fenced` (local 2, observed 3), then `writer_archive_initial_base_failed` with `code` `writer_authority_unavailable`: the first archive's own ownership check fenced A.
4. Probe, with epoch 2: `GET /v1/vectors/{absent}`, `PUT /v1/vectors/{new}`, `GET /ready`, `POST /v1/admin/cloud-backup/run` and `GET /v1/admin/cloud-backup` are each 503 `writer_authority_unavailable`.
5. Unpark both; A exits 1. A's stderr has no `writer_first_head_published` or `writer_archive_baseline_confirmed`, and `show` is still T(H1) until B claims.

### B05: a late first receipt

Two tests. Each arms `after-first-head-before-ready@1` before `continue`, then waits for `LISTENING` and the arrival: the worker's first head is at the authority. `show` is exactly S_A(2,H_A), and `GET /v1/vectors/{absent}` and `GET /ready` are 503 `writer_archive_not_ready`. After A, B starts from H_A and reaches S_B(3,H_B;H_A). R_A and R_B are present, and there is no Q.

**`b05_late_first_receipt_never_opens_the_latch`**, where the confirmation's own check refuses:
1. Park the monitor and shutdown. Transfer: `show` is T(H_A).
2. Release. stderr shows `writer_first_head_published`, then `writer_fenced` (local 2, observed 3), then `writer_archive_initial_base_failed` with `code` `writer_authority_unavailable`. The create-only receipt comes before the ownership revalidation, and the head it records is one that E did publish. E=2's `first-head.json` exists and names H_A.
3. Probes, with epoch 2, are 503 `writer_authority_unavailable`. Unpark; A exits 1, and A's stderr has no `writer_archive_baseline_confirmed`.

**`b05_fenced_writer_refuses_its_first_receipt`**, where the fence comes first:
1. Park shutdown only. Transfer: `show` is T(H_A). Wait for the monitor's `writer_fenced`.
2. Release. stderr shows `writer_archive_initial_base_failed` with `code` `writer_authority_unavailable`. There is no `writer_first_head_published`, and no `first-head.json` for E=2.
3. As step 3 above.

### B06: uploaded bytes are not a head

Two tests, each after a baseline H_A from the worker. In both, A's stderr has no `writer_archive_position_unknown`: a definite refusal before the head CAS keeps the archived position (S3 (e)). After A, B starts from H_A and reaches S_B(3,H_B;H_A).

**`b06_uploaded_checkpoint_is_not_a_head`:**
1. PUT id 1: 204, which gives the archive a frame. Arm `after-upload-before-response@1` on A's site and park the monitor and shutdown. `archive-trigger` answers `OK`, and the journal shows `archive_trigger_consumed`. Wait for the arrival.
2. List both containers. Transfer: `show` is T(H_A).
3. Release. stderr shows `writer_fenced` (local 2, observed 3), then `cloud_backup_archive_failed` with `code` `writer_authority_unavailable`.
4. `show` is still T(H_A). Every object listed at step 2 persists, the uploaded checkpoint objects among them.
5. Probes are 503 `writer_authority_unavailable`. Unpark; A exits 1. B's `GET` of id 1 is 404 `not_found`: the unarchived frame is the accepted tail loss.

**`b06_uploaded_snapshot_is_not_a_head`:**
1. List both containers. Arm `after-upload-before-response@1` and park the monitor and shutdown. Send `POST /v1/admin/cloud-backup/run`, leave it pending, and wait for the arrival.
2. List again: there is exactly one new set record, in `Staging`. Transfer: `show` is T(H_A).
3. Release. The run answers 503 `writer_authority_unavailable` with epoch 2, never 201. stderr shows `writer_fenced`, then `cloud_backup_failed` with that code.
4. The new set's record is unchanged, still `Staging`, and it has no manifest object. `show` is T(H_A). Zero deletes.
5. Probes are 503 `writer_authority_unavailable`. Unpark; A exits 1.

### B07: new request admission

`b07_new_write_admission_obeys_the_fence`:
1. After a baseline H_A from the worker, read `database_bytes`. Park the monitor and shutdown.
2. Arm `before-new-write-admission@1` for the next request. Send PUT id 1, leave it pending, and wait for the arrival.
3. Transfer: `show` is T(H_A). Unpark the monitor and wait for `writer_fenced` (local 2, observed 3).
4. Release. The PUT answers 503 `writer_authority_unavailable` with epoch 2.
5. `database_bytes` is unchanged, and `GET` id 1 is 503 `writer_authority_unavailable`.
6. Unpark shutdown; A exits 1. A's scratch copy (request 9) lacks id 1, with no record and no revision; its sequence is C0, and its log after C0 ends at C0. B starts from H_A and reaches S_B(3,H_B;H_A), and B's `GET` of id 1 is 404 `not_found`. R_A is unchanged and there is no new claim.

### B08: the commit-check residual

`b08_commit_check_residual_answers_outcome_unknown`, without group commit, so the direct leg runs:
1. After a baseline H_A from the worker, read A's `database_bytes` (rule 12: before the request holds the lock), then park the monitor and shutdown. Arm `after-commit-check-before-local-mutation@1` for the next request. Send PUT id 1, leave it pending, and wait for the arrival.
2. Transfer: `show` is T(H_A). Start B from H_A on its own image root, never A's while A runs: it reaches S_B(3,H_B;H_A), and B's `GET` of id 1 is 404. Record B's `database_bytes`. The monitor stays parked until step 3's fence, so B's start fits rule 6's bound.
3. Release A. The PUT answers 502 `write_outcome_unknown` with epoch 2, and stderr shows `writer_fenced` from the acknowledgement check.
4. A's `database_bytes` grew: A committed into its own file. B's `database_bytes` and B's 404 for id 1 are unchanged.
5. A's probes are 503 `writer_authority_unavailable`. Unpark; A exits 1. Only then, A's scratch copy (request 9) holds id 1 at revision C0+1, its only commit after C0 (its log after C0 is exactly (C0, C0+1)), and `show` is still S_B(3,H_B;H_A).

### B09: the flush residual

`b09_flush_residual_answers_outcome_unknown`, with A started with `--durability full`. It runs as B08, with `before-local-flush@1` on the PUT's request instead. `Meter::admit` reaches that barrier after the frame's reservation and before its append and sync. The oracle is the same: 502 `write_outcome_unknown`, A's file grows, A's copy after its exit holds id 1 as its only frame after C0, B is unchanged, and A exits 1.

### D6: the S6 portions

Section 4 lists D6, S6's production wiring, among the needs of B04 to B09; A01 and A02 need none of it. Section 4's closing rule applies here as it does to S7a's R01 and R03 ("D6 (ruling (a))"): without D6, a row records isolated roots and zero observed deletions, asserts the S2 witnesses that have landed, and labels its S6 portion incomplete rather than manufacturing it. In place of that portion, every B row asserts:
- **Isolated roots.** B starts on its own image root through `start_successor` (rule 11), which checks R_B with no Q_B.
- **A's witnesses.** `the_claimed_attempt` finds R_A at stage `claimed` with no Q_A, unchanged once A has exited.
- **Zero observed deletions.** `nothing_deleted` checks both containers, from the row's listing to its end (rule 7).

None of this is S6 evidence. No row reads a classification, a cleanup-debt or no-resume record, or a capacity charge, and S7a's support layer has no reader for any of them. Every transfer in these rows is the control's `prepare-transfer`: one authority CAS and its readback (`prepare_transfer_once`, in fault-barrier builds only). S5's suffix, the path that classifies through S6's production adapter (`image_quarantine::production`, used by `failover_suffix/production.rs`), never runs. So each row's S6 portion, from section 2's last column, is **INCOMPLETE**:

| Row | S6 portion (section 2) | What the row asserts instead |
|---|---|---|
| B04 | A's claimed attempt is retained | R_A at stage `claimed` with no Q_A; zero deletes |
| B05 | None named; section 4 lists D6 | As B04 |
| B06 | Unreferenced upload IDs and bytes stay charged and protected (cleanup debt, quarantine-only) | Every object listed persists: the uploaded checkpoint objects, or the snapshot's set record, still `Staging` with no manifest. No charge is asserted (point 3 of "Points for a ruling") |
| B07 | None named; section 4 lists D6 | As B04 |
| B08 | An old owner that is still open gives no permission to reclaim | A's file grew and B's did not; B still answers 404 for the write; zero deletes |
| B09 | Handle retention | As B08 |

Part of D6 has landed at HA `db195bc0` (batch 43): slice C's capacity ledger (C1) with S2's C2d parts 1 and 2, whose port charges every spool to it; slice B's collection guards (B1); and S3's B2 wiring with the flip (batch 36). Which of these portions a row could assert on that base, and through what reader, is open; none can be asserted through the current support layer.

### Mutants

Each mutant is applied to a scratch copy only, and its row must fail at the named step.

| Mutant | Change | Fails at |
|---|---|---|
| A01-a | `Admission::new` starts with the baseline confirmed | A01 step 2: the worker never reaches `after-claim-before-first-head` (`ha_fault_barrier_not_arrived`), because a confirmed baseline has no first-head site (`first_head_site`). A01-m and A01-n kill step 3's oracles on their own |
| A01-b | `ready` skips `admit_mutation` | A01 step 3: `GET /ready` answers 200 |
| A01-c | The status exemption matches the route by prefix | A01 step 3: `GET .../sets` is admitted |
| A01-d | The trigger exemption drops its POST check | A01 step 3: `PUT .../run` answers 405 |
| A01-e | The status exemption drops its GET check | A01 step 3: `HEAD /v1/admin/cloud-backup` answers 200 |
| A01-f | Decision 12a removed | A01 step 4: the run is refused at admission and never reaches its barrier, so `wait-arrival` is refused `ha_fault_barrier_not_arrived` (under the fallback, the run answered 503 `writer_archive_not_ready`) |
| A01-g | Decision 12c removed | A01 step 3: the status view answers 503 |
| A01-h | `after-first-head-before-ready` reached after `confirm_snapshot` | A01 step 4: beside the parked run, the absent `GET` answers 404 `not_found`, because the latch is already open. Under the fallback it ran as B05-c, the same change, which kills both B05 tests |
| A01-i | `x-vlite-epoch` set on successes only | A01 step 3 |
| A01-j | The worker's barrier moved after `try_busy` | A01 step 4: the busy run never reaches its barrier, so `wait-arrival` is refused `ha_fault_barrier_not_arrived` (under the fallback, the run answered 409 `cloud_backup_busy`) |
| A01-k | S2d's E2: the binary awaits the first baseline before it binds | A01 step 2: no `LISTENING` |
| A01-l | `confirm_snapshot` skips the first-head receipt | A01 step 5: the run answers 503 `writer_archive_position_unknown` |
| A01-m | `admit_reads` admits before the baseline | A01 step 3: the absent `GET` answers 404 `not_found` |
| A01-n | `unarchived` drops its baseline check | A01 step 3: `PUT /v1/vectors/{new}` answers 503 `writer_archive_position_unknown` |
| A02-a | `reserve` refuses equality | both byte-cap tests, step 4: the 7-byte PUT answers 503 `writer_unarchived_budget_exceeded` |
| A02-b | `admit_data` and `reserve` both admit one commit over the cap (`>` for `>=`). A change to `reserve` alone cannot fail a sequential row, because request admission refuses first; `server::writer_fence::meter_tests::disposable_group_and_queued_writes_cannot_oversubscribe` covers it in-process | count cap, step 2: `GET /ready` answers 200 |
| A02-c | `admit_data` ignores bytes | both byte-cap tests, step 5: `GET /ready` answers 200 |
| A02-d | `commit_frame_with_sync` skips the meter | count cap, step 2: `GET /ready` answers 200 |
| A02-e | `reserve` compares the backlog without this frame | both byte-cap tests, step 3: the 8-byte PUT answers 204 |
| A02-f | The meter is consulted after the append | both byte-cap tests, step 3: the PUT answers 503, but `database_bytes` grows by f |
| A02-g | Group frames reserved only after their group | the grouped test, step 3: the PUT answers 503, but its frame is appended and counted valid |
| A02-h | A later snapshot confirmation leaves the position | count cap, step 5: `GET /ready` answers 503 `writer_unarchived_budget_exceeded` |
| A02-i | `confirm_checkpoint` leaves the position | count cap, step 6: PUT id 7 answers 503 after the checkpoint |
| A02-j | A successful recheck resets the backlog: a test-only hook, called after each successful check in the monitor's `recheck_parked`, sets the archived position to the ledger | count cap, step 3: PUT id 4 answers 204 |
| A02-k | `bind` reads a zero cap as unlimited | zero caps: the first PUT answers 204 |
| A02-l | Once the baseline is confirmed, the trigger route takes `admit_mutation` | count cap, step 5: the run answers 503 `writer_unarchived_budget_exceeded` |
| B04-a | `archive_authorized` returns `Ok` without a check | pre-bind step 2: the refusal line names `writer_fenced` (409); post-bind step 3: `writer_fenced` names no observed epoch (`reason` `authority_lost`). The mutant also disables `ha_error`'s latch, which maps a failed protocol step through `archive_authorized`. So the worker's first archive failed 409 `writer_fenced` (its head CAS lost) without fencing A, and A was fenced only when the parked monitor's control deadline expired (`ha_control_failed`) |
| B05-a | `confirm_snapshot` opens without revalidating ownership | `b05_late_first_receipt_never_opens_the_latch` step 2: no `writer_fenced` before the deadline, because the receipt opened the latch |
| B05-b | `confirm_snapshot`'s first check accepts a fenced gate | `b05_fenced_writer_refuses_its_first_receipt` step 2: E=2's first-head receipt exists |
| B05-c | `after-first-head-before-ready` reached after the confirmation | both B05 tests, at the arrival before the transfer: the absent `GET` answers 404 `not_found` |
| B05-d | The confirmation's ownership failure reported as an unknown position | `b05_late_first_receipt_never_opens_the_latch` step 2: `writer_archive_initial_base_failed` names `writer_archive_position_unknown` |
| B06-a | The snapshot's `authorize` after the upload barrier removed | snapshot, step 4: the manifest exists |
| B06-b | A failed publication deletes its uploads (both paths) | both B06 tests, step 4: an uploaded object is deleted |
| B06-c | `run` answers 201 when the cycle fails | snapshot, step 3: the run answers 502 `write_outcome_unknown`. The response middleware's acknowledgement check (`server.rs`) turns a mutation's 2xx on a writer that is not ready into an unknown outcome, so even this mutant never answers 201 |
| B07-a | Admission, the commit check and the meter all skip the fence | B07 step 4: 502 `write_outcome_unknown`. The frame is appended, but the acknowledgement check still sees the fence, so even this mutant never answers 204 |
| B07-b | A fenced admission answers 409 `writer_fenced` | B07 step 4 |
| B08-a | The direct path skips `verify_before_ack` | B08 step 3: 204 |
| B08-b | The acknowledgement check's loss answers 503 `writer_authority_unavailable` | B08 step 3 |
| B09-a | B08-a, under `--durability full` | B09 step 3: 204 |

Two placements cannot be killed by a process row, because nothing at the HTTP, Blob or authority surface tells them apart:
- The checkpoint's `authorize` after the upload barrier. Without it, the head CAS still loses on its If-Match, `check_writer` reports the fence, and no other write happens between the barrier and the CAS. `server::backup_policy::s3_tests::disposable_set_protocol_barriers_pause_before_the_head_moves` counts that check in-process.
- Admission's fence check in B07, alone or together with the commit check. Without it, the commit check refuses with the same 503 and appends nothing. Without both, the meter's own state check refuses the frame with `CommitRefusal::WriterClosed`, which `archive_admission.rs` maps to that same 503 `writer_authority_unavailable` ("the same answer as a write refused before it reached the engine"), and appends nothing. B07-s, the earlier B07-a that removed only those two, runs as the expected survivor; B07-a removes all three.

### Requests to S7a

S7a answered all 14 on 2026-12-02, in the last column. "Next push" and "the push after" are S7a's next two pushes; R02 itself waits on S2's `prepare-transfer` and on the ETag in `show`. All 14 are now delivered and adopted: 1, 2, 5, 8, 11 and 14 with R02; 3 and 4 at `b2024845`; 6 and 10 at `4089d3f5`; 12 and 13 at `6a5e2237` and `e5ee4e93`; 9 at `ad74a135`; and 7, the last, at `9e887ac7`.

| # | Request | Rows | S7a's answer |
|---|---|---|---|
| 1 | `Fixture::bootstrap(label, &files) -> Bootstrap` (first asked as `bootstrap_epoch_two`): R(2) as an `AuthorityView` in `recovering`, `lineage()`, `base()` (H1: epoch, set, manifest, index and chain digests, sequence), `SEED_DIMENSIONS` and `seed.database()`, the staged `.vlite` H1 published, with exact bytes, copied before use. The identity is in `files` | all | Done, unpushed; `seed.database()` to come. H1 has no vectors (rule 14) |
| 2 | `Control::prepare_transfer(&AuthorityView, deadline) -> Transfer`, with its expectations from that `show`: one shot, its reply through the same strict parser, and `transfer_unresolved` returned as `Kind::Control` with that code, never retried | B04-B09 | Accepted, next push |
| 3 | `park` and `unpark` for the monitor and for shutdown. `park` of the monitor returns once a monitor `park_point_entered` is journaled after its reply. Shutdown reaches its park point only after a fence, so it needs its own `wait_parked`. Also `monitor_rechecked(cursor)`: two monitor `park_point_completed` events after a journal cursor | A02, B04-B09 | Accepted, the push after. Journal cursors are absolute event counts |
| 4 | `archive_trigger`, with a wait for `archive_trigger_consumed` | A02, B06 | Accepted, the push after |
| 5 | stderr events: every stderr line that is a JSON object with a string `event`, kept in order and bounded, where an overflow fails any absence or count assertion; `wait_event(name, predicate, deadline)`; and the complete list once the child has exited and its drains have finished | all | Accepted, next push: journal frames are excluded, and `events_after_exit()` fails on overflow. It replaces `wait_log_event` |
| 6 | `RequestSpec` for POST (with a JSON body or none), DELETE and HEAD, and for any method in GET, HEAD, POST, PUT, DELETE and PATCH, for the wrong-method probes | A01, A02, B06 | Accepted, the push after. HEAD reads no body |
| 7 | Calls while a request is pending. A call may be sent while another is pending once the row passes an acknowledged arrival proving that request reached the server: a request-scoped barrier on its ID, or a site that no other request can reach. The pending response must still carry its predicted ID | A01 step 4 | Accepted in principle, last: the proof is `wait_arrival`'s arrival, with per-call expected IDs. Delivered at `9e887ac7`: A01's step 4 probes beside its pending run, with `arrived_at_exclusive_site` |
| 8 | `AuthorityView`: `show` parsed into epoch, phase, revision, ETag, writer, head and base, with an exact tuple assertion | all | Done: `bootstrap::AuthorityView` parses `show` strictly (an unknown field is refused). It has `writer_present`, because `show` never prints the writer ID. Rows compare whole values with `assert_eq!` |
| 9 | `AttemptView`: an attempt's intent, receipt, quarantine and image stage, and a scratch copy of its database (never the original) opened with the library, giving records by ID and the sequence | all | Amended: `image_root::attempts` (the server's own `AttemptView`) and `image_root::tree` (names and exact witness bytes) exist. The scratch copy came last, at `ad74a135` (`Fixture::attempt_copy`), only after every writer on the attempt's root has exited, so B07, B08 and B09 read A's copy after A exits. An image stage is added only if the reader cannot express a row's need |
| 10 | Blob: a read-only `list` of either of the fixture's two containers under a prefix (name, ETag and length, paged), and an exact `get`. Both refuse any other container | all | Accepted, the push after |
| 11 | A policy-file helper: `enabled`, `drill_every` 0, retention off, the intervals, archiving enabled, and the `disposable_writer` caps | all | Amended, next push: `PolicyOptions` through `authority_files_with`, defaulting to a one-day interval for both, caps of 32 and 8 MiB, `retention_enabled: false` and `drill_every: 0`. The policy has no installation field (`deny_unknown_fields`) |
| 12 | `WriterSpec` options: `--group-commit` followed by its request count and delay; and a legacy writer on an existing database, without `--create-if-missing`, for A02's calibration on a copy of H1's file | A02 | Accepted, the push after |
| 13 | A helper that starts B per rule 11, shared with S7a's B01-B03 and B10 | B04-B09 | Accepted, the push after. These rows read the absent ID (rule 14), so their successor needs no seed vector |
| 14 | `WRITER_AUTHORITY_UNAVAILABLE` (503) in `ROW_REFUSALS`, checked against the server like the others | B04 | Accepted, next push |

S7a also confirms rule 3: a PUT answers 204, and section 2's "PUT 200" is an erratum.

### Points for a ruling

1. **B04's oracle (re-frozen).** The scenario table expected B04's A to bind after the transfer, and its first archive to refuse with 503 `writer_authority_unavailable`. At `5a4bf2a2`, `configure_then_bind` installs the archive policy, whose `check_authority` verifies ownership, before the listener binds. So a transfer during the pre-bind park refuses A's start: a refusal line with 503 `writer_authority_unavailable`, no listener, exit 1. The invariant holds either way: no HTTP, no head, R_A retained. This design pins the code's behaviour in `b04_claim_is_not_readiness` and adds `b04_post_bind_claim_is_not_readiness` at `@2`, where the table's outcome does occur. **Ruled:** the coordinator re-froze B04 to these two oracles (its ruling on `b14ee0a8`, point 1: decision 22(e)'s pre-bind ordering test applied to batch 25's configure-then-bind), and section 2's B04 cell now states them.
2. **Request 7 (settled by S7a; no ruling needed).** S7a added it last, at `9e887ac7`, and A01 runs its full form.
3. **Charges.** The rows assert no charge. Until the flip (`mahpate-ha-s3-flip`, `dc0b9a5e`), the runtime had no port and charged nothing (ruling (a)'s interim). The flip ends that interim, and it landed only with S2's C2d part 2, whose port charges every spool to C2's ledger, in batch 36 (HA `82bc8c28`). The rows' oracles did not change, and they were re-run on that batch: on the flip alone, a disposable writer never opens its latch. The re-runs are CI run 47226841851 and runs 8 and 9 in the ledger below.

### Evidence ledger (S3 rows)

The tree is the S3 branch at `bd81ebe5` (S3 `e2ccfce8`, which contains HA `ee1d9ac7`, merged with S7a `b2024845`) plus this target and this section. Everything ran in WSL Ubuntu 24.04 against Azurite 3.38.0 (container `s3-azurite` on 127.0.0.1:10031). The tests ran on WSL's stable rustc 1.99.1 and the lint on 1.100.0, CI's lint toolchain. Times are UTC on 2026-12-03.

- **EXECUTED, green (run 4).** `cargo test --locked --features server,ha-fault-barriers --test ha_disposable_writer_admission -- --ignored --test-threads=1` printed `test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 22.05s`, after a fresh `Compiling vlite v0.7.12`.
- **EXECUTED, green (run 5, with B05 and B06).** The same command printed `test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 31.08s`, after a fresh `Compiling vlite v0.7.12`.
- **EXECUTED, green (run 6, with B07 to B09).** On S3 `72a4b6f6` (the tree above, whose `src/` is unchanged) plus B07 to B09: the filter `b07_ b08_ b09_ registered_tests` printed `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 42.49s`, and then the whole target `test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 57.69s`, each after a fresh `Compiling vlite v0.7.12`.
- **EXECUTED, green on the batch-35 combination.** In a scratch worktree (never pushed), S7a's `0475d889` (S2's C2d part 1, which makes the capacity file mandatory, the park client's deflake and this target's CI lane) merged with S3 `18ef86c3`, plus B05 and B06: `test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 176.51s`, from a fresh build in its own target dir. Run alone there, each test takes 11 to 18 s, against about 3 s on the S3 branch. The difference is the capacity setup that C2d part 1 adds to every writer start (more where B starts too), not a row waiting on a deadline.
- **EXECUTED, green with HA `8c422bb1` merged (run 7).** HA `8c422bb1` (batch 35, which carries S3 `18ef86c3` and S7a `0475d889`) merged cleanly into this branch as `64310be2`, with B07 to B09: `test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 112.60s`, after a fresh `Compiling vlite v0.7.12`. CI's `ha-azurite` job ran the target on HA `8c422bb1` itself (run 47214926673, success), with the six tests of `18ef86c3`: `| ha_disposable_writer_admission | pass | 6 | 0 | 6 |`.
- **EXECUTED, green (run 8, with A02's byte caps; 2026-12-04 UTC).** S7a's `6a5e2237` (requests 12 and 13) merged cleanly into this branch as `ba187f15`, and `1fae559f` adds the byte caps. The two byte-cap tests with the registration check printed `test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out; finished in 23.15s`. HA `82bc8c28` then merged cleanly as `83eeeb9d`. That is batch 36: S2's `1a0bf9ca` (S3's flip `dc0b9a5e` with C2d part 2), S3's `72a4b6f6` and S7a's `e5ee4e93`. The whole target printed `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 121.92s`. Each run follows a fresh `Compiling vlite v0.7.12`.
- **EXECUTED, green (run 9, request 13 adopted).** On `83eeeb9d`, the row-local `successor` became a wrapper over S7a's `start_successor` and `own_root` was removed, with no other change: `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 95.57s`, after a fresh `Compiling vlite v0.7.12` and with no warning.
- **EXECUTED in CI, the flip with C2d part 2.** CI run 47226841851, on HA `82bc8c28` itself, concluded success. Its `ha-azurite` job ran this target as of `72a4b6f6`: `test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.84s`, and the job's summary row reads `| ha_disposable_writer_admission | pass | 10 | 0 | 11 |`.
- **EXECUTED, the whole tree of run 9.** On Windows, `cargo test --locked --features server --lib --no-fail-fast` printed `test result: ok. 3656 passed; 0 failed; 10 ignored`, the same count as on `64310be2`. The five tests that batch 36 adds sit in `mod flow` of `writer_authority/disposable/tests.rs`, which compiles only on Linux or with `ha-fault-barriers`. With `--features "server ha-fault-barriers"` it printed `test result: ok. 3709 passed; 0 failed; 10 ignored`: 3704 plus those five. `python tests/api_reference.py`: OK, 952 items.
- **EXECUTED, mutants (21:00 to 22:09; B07-a to B09-a 22:45 to 22:56).** 33 mutants. Each was applied to its own mirror of the tree (`mutree`) with its own target dir, so no mutant's binary is ever left where the rows build. Each log shows `Compiling vlite`, and each mutant's files were restored and their SHA-256 re-checked after its run. All 33 are killed. The table quotes the decisive fields of each failing assertion; the full output is kept in the S3 session's evidence. Every observation carries `x-vlite-epoch: 2` except A01-i's. B07-s, the expected survivor (admission and the commit check skip the fence, the meter does not), ran with them and passes B07: `test result: ok. 1 passed; 0 failed`. The meter refuses the frame with the same 503 and appends nothing, as "Mutants" states.

| Mutant | Test | Step and request | Observed | Expected |
|---|---|---|---|---|
| A01-a | A01 | step 2, `wait-arrival` for `after-claim-before-first-head@2` | refused, `ha_fault_barrier_not_arrived` | the arrival |
| A01-b | A01 | step 3, `GET /ready` | 200 | 503 `writer_archive_not_ready` |
| A01-c | A01 | step 3, `GET /v1/admin/cloud-backup/sets` | 200 | 503 `writer_archive_not_ready` |
| A01-d | A01 | step 3, `PUT /v1/admin/cloud-backup/run` | 405 | 503 `writer_archive_not_ready` |
| A01-e | A01 | step 3, `HEAD /v1/admin/cloud-backup` | 200 | 503 |
| A01-f | A01 | step 4, `POST /v1/admin/cloud-backup/run` | 503 `writer_archive_not_ready` | 201 |
| A01-g | A01 | step 3, `GET /v1/admin/cloud-backup` | 503 `writer_archive_not_ready` | 200 |
| A01-i | A01 | step 3, `GET /v1/vectors/{absent}` | 503 `writer_archive_not_ready` without `x-vlite-epoch` | the same with `x-vlite-epoch: 2` |
| A01-j | A01 | step 4, `POST /v1/admin/cloud-backup/run` | 409 `cloud_backup_busy` | 201 |
| A01-k | A01 | step 2 | no `LISTENING` frame before the deadline | `LISTENING` |
| A01-l | A01 | step 5, the run's answer | 503 `writer_archive_position_unknown` | 201 |
| A01-m | A01 | step 3, `GET /v1/vectors/{absent}` | 404 `not_found` | 503 `writer_archive_not_ready` |
| A01-n | A01 | step 3, `PUT /v1/vectors/{new}` | 503 `writer_archive_position_unknown` | 503 `writer_archive_not_ready` |
| A02-b | count cap | step 2, `GET /ready` | 200 | 503 `writer_unarchived_budget_exceeded` |
| A02-d | count cap | step 2, `GET /ready` | 200 | 503 `writer_unarchived_budget_exceeded` |
| A02-h | count cap | step 5, `GET /ready` | 503 `writer_unarchived_budget_exceeded` | 200 |
| A02-i | count cap | step 6, PUT id 7 | 503 `writer_unarchived_budget_exceeded` | 204 |
| A02-j | count cap | step 3, PUT id 4 | 204 | 503 `writer_unarchived_budget_exceeded` |
| A02-k | zero caps | PUT id 1 | 204 | 503 `writer_unarchived_budget_exceeded` |
| A02-l | count cap | step 5, `POST /v1/admin/cloud-backup/run` | 503 `writer_unarchived_budget_exceeded` | 201 |
| B04-a | both B04 tests | pre-bind step 2, the refusal line; post-bind step 3, `writer_fenced` | `writer_fenced` (409); no observed epoch, `reason` `authority_lost` | `writer_authority_unavailable` (503); observed epoch 3 |
| B05-a | B05 late | step 2, waiting for `writer_fenced` | none before the deadline (13 events kept, 0 missed) | `writer_fenced` (2, 3) |
| B05-b | B05 fenced | step 2, listing E=2's `first-head.json` | the receipt, 617 bytes | no receipt |
| B05-c | both B05 tests | the shared start, `GET /v1/vectors/{absent}` at the arrival | 404 `not_found` | 503 `writer_archive_not_ready` |
| B05-d | B05 late | step 2, `writer_archive_initial_base_failed` | `code` `writer_archive_position_unknown` | `code` `writer_authority_unavailable` |
| B06-a | B06 snapshot | step 4, listing the set's `manifest.json` | the manifest | no manifest |
| B06-b | both B06 tests | step 4, rule 7 | an uploaded `objects/<sha256>` deleted | every object listed at step 2 |
| B06-c | B06 snapshot | step 3, the pending run's answer | 502 `write_outcome_unknown` | 503 `writer_authority_unavailable` |
| B07-a | B07 | step 4, the released PUT | 502 `write_outcome_unknown` | 503 `writer_authority_unavailable` |
| B07-b | B07 | step 4, the released PUT | 409 `writer_fenced` | 503 `writer_authority_unavailable` |
| B08-a | B08 | step 3, the released PUT | 204 with an `ETag`, while B serves epoch 3 | 502 `write_outcome_unknown` |
| B08-b | B08 | step 3, the released PUT | 503 `writer_authority_unavailable` | 502 `write_outcome_unknown` |
| B09-a | B09 | step 3, the released PUT | 204 with an `ETag`, while B serves epoch 3 | 502 `write_outcome_unknown` |

- **EXECUTED, A02's byte-cap mutants and three re-runs (2026-12-04 UTC).** A02-a, A02-c and A02-e to A02-g ran on run 8's tree (`83eeeb9d`). B08-a, B08-b and B09-a ran again on run 9's, because their kill follows B's start, which is now S7a's `start_successor`. Each ran in the same mirror and target dir as before, each log shows `Compiling vlite`, and each mutant's files were restored and their SHA-256 re-checked. All 8 runs are killed: with the 33 above, all 38 mutants are killed. Every byte-cap log shows `A02 calibration: f = 72 bytes per 8-byte PUT`; a passing test's output is captured, so only a failing run prints it. The re-runs fail at the same step, with the same fields, as before.

| Mutant | Test | Step and request | Observed | Expected |
|---|---|---|---|---|
| A02-a | both byte-cap tests | step 4, the 7-byte PUT id 3 | 503 `writer_unarchived_budget_exceeded` | 204 |
| A02-c | both byte-cap tests | step 5, `GET /ready` | 200 | 503 `writer_unarchived_budget_exceeded` |
| A02-e | both byte-cap tests | step 3, the 8-byte PUT id 3 | 204 with an `ETag` | 503 `writer_unarchived_budget_exceeded` |
| A02-f | both byte-cap tests | step 3, (`database_bytes`, `database_valid_bytes`) after the 8-byte PUT id 3, which answered 503 | (248, 176): the refused frame is in the file | (176, 176) |
| A02-g | the grouped test | step 3, the same | (248, 248): the refused frame is in the file and counted valid | (176, 176) |
| B08-a | B08 | step 3, the released PUT | 204 with an `ETag` | 502 `write_outcome_unknown` |
| B08-b | B08 | step 3, the released PUT | 503 `writer_authority_unavailable` | 502 `write_outcome_unknown` |
| B09-a | B09 | step 3, the released PUT | 204 with an `ETag` | 502 `write_outcome_unknown` |

- **EXECUTED, green (run 10, request 9 adopted; 2026-12-04 UTC).** S7a's `ad74a135` (request 9) merged cleanly into this branch as `8ce5be27`. Then `4ac971c5` moves B07, B08 and B09 to `Fixture::attempt_copy` and removes the row-local `scratch_copy`. The whole target printed `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 150.08s`, after a fresh `Compiling vlite v0.7.12`. No mutant ran again: every B07 to B09 mutant fails at the released PUT's answer, before A exits, so none of their kills depends on the copy.
- **EXECUTED, A01's full form (request 7).** S7a's `9e887ac7` (request 7) merged cleanly as `79d16640`, and `ce24ba91` gives A01 its full form. A01 alone printed `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 14.92s`. Its four mutants at steps 4 and 5 ran again on `ce24ba91`, in their own mirror and target dir as before. Each log shows `Compiling vlite`, and each file was restored and its SHA-256 re-checked. All four are killed. A01-h, which ran as B05-c under the fallback, now fails A01 itself, so with the 38 above all 39 mutants are killed. The failed runs' retained roots were removed after inspection.

| Mutant | Test | Step and request | Observed | Expected |
|---|---|---|---|---|
| A01-f | A01 | step 4, `wait-arrival` for `after-first-head-before-ready@1` | refused, `ha_fault_barrier_not_arrived` | the arrival |
| A01-h | A01 | step 4, `GET /v1/vectors/{absent}` beside the parked run | 404 `not_found` | 503 `writer_archive_not_ready` |
| A01-j | A01 | step 4, `wait-arrival` for `after-first-head-before-ready@1` | refused, `ha_fault_barrier_not_arrived` | the arrival |
| A01-l | A01 | step 5, the run's answer | 503 `writer_archive_position_unknown` | 201 |

- **EXECUTED, green with HA `8cf10798` merged (run 11).** HA `8cf10798` (batch 39, which carries S3 `5b8bd9af` and S7a `ad74a135`) merged cleanly as `0a15a2b4`. The merge changes neither this target, the support layer nor this section. The whole target printed `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 118.01s`, after a fresh `Compiling vlite v0.7.12`. On Windows, on the same tree, `cargo test --locked --features server --lib --no-fail-fast` printed `test result: ok. 3692 passed; 0 failed; 10 ignored`, and with `--features "server ha-fault-barriers"` it printed `test result: ok. 3749 passed; 0 failed; 10 ignored`. `python tests/api_reference.py`: OK, 952 items.
- **EXECUTED, lint.** On Linux, where the target compiles, `cargo +1.100.0 fmt --check` exits 0 and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` exits 0 (229 s; again with B05 and B06, 43 s incrementally). The target's dep-info lists this file and the whole support layer, so its in-file `cfg` was on and clippy linted it. On Windows the target compiles empty. Again on `64310be2` (B07 to B09, with HA `8c422bb1` merged), both exit 0 (clippy 538 s). Again on run 9's tree (`83eeeb9d` with request 13 adopted), both exit 0 (clippy 218 s), and that run's dep-info lists this file and every file of the support layer, `successor.rs` included. Cargo 1.100's build-dir layout puts that dep-info at `debug/build/vlite/<hash>/out/ha_disposable_writer_admission-<hash>.d`, written during that run; it lists this file and every file of the support layer. Again on run 10's tree (`4ac971c5`, request 9 adopted), both exit 0 (clippy 124 s). Again on run 11's tree (`0a15a2b4`, with A01's full form and HA `8cf10798`), both exit 0 (clippy 527 s), and that run's dep-info again lists this file and every file of the support layer.
- **INVALIDATED.** Row and mutant runs from 17:28 to 19:00 are discarded. `rsync -a` kept the Windows files' older mtimes, so cargo reused a binary built from a mutant's bytes. Since then `rows-setup.sh` touches every file it transfers, mutants run in their own mirror and target, and every recorded run shows `Compiling vlite`.
- **NOT FAILING-FIRST.** Every assertion here already holds on HA, so the first green proves nothing by itself; the red evidence is the mutants above.
- **Observed, not asserted.** B04-a disables both of the archive's ownership checks, because both call `archive_authorized`: the check before its work, and `ha_error`'s latch after a failed protocol step (`backup_policy.rs`, `ha_error`, called by both `publish_ha` and `append_checkpoint_ha` on failure). So under B04-a the worker's first archive lost its head CAS to the transfer and failed 409 `writer_fenced` while A's fence stayed serving, until the parked monitor's control deadline fenced A (`ha_control_failed`). Unmutated, the check before the work fences A with observed epoch 3 (post-bind step 3), and a head CAS lost after a passing check (S7a's B01) is latched by `ha_error` as 503 `writer_authority_unavailable`.
- **NOT RUN.** The flip without S2's C2d part 2 (point 3 above). CI runs the target from S7a's `0475d889` on, which adds it to the `ha-azurite` job (`.github` is not S3's to edit); it ran on the flip with C2d part 2 in CI run 47226841851, above.
- **INCOMPLETE.** D6: the S6 portions of B04 to B09 (see "D6: the S6 portions"). No run above asserts any part of them.
