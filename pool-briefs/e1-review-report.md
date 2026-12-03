# DD-009 E1 independent correctness review

**Review complete; changes requested.** One interleaved-retry limitation was reproduced on the unchanged implementation, and nine additional mutants survived all 945 original provisioning/failover tests. Five findings below concern missing regression coverage, not defects asserted to exist in the current production logic. No Blocker safety violation was demonstrated. Pristine formatting, strict Clippy, targeted tests and the full default library suite passed, but the additional F1 reproducer failed; this is not an overall correctness-validation pass or production qualification.

## Scope and method

- Reviewed `e881bc10d3bde37623bb6117573f5eee72e5b460` against its first parent, `4716f71c7488022495a09ec92c394bfca6c855fe`, using `git diff HEAD~1~1 HEAD~1`. Checkout HEAD is `23fa56347478fa00b1b306d6892679e357d88a46`, the review-brief commit. `git diff --quiet HEAD~1 HEAD -- src docs Cargo.toml Cargo.lock` confirmed that the reviewed implementation and HEAD sources match. All source citations below are consequently valid at HEAD.
- Read all six changed files, the E1 brief, design sections 2, 3 and 7, and the published E0 signatures/requirements in `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md:2276-2403`. Applied the supplied D1 C, D2 B, D3 B, D4 B, D5 B, D6 B, D7 C, D8 A, D9 B and D10 B rulings, rather than treating the design's original open decisions as unresolved.
- Followed the reused journal CAS/high-water helpers, create/read helpers, real `TransferLanded` construction and the in-memory fault store. Runtime tests used the repository's real prefix-to-T fixture and its real `transfer::landed`; no landed capability was fabricated.
- Archived E1 into a task-specific directory outside the checkout. All mutations, supplementary tests, Cargo output, copied dependency caches and runtime temporary files were external. No branch changes, commits, pushes or source edits were made in the checkout.
- Removed that external directory after all checks completed. Final scope verification showed only this report as untracked and no implementation changes; the report was validated as nonempty strict UTF-8 below 1 MiB.

## Findings

### F1 - Major: an ambiguous append is only tail-idempotent

**HEAD evidence:** `src/server/failover_suffix/journal.rs:312-325,330-365`; implementer evidence `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e1-suffix-journal.md:33-34`; design `pool-briefs/dd009-slice-e-design.md:143-145`.

The retry recognizes an already committed event only when its decoded event equals the current **last** event. With the same valid owner, let Pending A's journal CAS commit but return `Unknown`, append distinct settling observation B, then retry A. The retry returns sequence **3**, not A's original sequence **1**; the committed history is A, B, A.

This was **executed against restored, unmutated production sources**. Supplementary test `review_ambiguous_retry_after_intervening_event_reuses_original_reference` failed with `left: 3, right: 1`:

```rust
let lab = Lab::new();
let owned = lab.claim("resume", &lab.predecessor()).unwrap();
let a = lab.pending(&owned);
lab.memory.fault(Op::Put, "journal.json", Fault::After, 0, 1);
assert!(lab.ops().append_suffix_event(&owned, &a).is_err());
let b = contract::SuffixEvent::LandedBound {
    identity: lab.identity(&owned),
    receipt: lab.receipt(),
};
lab.ops().append_suffix_event(&owned, &b).unwrap();
assert_eq!(lab.ops().append_suffix_event(&owned, &a).unwrap().sequence, 1);
```

**Impact and qualification:** this duplicates logical append content, not sequence numbers, and does not fork or corrupt the parent chain. The evidence correctly promises identical-*last*-event retries, so this is not a claim that its narrower statement is false. It is a limitation of a stronger exactly-once crash/ambiguity interpretation. The trace requires another append to intervene, for example another already-in-flight append sharing the owner. A driver that enforces single-flight appends and reconciles every unknown before progressing can exclude it; E1 does not express or test that precondition, and E5's driver is still a stub. A process restart alone, with no intervening append, is not this reproducer.

**Recommendation:** freeze and test the single-flight/reconciliation requirement before integration, or carry a stable append identity/expected position through ambiguous retries. Blindly deduplicating equal content anywhere in history would also suppress legitimate repeated observations, so it is not an adequate general fix.

