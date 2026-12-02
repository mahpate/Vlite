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

For a deterministic post-transfer probe, let the pending operation perform its next authority check, or unpark the monitor and observe `writer_fenced`, while shutdown remains parked; only then assert new A reads/writes and `/ready` return **503 `writer_authority_unavailable`**. A stale local `/ready=200` before any recheck is not a storage-fencing failure. B's successful probe is GET `/ready` **200**, GET seed vector **200**, and a designated PUT vector **200**, all with `x-vlite-epoch=E+1`; suppress automatic B archiving until the authoritative snapshot comparison finishes.

**Site placement contract:** enum membership alone is not a reachable hook at this base. Decision 22(d) freezes the eleven barrier-site placements in this section: S2d owns startup, restore, claim and local I/O; S3(d) owns `before-head-cas`, `after-upload-before-response` and `after-first-head-before-ready`. The placements are: `before-head-cas` immediately before the conditional head write using its already-captured observation; `after-final-authority-check-before-ack` after the **last** authority verification (and applicable local guard) of the selected response; `after-commit-check-before-local-mutation` after the pre-commit verification, before engine changes; `before-local-flush` before old-attempt persistence; `before-backup-state-write` after that update's local state guard, before its atomic write; `during-restore-replay` once per verified archived checkpoint, before its batch applies (decision 22 addendum (iv); this replaces the earlier "once per applied frame before final restored witness"), with injection occurrences counting writes within their phase. For this plan `after-upload-before-response` is **after payload upload, before final publication authorization/head confirmation**, not after a claimed successful response. Any deviation requires re-freezing with the coordinator, including its expected public result, not broadening to arbitrary 2xx/5xx. `after-first-head-before-ready` is before applying the first receipt to the latch.

**Decision 22(h):** `after-claim-before-first-head` has two ordered placements with one site identity (scope, nonce, E):

1. S2d pre-bind: in startup, after the claim receipt and the `claim.json` publication (decision 26 I-1), before the data listener binds. B04, R01 and R02 arm it after `wait-attempt` and before `continue` (the go gate refuses every other op before `go`, and the site exists only after `go`), so their `@1` is this occurrence and no listener exists.
2. S3 (d) post-bind worker: the first statement of `Runtime::initial_base` while the baseline is unconfirmed, before the run slot (`cf82a265`). A01 arms it after bind, so its `@1`-since-arm is this occurrence, and a POST run can then publish the first head. Superseded for A01 by decision 22 addendum (i) (2026-12-02): an arm after bind can miss this worker occurrence, so A01 pre-arms `@2` before `continue`; the pre-bind occurrence passes as `@1` and the worker's parks as `@2`. There is no worker gate.

Occurrence counting stays "since arm". The enum is unchanged and the eleven sites stay frozen.

Every `@1` below is occurrence 1 of the exact site since arm. `@2` replay means a base with at least two verified archived checkpoints (decision 22 addendum (iv)); assert those checkpoints exist before arming. Committed frames alone do not create replay occurrences.

