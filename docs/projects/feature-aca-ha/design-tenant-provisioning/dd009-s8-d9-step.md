# DD-009 S8 D9 step (B-D9 part 2)

Implements the second half of decision 41's packet B-D9, `deploy/azure-container-apps/ha/s8-d9-step.ps1`: D9's
acceptance as the post-checkpoint request step `d9` ([`dd009-d9-v1-values.md`](dd009-d9-v1-values.md), sections B to
E), that is `tenant-deployment d9-accept` in its pre-created job with its values in its request. The step takes the
candidate that [`s8-d9-candidate.ps1`](dd009-s8-d9-candidate.md) assembled, checks it against every trusted input of
the request before any write, retains it once, and runs attempts until S5's d9-accept contract (2026-12-04) reports an
acceptance or a defect, or the plan's d9 pool is spent.

The module imports only `s8-d9-candidate.ps1` (G's key, and through it the C4 module). It does not import
`s8-driver-steps.ps1` or `qualify-disposable-writer.ps1`, which is to load this module: the request step is injected,
and by default it is `Invoke-VLiteS8RequestStep`, resolved when the step runs.

## Functions

- **`Get-VLiteS8D9StepCandidate -Candidate`** takes `New-VLiteS8D9Candidate`'s result or the candidate's bytes, and
  reads them as `d9-accept` does (section C): 1 byte to 1 MiB of strict UTF-8 in G's restricted profile, canonical,
  of G's candidate schema. It returns the bytes, the record, G's candidate digest of exactly those bytes (`{sha256,
  vlite.dd009-d9-candidate/1, value}`), G's acceptance key of `candidate.binding` and the key's 64-hex stem. A
  result's own `digest` and `idempotency_key` must be those.
- **`New-VLiteS8D9StepValues -Candidate -CandidateRef -LiveRef -RunId -TenantId -Binding`** returns `d9`'s four values
  (section C), as `ConvertTo-VLiteS8DrvRequest` admits them for the d9 definition: `c4_packet` and `candidate`
  (ArtifactRefs), `expected_candidate_digest` and `idempotency_key`. It checks section D first (below).
- **`New-VLiteS8D9StepReader -Channel -NotBeforeUtc -Retention`** is the `ReadOutput` handed to the request step: the
  one marker line the execution's final status calls for, through `Read-VLiteS8StepOutput`.
- **`Get-VLiteS8D9StepOutcome -Result -Anchors`** classifies one attempt, `Invoke-VLiteS8RequestStep`'s result, under
  S5's contract. Anchors are the plan's tenant, the acceptance's name and the request's candidate digest.
- **`Invoke-VLiteS8D9Step`** is the step. Its parameters: `Plan` (`runId`, `tenantId`, `requestSteps`), `Ledger`,
  `Candidate`, `Binding` (the campaign binding the request step digests), `Retention` (C4 retention over the
  content-addressed publisher), `CollectLive` (the bytes of a fresh seed-preflight C4 live packet, called once per
  collection), `Publish` (the fixed-name publisher), `Transport`, `Persist`, `Channel` or `ReadOutput`, `RequestStep`,
  `Result` (an optional map the step fills as it goes, so a caller that catches a stop holds the attempts made; an
  attempt whose request step threw stays `started`) and `Clock` (batch 80: the guard's clock, returning a UTC
  `DateTime`, which the reader also takes; without it, the channel's). It returns that map: `candidate` (the retained reference),
  `expected_candidate_digest`, `idempotency_key`, the `attempts` (n, job, operation ID, request, execution, final
  status, live packet, outcome, read, code, and `collections`: each collection's live packet, `observed_from`,
  `observed_to`, `checked_at`, `age_seconds` and `verdict`) and the `acceptance` (name, etag, raw SHA-256, length,
  accepted time).

## Section D, before any write

`Invoke-VLiteS8D9Step` retains, collects and requests nothing unless:
- the plan has exactly one d9 definition, with a pool of 1 to 10; the ledger is the run's `List[object]`; the
  retention has its publisher; the collector and the three request callbacks are given; a reader is given
  (`ReadOutput`, or a log channel that `Assert-VLiteS8LogChannel` admits); a request step is given or resolves; a
  clock is given, or the channel has one (batch 80);
- the candidate reads as above, and `New-VLiteS8D9StepValues` admits it over dry references (the candidate's own
  content address, never published):
  - **tenant_id:** the plan's tenant (the job's `--tenant`) is 32 lowercase hex and is
    `candidate.binding.scope.tenant_id`;
  - **run_id:** the plan's run is 12 lowercase hex and is `candidate.binding.run_id`;
  - **binding:** the campaign binding the request step digests is `candidate.binding`, compared in C4's canonical
    form;
  - **binding_digest:** that binding's C4 tagged digest (`vlite.s8-c4-binding/1`, the envelope's `binding_digest`) is
    `candidate.c4.binding_digest`;
  - **expected_candidate_digest** is G's digest of the bytes, and **idempotency_key** is the stem of
    `acceptance_key(candidate.binding)`.