### F2 - Major: none of the four literal bounds is pinned by the new tests

**HEAD evidence:** `src/server/failover_suffix/contract_tests.rs:91-103`; `src/server/failover_suffix/journal_tests.rs:567-633`; production bounds at `src/server/failover_suffix/contract.rs:9-12,204-205,250-251,354-360,384-400`.

Four independently applied mutants all survived the complete original 945-test selectors:

| Mutation | Concrete wrong behavior admitted by mutant | Additional failing test executed |
|---|---|---|
| `MAX_TEXT: 2048 -> 2049` | A 2049-byte Pending subject is accepted | `review_text_limit_is_literal_2048_bytes` |
| `MAX_REFERENCES: 128 -> 129` | 129 short, otherwise valid evidence references are accepted | `review_reference_limit_is_literal_128_entries` |
| `MAX_EVENT_BYTES: 65536 -> 65537` | A valid JSON event padded to 65537 bytes is decoded | `review_byte_limit_is_literal_65536_bytes` |
| `MAX_EVENTS: 256 -> 257` | A distinct 257th event is persisted after 256 valid indexed events | `review_event_limit_is_literal_256_entries` |

The byte test computes its rejected boundary from the mutable production constant. The history test likewise builds `MAX_EVENTS` entries before checking one more. The large subject test simultaneously violates several bounds; there is no isolated 2049-byte subject or 129-entry vector. These tests therefore remain green when the contract is relaxed.

**Current implementation:** the literal limits are correctly implemented on inspection and all four supplementary literal-boundary tests passed on restored production code. This is a demonstrated test gap, not an observed out-of-bound acceptance by the reviewed source.

**Recommendation:** pin literal acceptance/rejection pairs (2048/2049, 128/129, 65536/65537, 256/257), varying one limit at a time. Exercise encode/decode and journal no-write behavior, including the other bounded vectors and UTF-8 byte rather than character length.

### F3 - Major: the compatibility test compares parsed values, not bytes

**HEAD evidence:** `src/server/failover_suffix/journal_tests.rs:431-459`, particularly `serde_json::to_value` at line 437; persisted field declarations at `src/server/failover_suffix/journal.rs:20-34`.

Moving the `schema` field immediately after `phase_two_id` changes canonical serialized bytes while retaining precisely the same parsed keys and values. All 945 original tests still passed (946 total in that run, including an unrelated reviewer test). The existing compatibility test cannot detect this change.

**Executed negative control:** `review_legacy_suffix_roundtrip_is_byte_exact` deserialized the following literal E0 golden and compared `serde_json::to_vec` directly with the original byte vector. It failed under the field-order mutant and passed on the restored implementation.

```json
{"schema":"vlite.tenant-deployment.transfer-suffix.v1","phase_two_id":"phase-two","lifecycle_generation":1,"transfer_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
```

This golden is **193 UTF-8 bytes**, SHA-256 `bfab26636c55620d63373a8b95a5c5764e53242951e8f5b34e55aa7fb5c3138e`. No newline is included.

**Current implementation:** the four declarations retain their E0 order/types and the two optional fields use `default` plus `skip_serializing_if = "Option::is_none"`. The literal byte comparison passes and demonstrates omission of both optional fields while unset. This does not promise preservation of arbitrary whitespace or property order in externally hand-written JSON.

**Recommendation:** retain an actual byte golden, and add exact expected encodings when each optional field is first set. Parsed-object equality is not a substitute for this requirement.

### F4 - Major: the exact-generation ambiguous-claim condition is untested

**HEAD evidence:** `src/server/failover_suffix/journal.rs:243-258`; current ambiguity test `src/server/failover_suffix/journal_tests.rs:270-305`.

Removing only `&& journal.generation == generation` from the ambiguity-resolution branch left all 945 original tests green.

**Scenario:** read predecessor P, claim attempt A, commit one suffix event so the journal generation advances, then retry the original claim with A and P. The real implementation correctly returns `actuator_fence_stale`; the mutant incorrectly returns another grant even though this is no longer the exact immediately resulting journal generation.