| Scenario id | Processes A/B and epochs | Barrier(s) armed, occurrence | Action while parked | Exact expected HTTP/refusal, authority and witnesses | Invariant proved |
|---|---|---|---|---|---|
| B01 head loses to T | A serving E; B E+1 | A `before-head-cas@1`, archive task/null request; monitor+shutdown parked | Transfer using A's control host from current H_A; wait exact T(H_A); resume A, then start B | Old head PUT gets Blob 412; archive-trigger is control `OK`, not HTTP success; archive failure event `writer_authority_unavailable`, or public run **503** with that code if the HTTP snapshot path is deliberately selected. Before B: exactly T(H_A), no A head change. After B: S_B(E+1,H_B;H_A), A probes 503; R_A retained, no startup Q invented, R_B exists/Q_B absent. Unselected old uploads remain inventory debt. | S2 isolated attempt; S3 authority-only publication; S5 T freezes selected base; S6 late uploads do not resurrect authority. |
| B02 final-check residual | A serving E; B E+1 | A `after-final-authority-check-before-ack@1` on selected PUT; park monitor+shutdown **before** dispatch | At arrival local commit and last check are complete; transfer to T(H_A); publish B baseline; release A without rechecking A first | Selected A PUT **200**, header E, may arrive **after T**. This is the explicitly permitted residual, not a zero-stale-ack test. Authority remains S_B(E+1,H_B;H_A); the tail vector is absent on B (**404**). After monitor runs, A probes 503. R_A/R_B remain, no fabricated Q. | S2 tail-loss boundary; S3 final-check limitation; S5/P head safety, not platform exclusion or ACK linearization. |
| B03 restored loses claim to T | A prepared E; B E+1 | A `after-restore-before-claim@1` | Transfer R(E) -> T(H1); release A; start B | A startup exits nonzero, no data listener/HTTP; claim maps to **409 `writer_authority_conflict`** in structured startup error (not an actual HTTP reply). No second read/re-claim. I_A, restored witness then Q_A(`writer_authority_conflict`,restored), no R_A. Before B exactly T(H1), after B S_B(E+1,H_B;H1), R_B/no Q_B. | S2 same observation for restore/claim, one-shot claim; S5 second T cannot be adopted silently; S6 no-resume. |
| B04 claim is not readiness | A claimed E; B E+1 | A `after-claim-before-first-head@1` | Preserve C_A(E), transfer to T(H1), then release failed first archive; start B | Before T, no listener/HTTP: B04 remains the pre-bind ordering test under decision 22(e), not a synthetic HTTP status. After transfer A is non-serving and its first archive refuses 503 `writer_authority_unavailable`; head stays null until B. R_A exists, never proves latch open; no startup-Q requirement for an already-receipted claim. B produces R_B and S_B(E+1,H_B;H1). | S2 receipt order; S3 decision 9/G8; S5 steps 7-9 ordering; S6 retained claimed attempt. |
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
| N01 duplicate nonce allocation | A's first allocation retained; B's allocation collision fixture at same E and root | No nonce-setting RPC. Use B's authentic `wait-attempt` before allocation and continue | In a dedicated collision case, preoccupy B's intent name and attempt directory with a strict retained-attempt fixture for that same nonce; capture byte/tree digests; continue B | B exits nonzero **`writer_authority_unavailable`**, semantic 503/no HTTP, on create-new intent collision. Existing intent/directory/receipt/Q bytes are unchanged; no overwrite, adoption, re-claim, or extra Q written into the occupied attempt. Authority R(E) unchanged. This is **fixture-induced collision**, not proof of two naturally repeated RNG draws. Existing `every_allocation_is_a_new_attempt_and_never_reuses_one` is the direct same-nonce allocator oracle. | S2 create-new/no-resume; S6 duplicate inventory refused. |
| F01 StorageFull download | A restoring E; B later fresh E | Attempt gate before continue; decision-22(b) one-shot download I/O fault (below) | Return actual `io::ErrorKind::StorageFull` from matching download write after at least one successful write; do not exhaust shared disk | A exits nonzero, typed error **507 `writer_image_space_insufficient`**, **no HTTP because pre-bind**; I_A, Q_A(space_insufficient code, intent), no receipt. Exact R(E) unchanged. Fault consumed; B fresh nonce succeeds at same E and reaches S_B(E,H_B;H1). | S2 decision 16a real download I/O translation, not just free-space arithmetic; S6 failed allocation retained/accounted. |
| F02 StorageFull replay | A replaying E; B later fresh E | `during-restore-replay@2` plus decision-22(b) one-shot replay write fault | At arrival arm/verify scoped replay-write fault; release; error in database/replay persistence | Same **507 `writer_image_space_insufficient`** semantic startup error/no HTTP, Q_A at last durable stage **intent** (not restored), no R_A; exact R(E) until B. B fresh nonce restores all frames and reaches S_B(E,H_B;H1). No successful restore/claim event for A. | S2 replay ENOSPC and quarantine; S6 no failed replay reuse. |
| A01 admission before baseline | A claimed E with `--archive-policy-file` and no `VLITE_ADMIN_DIR`; B not needed | A `after-claim-before-first-head@1`, armed after bind, parks the post-bind first-head worker before the run slot; then `after-first-head-before-ready@1`. B04 retains the pre-bind occurrence (decision 22h) | Issue data/read/ready and exact archive-trigger requests before baseline; release only first-head worker after observations | At C_A(E), vector GET/PUT, search, database, exact GET `/v1/admin/cloud-backup/sets`, `/ready` => **503 `writer_archive_not_ready`** with E header; exact GET `/v1/admin/cloud-backup` => **200** (12c, `writer_fence.rs:355-361`); health/diagnostics 200. Exact POST `/v1/admin/cloud-backup/run` is admitted on ownership (12a) and succeeds **201** only when its real baseline publication is allowed; its runtime comes from the archive policy (`src/server/admin.rs:423-445`). The 409 `admin_directory_disabled` occurs only in router fixtures without a runtime. While the run response is pending it must not open the latch early. HEAD-only arrival still leaves data/ready 503 until own receipt confirmation. After confirmation: S_A(E,H_A), R_A/no Q_A, ready and seed GET 200. Wrong method/path must never receive the ownership-only exemption. | S3 decisions 9,12a and assignment 12c: no baseline deadlock, handler reachable without admin dir, admission != confirmation. |
| A02 exact hard caps | A serving E; B not needed | `before-new-write-admission@1` for controlled requests, optional commit barrier for concurrent frame reservation | Configure count cap to admit exactly N further frames; in separate fixture configure byte cap to exact sum of encoded frames; submit equality then one projected-over frame, direct and grouped | Equality PUT **200**; next or projected-over PUT **503 `writer_unarchived_budget_exceeded`**, rejected frame absent locally. Record S_A(E,H_A) unchanged until archive, R_A/no Q_A. Reads 200; `/ready` uses mutation admission and returns 503 at exhausted cap. Confirm real newer snapshot receipt, then eligible next PUT 200. Explicit (0,0): baseline and reads succeed, all writes 503. | S3 D-S8-2 count+byte hard cap, no guessed size/default, atomic reservation; archive authorization separate. |