Each attempt builds the values again over the real references: `candidate` must name exactly the candidate's bytes
(its raw SHA-256 and length, `objects/<sha>`, `application/json`, 1 byte to 1 MiB, a revision of 1 to 128 visible
ASCII characters), and `c4_packet` must be such an ArtifactRef too. `d9-accept` checks the same equalities and answers
409 `drv_request_mismatch` on any; the harness refuses first. The product's own fixture (`product_fixture` in
`candidate_vectors.json`) is such a mismatch: its `c4.binding_digest` is a placeholder, so it refuses
`binding_digest`.

## Attempts and retries

The candidate is retained once (`New-VLiteS8C4Artifact`, `application/json`). Then, for at most the plan's d9 pool (2
today), each attempt:
1. calls `CollectLive` for one packet of 1 byte to 1 MiB and retains it; a packet already used, or the candidate's own
   bytes, refuses (`c4_packet is not fresh`);
2. builds the values: the new live packet with the SAME candidate artifact, `expected_candidate_digest` and
   `idempotency_key` as every other attempt;
3. checks the packet's age (batch 80): it reads its clock once, immediately before the request step, and checks the
   packet's exact bytes there (`Get-VLiteS8C4LiveCheck`, `dd009-s8-c4-evidence.md`). A packet at most 180 s past its
   `observed_from` is fresh. A stale one is recorded and the attempt goes back to step 1, with no n consumed: no request
   published, no job started. A third stale packet in one attempt stops the run (`stale`). A packet without B's
   window, or observed after the clock, or a clock that is not UTC, stops the step (`c4_packet window`);
4. runs the request step (`-Step d9`), which publishes the request and starts the job at its next unstarted n;
5. classifies the result. Its n must be new and within the pool, or the attempt is a defect.

Why:
- **A request is single-use.** `d9-accept` consumes request n with a create-only marker, so a retry is the next n,
  never a replay; `drv_request_consumed` can only mean a reused n.