**Executed failing test:** `review_ambiguous_retry_requires_exact_resulting_generation` performed that sequence and asserted the stale error. It failed on the mutant (`unwrap_err` received `Ok(SuffixOwned)`) and passed on restored code.

**Recommendation:** add this case, independently of the already-covered wrong attempt and wrong fence cases. The current condition is correct, but the stated exact-attempt/fence/generation recovery property is not fully regression-protected.

### F5 - Major: D5's read-back cancellation bit and full settling list are not regression-protected

**HEAD evidence:** `src/server/failover_suffix/journal_tests.rs:463-523`; `src/server/failover_suffix/journal.rs:219,268-284`; `src/server/failover_suffix/contract.rs:324-333`; implementer decisions at `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e1-suffix-journal.md:50-65`.

Two independent mutants survived every original test:

1. Capture the cancellation bit from the initial slot read at line 219 instead of the final read at line 277. If cancellation becomes true during the journal claim CAS, the resulting grant incorrectly carries false.
2. Add `RouteObserved` to `SuffixEvent::settling`'s excluded/acting variants. A cancelled owner then incorrectly loses permission to persist exact historical route observations.

**Executed failing tests:** `review_claim_captures_cancellation_at_readback` installed a hook on the claim's journal `Put`, requested cancellation in that hook, then asserted that the returned grant was cancelled and `suffix_holds` refused it. `review_cancelled_route_observation_remains_appendable` appended a valid route observation under captured cancellation. Each failed on its respective mutant and passed on restored code.

**Current implementation:** both behaviors are correct. However, the existing cancellation test checks only Pending and Handoff as successful settling records, despite the decisions listing nine permitted variants. It does exercise all four excluded event variants, `suffix_holds`, and close.

**Recommendation:** test all nine allowed variants and the cancellation flip between initial validation and final slot readback. Preserve captured cancellation semantics in E1; downstream D2 adapters still need their own fresh slot/resource/final-owner checks.

### F6 - Major: close's exact completion-digest readback is not tested adversarially

**HEAD evidence:** `src/server/failover_suffix/journal.rs:471-482`; positive close test `src/server/failover_suffix/journal_tests.rs:527-552`.

Removing only the final comparison of the read-back `completion_digest` with `completion.digest()` left all 945 original tests green. The positive test checks that the normal write stored the supplied digest, but never changes or falsifies the subsequent readback.

**Scenario/test executed:** `review_close_requires_exact_digest_readback` arranged a fault-store hook so that, after the close CAS, the next journal read returned the same closed owner/fence with a different valid digest. It asserted that close returned an error. The mutant incorrectly returned success; restored code refused.

This is a fault/readback negative control, not a claim that ordinary compliant appenders can mutate an already closed journal.

**Recommendation:** retain the mismatch test, and add missing-digest and unreadable-readback variants. Current close logic performs the required exact comparison; its regression coverage does not establish that it must do so.

For F2-F6, the failing tests above are **negative controls on forbidden mutants**, not failures misattributed to unchanged production code. A test gate requiring those mutations to be killed fails with the current committed test suite. The added property tests themselves pass on the restored implementation.

## Answers and verified-correct properties

### 1. Claim and acting ownership

**Different attempts sharing the same predecessor:** only one wins. The update closure compares the predecessor attempt, fence and generation; after a CAS conflict, retrying the closure does not refresh the expected predecessor. The concurrent test counts exactly one acting winner, and the loser cannot steal by retrying. Evidence: `journal.rs:228-266`; `journal_tests.rs:231-266`.

**Same attempt caveat:** replaying the exact successful claim can return another `SuffixOwned` value at the same fence. That is intentional lost-acknowledgement recovery, not a unique-per-call permit. The one-winner argument assumes different resumers use distinct attempt identities; it does not prevent two callers sharing the same attempt from receiving equivalent grants.

**Refusals:** non-Transfer intent, a foreign landed operation, wrong tenant/slot operation/request digest/kind/L, missing slot, and unrouted headless T all fail before a successful journal mutation. Persisted intent equality is checked. Existing tests assert unchanged journal bytes for the main refusal cases. `TransferLanded` is opaque and minted by `transfer::landed`, not decoded from request JSON. Evidence: `journal.rs:170-218`; `journal_tests.rs:308-393`; `tenant_provisioning/transfer.rs:443-514`.

