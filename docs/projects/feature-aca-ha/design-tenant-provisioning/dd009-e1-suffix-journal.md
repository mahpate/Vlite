# DD-009 E1: suffix-only ownership and durable event journal

E1 implements the E0 signatures without production callers, port constructors,
dependencies, generic ownership bypasses, commits, pushes or branch changes.
The transfer fixture drives the real prefix to T and obtains every landed proof
from `transfer::landed`; no test fabricates a `TransferLanded`.

## Contract and persistence

`SuffixPredecessor` is opaque and neither serializable nor deserializable.
It binds the operation, attempt, fence and journal generation observed by the
resumer. Claim checks the persisted intent, typed landed operation and L, and
the current exact Transfer slot/request at L. An unrouted headless T refuses,
including under cancellation. The fenced CAS increments the fence once and
preserves an existing suffix state exactly. A loser never refreshes its
predecessor. An ambiguous claim retries the same attempt and predecessor;
only the exact immediately resulting attempt/fence/journal generation resolves
that acknowledgement. High-water raise, journal readback, slot recheck and
high-water readback precede the returned grant.

The four original `SuffixState` fields retain their encoding. The optional
`events` and `completion_digest` fields are omitted until set. Immutable payloads
live at `operations/{operation}/suffix-events/{sha256}.json` below the existing
operations prefix. Schema `vlite.transfer-suffix.event.v1` binds the full
identity, variant, sequence and predecessor digest. Only references indexed by
the operation journal CAS are events. Reads verify the entire committed chain,
including exact payload hashes, indexes, parents, sequences, operation/target/T
bindings and nondecreasing owner fences. Orphans remain unindexed evidence.

Payloads are limited to 64 KiB, histories to 256 events, each reference/reason/
round vector to 128 entries, and text to 2048 bytes (attempts to 128).
The operation journal retains its existing 1 MiB bound. Bounds refuse rather
than truncate. Identical last-event retries resolve the existing reference;
unknown index writes report an error until a retry resolves committed history.
Both payload and indexed journal are read back before append succeeds.

Pending has its own owned-string decoder; only `Missing`, `Unreadable`,
`Invalid`, `Changed`, `Persistence` and `Capacity` decode. It retains closed
volume/roster/inventory revisions, dependency/evidence references, unresolved
actions and a checkpoint. It neither serializes nor deserializes S6 `Unknown`.
The DTOs and digest references are evidence locators, not verified resource
capabilities or proof of current admission.

Close requires suffix ownership, no uncertain prefix action and a valid digest
from the opaque resolved completion. It CASes closed plus the completion digest,
then reads that exact owner/closed/digest back. A second close refuses; historical
event reads remain available after close. Neither close nor Pending releases
the slot, guard or reservation.

## Decisions for S5

- `suffix_holds` is an acting admission check and refuses captured cancellation.
  Internal ownership checks for append distinguish settling from acting.
- Recording `LandedBound`, `HandoffConfirmed`, `ClaimObserved`,
  `FirstHeadObserved`, `AdmissionConfirmed`, `RouteObserved`, `ReaderClosed`,
  `RoundClosed` and `PendingClassification` is settling existing evidence only;
  it never dispatches the named effect. These records remain appendable under
  cancellation.
- Conservatively, `ReaderPlanPrepared`, `QuarantineCommitted`,
  `CompletionResolved`, `SealPrepared` and close are acting/progress paths and
  refuse cancellation, even when a caller describes historical evidence.
- The cancellation bit in the grant is the current slot bit read back during
  claim, never a cleared or caller-provided bit. D2 still requires the effect
  adapter's fresh slot/ownership/resource read and final owner check. This
  journal does not retire resource versions or authorize ARM, startup, routing,
  pin release or S6 ledger effects.
- No published method parameters changed. Added
  `SuffixOwned::fence_generation() -> u64` exposes only the identity counter,
  not a generic `Fence`. Added `ResolvedSuffixCompletion::digest() -> &str`
  and a test-only constructor. E5 must compute the private digest from its
  freshly resolved completion manifest; E1 adds no production constructor.
- Completion schema is `vlite.transfer-suffix.completion.v1`; native revisions
  remain strings. Completion validates nonempty unique volume coverage and
  equal round/receipt counts; authentic per-volume resolution belongs to E5.

## Observed red and green evidence

The E0 stubs expose no callable E1 methods or contract types. A compilable
refusal-only E1 scaffold was therefore used for behavioral red runs, not a
claimed behavioral run against untouched E0. Initial fixture compilation
errors were corrected and are not counted as red evidence.