- **B consumes the live packet** it verifies, so every attempt collects a fresh one.
- **B reads a live packet only within 300 s of its `observed_from`** (`no_reader_sources.rs:948-958`). Run C's two
  attempts each dispatched a packet that B read 667 s and 675 s after it, so both were refused
  `cloud_store_unavailable` and the pool was spent (run C's finding, `dd009-s8-readiness.md`). In run C, the request
  step took 46-49 s to reach B's check, so the step dispatches only a packet at most 180 s old: B's 300 s less a margin
  D of 120 s (the coordinator's ruling 3, 2026-12-09). A stale packet is collected again before any n is spent, at
  most twice, since each n is single-use and the pool is small.
- **The candidate is never regenerated or re-retained.** The acceptance key is create-only, and G adopts an existing
  acceptance for the same candidate and acceptor, so retrying the same candidate is safe after an unknown outcome. A
  different candidate would collide with an acceptance that attempt may have published, and be refused with
  `qualification_missing`.
- **A throw from the request step stops the run** with its own message: an Unknown start is never replayed, and any
  other throw is a broken invariant.

## S5's d9-accept contract (2026-12-04)

S5 owns the `d9-accept` CLI arm and fixed its output, which is pinned as amendment 2, section I of
[`dd009-d9-v1-values.md`](dd009-d9-v1-values.md); it landed with the arm (HA batch 69).
The module keeps it in ONE table, `$script:VLiteS8D9StepContract`, the one place to edit.

- Exit 0 is a confirmed acceptance, published now or adopted. Exit 1 is every refusal, `internal_error` (a caught
  panic) included. An execution that ends without the product exiting (killed, timed out) is an unknown outcome.
- The first stdout line is `<marker> <JSON>`: canonical JSON (C4's profile), printable ASCII, at most 16384 bytes,
  whose `schema` is the marker. Anything after it, and stderr, are outside the contract.
  - Exit 0: `vlite.dd009-d9-accepted/1` with exactly `accepted_at_unix_ms` (a safe integer, at least 1),
    `byte_length` (1 to 1048576), `candidate_digest` (the request's `expected_candidate_digest`), `etag` (1 to 128
    visible ASCII characters), `name` (`<candidate.binding.scope.operations.prefix>dd009-d9/acceptances/<idempotency_key>.json`),
    `raw_sha256` (64 lowercase hex), `schema` and `tenant_id` (the plan's tenant).
  - Exit 1: `vlite.dd009-d9-refused/1` with exactly `code` (`[a-z0-9_]{1,64}`), `schema` and `status` (an integer,
    400 to 599).
- The reader asks for one marker: the accepted one when the execution's final status is `Succeeded`, the refused one
  otherwise. It is `Read-VLiteS8StepOutput $Channel <job> <execution> @(<marker>) <NotBeforeUtc> $Retention`
  (s8-log-channel.ps1): the job is the last segment of the result's job ID, the execution is the result's, and
  NotBeforeUtc is the guard's clock reading (step 3), taken just before the request step. Without `ReadOutput`, the step
  builds this reader per attempt from `Channel`; the suite injects `ReadOutput`. A found line is parsed by
  `ConvertFrom-VLiteS8C4MarkerLine`, then its closed member set is checked.

| Final status | What was read | Outcome | Stop when the pool is spent |
| --- | --- | --- | --- |
| Succeeded | an accepted line that verifies | accepted | - |
| Succeeded | an accepted line that fails parsing or verification | defect | - |
| Succeeded | no line within the log bound | retry | exhausted |
| any other | refused `invalid_arguments` | defect | - |
| any other | refused `drv_request_missing`, `drv_request_invalid`, `drv_request_mismatch` or `drv_request_consumed` | defect | - |
| any other | refused `drv_request_unavailable` | retry | exhausted |
| any other | refused `qualification_missing` | retry | G-refused |
| any other | refused with any other code | retry | exhausted |
| any other | a refused line that fails parsing or verification (its code is not taken) | retry | exhausted |
| any other | no refused line (a panic, a kill, a timeout, no exit) | retry | exhausted |
| - | a request-step result of another shape | defect | - |

The first row that matches decides. A defect stops the run unretried; when the pool is spent, the last attempt's row
names the stop.

## Refusals and stops

- `s8_d9_step_refused: <rule>`, before the write it guards: `plan`, `ledger`, `retention`, `collector`,
  `request callbacks`, `reader`, `request step`, `clock`, `candidate`, `candidate bytes`, `acceptance key`,
  `expected_candidate_digest`, `idempotency_key`, `tenant_id`, `run_id`, `binding`, `binding_digest`,
  `candidate ref`, `c4_packet`, and per collection `c4_packet bytes`, `c4_packet is not fresh` and `c4_packet window`.
- `s8_d9_step_stopped: defect (<read>) at d9 attempt <k> of <pool>: never retried; the run stops`.
- `s8_d9_step_stopped: G-refused (qualification_missing) after <pool> d9 attempts, the pool's bound; the run stops`.
- `s8_d9_step_stopped: exhausted (<read>) after <pool> d9 attempts, the pool's bound; the run stops`.
- `s8_d9_step_stopped: stale (3 live C4 packets collected, none within 180 s of its observed_from at its request step;
  B consumes a live packet only within the product's 300 s window (no_reader_sources.rs), so none was dispatched) at d9
  attempt <k> of <pool>: the run stops` (batch 80). The attempt's outcome is `stale`, with no n and no packet, and its
  `collections` hold the three.
- A throw from the request step, unchanged.

No refusal or stop echoes a value or an output line.

## Judgment calls

- **The bound is the plan's d9 pool**, 2 today; S5 suggested 3 attempts in total. A larger pool in the request-step
  table (`s8-driver-steps.ps1`) is a larger bound with no edit here.
- A refused line that fails parsing or verification is read as no code, so it retries like "any other code".
- A request-step result of another shape, and an n already used or past the pool, are defects.
- `drv_request_unavailable` retries, per the contract. `drv_request.rs` also returns it when the consumed marker's
  create or readback is not confirmed ("never reuse this n: a retry takes the step's next n"): that n is never reused,
  and the retry is the next n with a fresh packet.
- The candidate must also be in G's restricted profile and of G's schema, and a candidate result's own digest and
  key must be G's.
- The live packet's contents are B's to verify; the step checks its size, that it is fresh (never a packet already
  used, nor the candidate), and, since batch 80, its window against the step's clock.
- The clock is read once per collection, after its packet is retained and its values built, immediately before the
  request step. The guard checks the packet there, and the reader starts there (NotBeforeUtc). Without `Clock`, the
  step reads the channel's clock, so Run's composition, which passes none, uses its channel's. A collection's record
  joins the attempt at its first collection, with outcome `collecting` until its request step starts.
- A stale packet is retained before it is checked, so each collection is evidence; the request names only the fresh
  one.

## Executed offline evidence (2026-12-04)

Pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711, on `0e4d9ce0` (B-HW WIP) with this module:
- **`s8-d9-step.test.ps1`: 794 checks on both shells.**
  - The anchors: for both fixtures in `candidate_vectors.json`, the candidate digest, acceptance key and
    idempotency key the step derives are the product's pinned values, and the harness fixture's values carry them.
  - The envelope: `ConvertTo-VLiteS8DrvRequest`, with the real d9 definition, admits the values for every n of the
    pool, and writes canonical bytes whose run, tenant and binding digest are the candidate binding's.
  - S5's contract: every row. An accepted line with another name or operations root, digest or digest domain, or
    tenant, an extra or missing member, a time of 0 or as text, a length of 0 or past 1 MiB, a bad etag or SHA-256,
    another schema, non-canonical JSON, a stray space or a non-ASCII character is a defect. A refused line with an
    uppercase code, an extra member, a status outside 400 to 599 or as text, a malformed code, another schema or
    non-canonical JSON is not that code. A result of another shape (no or a numeric status, no read, a read neither
    Found nor Pending, two markers, the other status's marker, an n outside 0 to 9) is a defect.
  - The reader, over the real `Read-VLiteS8StepOutput` and a fake workspace: the marker by status, the job and
    execution, the window, Pending after the channel's bound; a NotBeforeUtc that is not UTC refuses.
  - Section D: each rule and its edges, among them a canonical candidate of exactly 1 MiB (admitted) and of 1 MiB
    and a byte, an uppercase tenant or run even when the candidate carries it, a binding with one member changed or
    outside the profile, a candidate reference naming other bytes of the same length, and live references at 1 byte
    and 1 MiB (admitted) and past their edges.
  - The orchestration, with injected stubs: accepted at once; each retry row then accepted at the next n with a
    fresh packet; each defect stops after one attempt; `qualification_missing` on both attempts stops G-refused
    after exactly 2; each other retry row exhausts the pool; the last attempt names the stop; a pool of 3 gives three
    attempts; a throw from the request step stops with its message; a reused or out-of-pool n stops; a reused packet,
    the candidate as the packet, and bad collector output refuse; every refusal before any write leaves nothing
    retained, collected or requested; the default request step resolves when the step runs; and the real reader
    through a log channel. Every attempt names the same candidate artifact, digest and key, and the candidate is
    retained exactly once.
- **Red:** against a stub module whose functions return nothing, both shells fail at the first check
  (`harness fixture: G's candidate digest of the bytes`).
- **Mutants:** 100 and a comment-only control, each run alone in its own process by `-Mutants`, on both shells. All
  100 are killed on both, each by the same check on both shells, and the control survives with 794 checks. They
  break:
  - the candidate: its type, its 1 MiB edge, G's profile, the canonical form, the schema, G's digest, the key's match
    and stem, a result's claimed digest and key, and the canonical comparison (ordinal, and never the same outside
    the profile);
  - section D: the tenant's and run's grammar and equality, the binding, its digest and the digest's domain; the
    candidate reference's validity, bytes and length; the live reference, and which reference is the packet; each
    ArtifactRef rule (members, SHA-256, name, both length edges, media type case, revision characters and length);
  - S5's contract: every row, the `refused *` wildcard, first-match order and the default for no row; the accepted
    line's members, time, both length edges, digest, etag, name, SHA-256 and tenant; the refused line's members,
    code, status and the status's type; one marker found, the right marker, an empty Pending, the result's n and
    status; the reader's marker, job, UTC check and window;
  - the orchestration: the pool's bound, both edges and single definition; each pre-write check; the default request
    step; the dry values; the retained candidate in the values; the acceptance's name; one fresh packet per attempt
    (count, size, freshness, never the candidate); accepted returns; a defect stops; the G-refused stop; the last
    attempt names the stop; n's freshness and pool; a request-step throw taken for a retry; the caller's Result.
  - Left out as equivalent (reasoned, not run): re-retaining the candidate in each attempt (C4 retention returns the
    first reference for identical bytes and does not publish again), and decoding the candidate's UTF-8 leniently
    (the replacement character fails G's profile).
- **The ordinal guard** (`s8-ordinal.test.ps1`) scans the module with zero exemptions: `s8-d9-step.ps1:
  violations=0` and 51 checks on both shells.

## Batch 80 evidence (2026-12-09)

Pwsh 7.6.11 and Windows PowerShell 5.1, on batch 79's `dd3d933b` with batch 80's modules; the cross-suite record is
`dd009-s8-c4-evidence.md`'s "Batch 80" entry under "Executed evidence".
- **`s8-d9-step.test.ps1`: 821 checks on both shells.** The new cases, through the stubbed request step and a clock
  the world sets:
  - stale, stale, then fresh (181 s, 181 s, 180 s): one request step, at the attempt's first n, naming the fresh
    packet; the attempt records the three collections with their windows, the clock that checked each, their ages
    and verdicts; each packet is retained once;
  - 180 s past `observed_from` is fresh at once;
  - through the real reader and a log channel, with no `Clock` of the step's own, the guard reads the channel's clock
    once per collection, and each attempt's reader window starts at that reading;
  - three stale packets stop the run, naming B's 300 s window, with no request step: no request published and no job
    started; the caller's `Result` holds the stale attempt and its three collections; a second attempt that is never
    fresh stops at its own bound, and each attempt keeps its own collections;
  - a packet without a window, observed after the clock, observed from after the clock or from after its
    `observed_to`, and a clock that is not UTC each refuse `c4_packet window` with no request and no other
    collection; no clock and no log channel refuses `clock` before anything is retained, collected or requested.
- **Red first:** the final suite against `dd3d933b`'s module, with its assertions made non-fatal and a trap that
  counts a throw and goes on, the same on both shells: 818 checks evaluated, 23 failed and 3 threw, each a batch-80
  case, and every older check passed.
- **Mutants:** all 114 and the control, each alone in its own process, on both shells: every mutant killed on an
  assertion or the module's own refusal, and the control surviving with 821 checks. The 14 new ones:
  - `guardOff` (every packet dispatched), `windowStop` (a packet without a window dispatched), `clockCheck` (no clock
    admitted) and `clockDefault` (the channel's clock not taken);
  - `nConsumed` (a request step for every collection, before the guard), `clockOnce` (one clock reading for all of an
    attempt's collections) and `readerClockAgain` (the reader's window from another clock reading);
  - `recollectOff` (no recollection), `recollectUnbounded` (no bound), `recollectBound` and `recollectBoundLow` (the
    bound off by one either way);
  - `staleOutcome`, `staleRecorded` and `collectionsKept` (the stale attempt, its record and its collections not kept).
- **Two scaffold fixes.** Run first, two mutants died in the suite's own code, not on an assertion. `nConsumed` died in
  the request-step stub, which indexed past its scripted plays: the stub now replays its last play for a call past the
  script (or answers Failed with no line when none is scripted), so the suite's assertions decide, and `nConsumed` dies
  on `accepted at once: request steps (got '2', wanted '1')`. The older `resultAttempts` (the step's Result without
  its attempts) died reading into the missing list: a new check that the Result holds its attempts now kills it,
  `accepted at once: the result holds its attempts`. The whole table was run again after the first fix, and
  `resultAttempts` after the second, on both shells.

## Not in it

- The wiring: `qualify-disposable-writer.ps1` loading this module, and the CI child passing the plan, the ledger,
  the retention, the collector (from `New-VLiteS8C4SeedPreflightStage` and `New-VLiteS8C4Live`), the publishers and
  the log channel.
- The d9 pool's size, a row of the request-step table in `s8-driver-steps.ps1`.