**Required limitations, not assertion loopholes:**

- B09 requires the foreground append/sync location and pins **502**; any background flush coverage must be an additional separately named subcase, not replace it.
- Decision 22(e): first baseline publication starts after the data listener binds, through a post-bind first-head worker, so A01 observes HTTP. B04 remains the pre-bind ordering test. Do not assert fake HTTP 503 for a closed port, add a public debug route, or claim admission is tested using only unit fences.
- F01/F02 require both the structured **507 semantic status** and persistent quarantine. At the inspected base startup errors collapse to strings [IMG], so a printed refusal code alone does not demonstrate a transported HTTP 507. No pre-bind HTTP can be returned. Decision 22(c) requires S2c's JSON startup error line to carry `status` and `code` for every typed startup refusal, for example 507 `writer_image_space_insufficient`; `writer_image_quarantined` carries the reason and the stage. A startup refusal never binds a listener. A real disk that also prevents Q persistence yields **quarantine incomplete**, not success; the injected failure must be single-use on payload I/O so witness fsync can complete.
- N01's before-allocation gate is a proposed ordering obligation, not established by the current unapplied snippet. It does not grant the driver a nonce-setting command. Retain the existing unit allocator test for an actual duplicate `allocate(record)` invocation, and require fresh A/B nonces on real restarts. A natural 128-bit collision is not a meaningful probabilistic test.
- A future archive-uncertainty extension should test 503 `writer_archive_position_unknown`, no refunded reservations, and recovery only through a fresh cut and confirmed receipt. It needs separately specified Applied/Unresolved fault cases; do not fold arbitrary authority outcomes into B06's known-transfer oracle.

**Control-host T races (S5):** B01 and R03 exercise the required production CAS through the existing control host and need no extra Barrier variants. For the reverse B01 ordering, release the old head CAS, observe exact H_A2, then issue T with that **new** observation: T must select H_A2 as base; B's baseline restores it. A stale transfer intent must return control `ERR authority_mismatch` with no CAS. CR-S5-L6's suggested `before-transfer-cas` / `after-transfer-before-seal` are **not among the eleven accepted names**, and the hook has no lifecycle seal. If a future test needs to pause T itself, add/gate variants in this same S7 control path and document the site identity separately. Do not place fake pause points in the offline phase-two driver or claim an S7 transfer reply is a lifecycle terminal seal [S5, CTL].

## 3. Harness API (STATIC: proposed support layer)