The contract red run failed both tests: valid Pending encoding returned
`"suffix contract is not implemented"`, and a valid sequence/parent encoding
was refused. The combined scaffold red run had 8 behavioral failures and 11
passes: the two contract tests and the six claim-dependent required groups
failed; the four-field compatibility test already passed. Those six failures
were at the unimplemented predecessor prerequisite, not independently isolated
claim/append/cancel/close regressions. Mutation runs supply the isolated
behavioral negative controls below.

The implemented focused run passed 14 tests. Required provisioning/failover
selectors passed 945 tests (E0 baseline 931 plus 14 E1 tests).

| Requirement | Test | Mutant | Observed result |
|---|---|---|---|
| One concurrent winner, loser cannot steal | `two_concurrent_resumers_have_one_acting_winner` | E1-M1 | Green; killed |
| Exact predecessor fence | `expected_fence_is_compared_even_when_owner_and_generation_match` | E1-M2 | Green; killed |
| Ambiguous claim, mark and readback before grant | `unknown_claim_retries_same_attempt_and_finishes_high_water_readback` | E1-M3 | Green; both high-water and readback mutants killed |
| Exact kind/slot/L/landed proof and immutable re-claim | `suffix_claim_requires_exact_landed_transfer` | E1-M6, E1-M7 | Green; both killed |
| Durable Pending, exact indexed custody | `pending_classification_survives_restart_and_holds_exact_custody` | E1-M4 | Green; killed |
| Orphan is not an event; ambiguous index retries once | `unindexed_payload_is_not_an_event_and_ambiguous_index_retries_once` | E1-M5 | Green; killed |
| Strict Pending categories, no truncation or writes on refusal | `pending_invalid_and_capacity_refusals_do_not_write_payloads`, contract tests | E1-M8 | Green; killed by journal no-write assertion |
| Cancellation claims and settles, never acts | `cancelled_suffix_settles_but_never_acts` | E1-M9 | Green; killed |
| Closed digest, no further close/event/claim | `closed_suffix_refuses_further_events_and_claims` | E1-M10 | Green; killed |
| Verify all indexes, digests, sequences, parents and missing payloads | `indexed_events_verify_digests_sequence_parents_and_missing_payloads` | Additional negative cases | Green |
| No close with unknown action | `uncertain_prefix_action_prevents_suffix_close` | Additional negative case | Green |
| E0 four-field bytes still read | `pre_e0_four_field_suffix_state_still_reads` | Compatibility | Green, including fresh journal read |

| Required check | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed |
| `cargo test --locked --features server --lib -- server::tenant_provisioning server::failover` | 945 passed, 0 failed |
| `cargo test --locked --features server --lib` | 3339 passed, 0 failed, 10 existing ignored tests |

All ten requested mutant IDs were killed in an external source copy, one at a
time, with 11 compiled executions (M3 separately omitted the high-water raise
and the journal readback). Every execution ran the combined 945-test
provisioning/failover selectors; no compilation failure counted as a kill.
M5 explicitly discovered unindexed payloads through listing; M8 truncated
oversize serialized bytes. Both were rejected by behavioral assertions.
The mutable sources were restored after the campaign.

Build outputs and mutation copies are outside the checkout in the task's
session artifact directory. Reusing the private target directory across the
two source roots initially reused the last mutant test executable for a
post-campaign check: 944 passed and the closed-suffix test killed M10 again.
The collected sources still contained both closed checks. `cargo clean
--package vlite` forced a fresh pristine package build before final validation;
that stale executable run is not reported as a pristine-source regression.
The clean rebuilt sources passed formatting, strict Clippy, all 945 targeted
tests and the full library (3339 passed, 10 ignored). No required command was
skipped. Final test extensions also exercise an ambiguous winner's competitor,
valid JSON padded beyond the byte limit, and a complete 256-event capacity
boundary without truncation. The isolated mutation copy and archive were
removed; per-mutant logs and summaries remain in session artifacts.
No result from another worker or a historical branch is treated as E1 validation.

## Requests to S5

No forbidden-file edit was needed. E2/E5/E6 must retain their resource-side
fencing, fresh cancellation/slot checks, authentic receipt resolution and
completion-manifest binding before any production integration. In particular,
the journal grant is not the resource-retirement protocol. E5 must populate
the newly private completion digest from the exact resolved manifest, and E6
must read `completion_digest` from the closed suffix before sealing/releasing.
Any retained uncertain prefix action needs an explicit typed settlement path
before close; E1 deliberately does not clear it from a caller's event strings,
and generic settlement continues to refuse suffix-only operations.
Production remains gated by D9.