**Cancellation is deliberately not a claim refusal:** a cancelled slot can obtain a non-acting grant for settling/Pending. Calling this an acting winner would be incorrect: `suffix_holds`, acting event appends and close refuse captured cancellation.

**Fence and mark:** a successful predecessor transition sets `expected.fence + 1`; exact retry does not increment it again. The first claim sets suffix-only mode, later claims clone/preserve the existing state, and mismatched receipt/L/phase-two identity refuses. `raise_mark`, journal readback, final slot read and mark readback all precede success; mark equality is required. The exact ambiguous-result branch includes attempt, resulting fence and resulting journal generation. Evidence: `journal.rs:228-285`; `journal_tests.rs:270-305,340-374`. F4 concerns missing negative coverage, not a missing production comparison.

**Stale ownership:** suffix methods require matching attempt/fence, present matching suffix state, no completion digest and an open journal. A later owner invalidates the predecessor's holds, append and close. Existing generic-path refusal tests also passed within the 945-test run. Evidence: `journal.rs:85-99,288-292`; `journal_tests.rs:744-768`; `tenant_provisioning.rs:677-695`.

**Boundary:** this is journal ownership, not D2 resource retirement. No proof of a real paused old resource effect losing after takeover was supplied or inferred. The source correctly states that limitation at `journal.rs:7-8`.

### 2. Events, crashes, ordering and bounds

- **Unindexed payloads are not events.** `suffix_log` enumerates only the committed journal references; there is no payload-list discovery path. Every indexed object must exist, hash exactly to its reference, decode strictly, match index sequence/parent and operation/target/T identity, and have a nondecreasing owner fence no greater than the journal's. Evidence: `journal.rs:389-438`; corrupt/missing/index tests at `journal_tests.rs:637-687`.
- **Payload-before-index crash:** create-only payload storage can leave an orphan, but the journal is unchanged and reads do not surface it. Retrying an unchanged position uses the same content-addressed object and exact payload readback. Existing before/after payload-write and orphan fixtures passed: `journal_tests.rs:407-428,691-732`.
- **Index-before-readback crash/failure:** the CAS atomically commits the new reference; an error does not undo it. Immediate identical retry resolves the last indexed reference without another event. Besides the original ambiguous-`Put` case, supplementary `review_index_readback_failure_retries_without_gap_or_duplicate` injected a successful index write followed by a failed journal read. On restored code it recovered exactly sequence 1 and one event.
- **Concurrent append ordering:** CAS retry rebuilds position and parent from the newly committed chain. Supplementary `review_concurrent_appends_keep_one_parent_chain` concurrently appended two distinct events under the same owner; it passed with sequences 1 and 2 and the second parent equal to the first digest. There is no demonstrated sequence gap, duplicate sequence or committed fork. Concurrent observations are ordered by successful CAS, not by their callers' wall-clock start times. This is not exhaustive schedule exploration.
- **Logical duplicate caveat:** F1 is the observed exception to a stronger exactly-once interpretation. A, B, retry-A remains a valid chain but contains repeated logical A.
- **All four requested limits are enforced in the current code:** valid text is measured in bytes; every bounded reference/reason/round/dependency vector is checked; encode/decode enforce 64 KiB; append/read enforce 256 events. No slicing or truncation occurs. Event validity/size and event-count checks precede payload creation, and existing invalid/oversize/capacity fixtures assert unchanged journal and object names. Literal-boundary supplements passed restored code. F2 documents the missing committed tests.
- **Not all errors imply zero object writes:** persistence/CAS errors can intentionally leave immutable orphan payloads. Also, the additional 1 MiB whole-journal preflight is currently called after payload creation (`journal.rs:350-362`), so a failure of that additional bound is not an all-or-nothing object-store operation. This does not make an orphan an event. I did not runtime-construct a near-1-MiB valid prefix journal.