Keep all interleaving tests in the one target. Add a narrowly owned `tests\support\ha_disposable_writer\mod.rs` later, building on the **existing** `tests\support\ha_control\mod.rs`, not a second TCP transport. The following signatures are design sketches; private production types named here are **not accessible to an integration crate today**.

```rust
type HarnessResult<T> = Result<T, HarnessError>;

impl Fixture {
    fn new(case: &'static str, deadline: Instant) -> HarnessResult<Self>;
    fn bootstrap_epoch_two(&mut self) -> HarnessResult<AuthorityObservation>;
    fn spawn(&mut self, label: &'static str, spec: WriterSpec)
        -> HarnessResult<WriterProcess>;
    fn observe_authority(&self) -> HarnessResult<AuthorityObservation>;
    fn assert_authority(&self, expected: &AuthorityExpectation) -> HarnessResult<()>;
    fn attempts_offline(&self, label: &'static str)
        -> HarnessResult<Vec<AttemptView>>;
    fn finish(self) -> HarnessResult<()>;
}

impl WriterProcess {
    fn wait_control(&mut self, deadline: Instant) -> HarnessResult<()>;
    fn announced_attempt(&mut self, deadline: Instant)
        -> HarnessResult<ha_control::Site>;
    fn arm(&mut self, point: BarrierPoint, occurrence: NonZeroU32)
        -> HarnessResult<ArmedBarrier>;
    fn continue_attempt(&self) -> HarnessResult<()>;
    fn wait_listening(&mut self, deadline: Instant) -> HarnessResult<Url>;
    fn call(&self, request: RequestSpec, deadline: Instant)
        -> HarnessResult<HttpObservation>;
    fn begin_call(&self, request: RequestSpec, deadline: Instant)
        -> HarnessResult<PendingHttp>;
    fn park_monitor_and_shutdown(&self) -> HarnessResult<()>;
    fn trigger_archive(&self) -> HarnessResult<()>;
    fn transfer_once(&mut self, expected: &AuthorityObservation)
        -> HarnessResult<TransferObservation>;
    fn wait_event(&mut self, expected: EventPredicate, deadline: Instant)
        -> HarnessResult<JournalEvent>;
    fn kill_and_reap(&mut self, deadline: Instant) -> HarnessResult<ExitStatus>;
}

impl ArmedBarrier {
    fn wait_arrival(&mut self, deadline: Instant) -> HarnessResult<Arrival>;
    fn release_and_wait_resumed(self, deadline: Instant) -> HarnessResult<()>;
}
```

`WriterProcess` owns Child, stdout/stderr drain handles, exit watch, control client, announced site, private capability-file ownership and armed-selector ledger. `ArmedBarrier` cannot authorize a different child/run/site. `PendingHttp` owns an already-started worker; `finish(deadline)` joins it and returns exact status/code/headers/body, not success-on-timeout. Deadline values passed to the std client remain inside its supported bounds.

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
| B03 | D0,D1,D2,D5; D6 for classification | BLOCKED. |
| B04 | D0,D1,D2,D3,D5; D6 | BLOCKED at the inspected base; decision 22(e) fixes this as the pre-bind ordering test. |
| B05 | D0,D1,D2,D3,D5; D6 | BLOCKED. |
| B06 | D0,D1,D2,D3,D5,D6 | BLOCKED at the inspected base; decision 22(d) freezes the exact hook placement. |
| B07 | D0,D1,D2,D3,D5; D6 | BLOCKED. |
| B08 | D0,D1,D2,D3,D4,D5,D6 | BLOCKED. |
| B09 | D0,D1,D2,D3,D4,D5,D6 | BLOCKED; foreground flush call site required. |
| B10 | D0,D1,D2,D3,D5,D6 | BLOCKED; private backup-state runtime not wired. |
| B11,C01 | D0,D1,D2,D5,D6 | BLOCKED; crash/witness preservation cannot be inferred from unit objects. |
| R01,R02 | D0,D1,D2,D3,D5; D6 for same-E quarantine eligibility | BLOCKED. |
| R03 | D0,D1,D2,D5,D6 | BLOCKED; existing per-host one-shot transfer suffices after wiring. |
| N01 | D0,D1,D2,D5; D6 for duplicate classification | BLOCKED as process collision; fixture-seeded same-name intent is not natural RNG evidence. |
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