Pending uses independent owned-string categories and strict nested DTOs; `Unknown`, case variants, unknown fields and empty/invalid required structures refuse. The restart test constructs a fresh `Operations` over the same store and reads exact Pending content/references; it is an in-memory object-store persistence fixture, not a process/disk-durability experiment. Evidence: `contract.rs:74-107,353-365`; `contract_tests.rs:74-88`; `journal_tests.rs:396-406`.

### 3. Cancellation, exactly against the evidence's decisions

Current code permits these nine recording-only variants under captured cancellation: `LandedBound`, `HandoffConfirmed`, `ClaimObserved`, `FirstHeadObserved`, `AdmissionConfirmed`, `RouteObserved`, `ReaderClosed`, `RoundClosed`, `PendingClassification`.

It refuses `ReaderPlanPrepared`, `QuarantineCommitted`, `CompletionResolved`, `SealPrepared`, `suffix_holds` and close. This matches the evidence's stated fail-closed classification exactly (`contract.rs:324-333`; `journal.rs:102-110,288-310,445`).

The grant's bit comes from the actual final slot read, not the caller or an earlier value (`journal.rs:277`). The supplementary during-claim cancellation race passed on restored code. Acting methods do **not** themselves reread a newly changed control slot after the grant; their signature has no `Objects`. That is consistent with the published captured-bit contract, but must not be mistaken for D2's live resource-side cancellation/ownership gate.

### 4. Close and custody

Current close refuses uncertain prefix actions, wrong/stale ownership, captured cancellation and an already closed journal. It validates digest syntax, verifies the existing event chain, CASes `closed` plus completion digest, then requires exact closed/attempt/fence/digest readback. Existing uncertain-action, second-close, post-close append/claim and old-owner tests passed; the supplementary mismatched-readback test also passed restored code. Evidence: `journal.rs:440-485`; `journal_tests.rs:527-552,744-785`.

An unknown applied close can leave a closed journal while returning an error; a second close deliberately refuses rather than acting as an idempotent terminal-recovery API. Future E6 must recover from the frozen journal/terminal evidence, not reopen it or assume an error means no write.

Neither close nor Pending invokes control-slot, guard or reservation release. `ResolvedSuffixCompletion` remains opaque with no production constructor; its test-only digest constructor is not authentic completion qualification (`src/server/failover_suffix.rs:57-75`). Binding a resolved manifest to the operation, resolving its resources afresh and terminal sealing/release remain E5/E6 duties. I did not certify those absent integration paths.

### 5. Byte compatibility

The original fields keep their canonical bytes for the executed golden, and unset optional fields are omitted, not encoded as null. The exact 193-byte fixture above was compared as raw bytes in Rust. Current serialization is correct; F3 demonstrates that the committed compatibility test is weaker than the requested property.

## Actually executed checks and results

Windows Rust/Cargo 1.99.1; isolated `CARGO_HOME`, `CARGO_TARGET_DIR`, `TEMP` and `TMP`; two build jobs and `CARGO_PROFILE_DEV_DEBUG=0`. Cached registry index/crate archives were copied into the private Cargo home after the first offline command failed because `base64` was unavailable there. No shared configuration was changed and no network dependency install was needed.

| Executed check | Observed result and scope |
|---|---|
| Commit/status/source-equality checks and requested diff | Correct E1/base pair; initially clean checkout; HEAD source equality established |
| `cargo fmt --all -- --check` | Passed on checkout source; read-only formatting check |
| `git diff --check` | Passed for existing tracked changes at initial inspection |
| `cargo test --locked --offline --features server --lib -- server::tenant_provisioning server::failover` on archived E1 | **945 passed**, zero failed |
| Existing contract module plus its two original tests in a minimal external harness | 2 passed; fixture/module-only, not a repository build |
| Three isolated contract-bound mutants in that harness | Each survived its two tests; later confirmed individually in the full 945-test selectors |
| Nine independent source mutants, full original selectors | Every original test passed for every mutant; details below |
| Reviewer property/fault tests with all production mutations restored | **11 passed, 1 failed**; the single failure is F1, not a mutant artifact |
| Strict Clippy on restored source, `cargo clippy --locked --offline --features server --lib --tests -- -D warnings` | Passed, including a fresh clean-package confirmation |
| Clean-package `cargo test --locked --offline --features server --lib` | **3339 passed, zero failed, 10 existing ignored** |
| Clean-package targeted selectors | **945 passed, zero failed** |
| Restored-source provenance | SHA-256 equality with checkout verified for all six reviewed files |

### Mutation evidence

Every listed mutant was changed alone in the external source copy. No compiler error counted as a kill. The original suite was selected using the requested two filters; once reviewer tests existed, `--skip review_` excluded them from survivor measurements.

| Mutant | Original-suite result | Reviewer negative control |
|---|---|---|
| Remove ambiguous-claim generation equality | 945 passed | New generation test failed on mutant |
| Reorder original `schema`/`phase_two_id` fields | Original 945 passed; 946 total with one unrelated reviewer test | Exact-byte test failed on mutant |
| Treat `RouteObserved` as acting rather than settling | Original 945 passed; 947 total with two unrelated reviewer tests | Cancelled-route test failed on mutant |
| Capture initial, not final, slot cancellation bit | 945 passed | During-claim cancellation race failed on mutant |
| Remove exact completion-digest readback comparison | 945 passed | Close readback mismatch test failed on mutant |
| Allow 2049-byte text | 945 passed | Literal 2048/2049 test failed on mutant |
| Allow 129 references | 945 passed | Literal 128/129 test failed on mutant |
| Allow 65537-byte event | 945 passed | Literal 65536/65537 test failed on mutant |
| Allow 257 events | 945 passed | Literal 256/257 no-write test failed on mutant |

All nine negative-control tests passed once production code was restored. Two additional passing reviewer tests exercised concurrent append chain integrity and index-CAS/readback failure recovery. The twelfth reviewer test is F1 and fails on unchanged E1.

I did **not** independently repeat the implementer's ten named E1-M1 through E1-M10 campaign. The evidence's historical claim that those particular mutants died (`dd009-e1-suffix-journal.md:117-136`) is neither disproved nor independently verified by the distinct surviving mutants above.

### Build-artifact caveat

After copying original test files back into the external source copy, a first full-library invocation reused a stale reviewer-test executable: it reported 3350 passed, one failed reviewer retry test and 10 ignored, despite hashes confirming restored source. This is **not** counted as a pristine-source regression or pristine validation. Copy-preserved timestamps were insufficient to invalidate Cargo's prior test artifact. `cargo clean --package vlite` was then run against the private target directory before a fresh full-library/targeted/Clippy sequence. That clean sequence passed: 3339 library tests, 945 targeted tests and strict Clippy. All six reviewed files were byte-identical to checkout sources at the final provenance check.

## Uncertainties, exclusions and recommendation

- This review tests Rust logic with the repository's fake object store, including a real prefix-to-T fixture, fault injection and selected thread interleavings. It does not establish Azure Blob durability/consistency, filesystem crash durability, real multi-process fencing, resource-version retirement or cryptographic collision resistance.
- No production suffix ports or caller exist here; `src/server/failover_suffix/driver.rs:1-4` remains a declaration-only stub. No S2/S3/K3/S6 authentic aggregate completion, E6 seal/release, Azurite campaign, Linux handle/volume isolation, S7/S8 qualification, UI tour or CLI integration campaign was run. Those are not E1 journal-unit passes inherited from this report.
- No requested E1 source-formatting/build/test command remained blocked. The default library runner left 10 existing tests ignored: local timing/component/construction and durable-write benchmarks, the MEAS-003 probe, the Azurite object-boundary test, a subprocess helper and three MEAS-006 measurements/document jobs. Their opt-in environments were not provisioned. The subprocess helper can also be exercised indirectly by its parent test; it was not directly enabled with `--ignored`.
- Before accepting E1's stronger safety-evidence claims, land the missing negative controls and decide F1's retry contract explicitly. The current ownership, captured cancellation, indexed chain verification, bound enforcement and close checks are substantially correct on inspected/executed paths; the demonstrated test survivors show why that conclusion should not be inferred solely from the implementer's existing green suite.
