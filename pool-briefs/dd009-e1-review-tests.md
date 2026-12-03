# DD-009 E1 review F2-F6: regression tests for surviving mutants (pool brief)

Tests-only work on VLite at this brief's base (batch 30). Read `pool-briefs/e1-review-report.md`, sections F2-F6.
That independent review of slice E1 (the suffix claim and event journal in `src/server/failover_suffix/`) found five
test gaps: production behaviour is correct, but these mutants survive the whole suite. Your job is to add regression
tests that kill every listed mutant, without changing any product code.

The report's line numbers predate later commits. Locate the code by symbol: `contract.rs` (`MAX_TEXT`,
`MAX_REFERENCES`, `MAX_EVENT_BYTES`, `MAX_EVENTS`, `SuffixEvent::settling`), and in `journal.rs` the claim's ambiguity
branch (`journal.generation == generation`), the claim's slot reads and cancellation capture, and close's
`completion_digest` readback.

## Exclusive write scope

- `src/server/failover_suffix/e1_review_tests.rs` (NEW): all new tests.
- `src/server/failover_suffix/journal_tests.rs`: ONLY append, at the very end of the file, these two lines and nothing
  else:
  ```rust
  #[path = "e1_review_tests.rs"]
  mod e1_review;
  ```
  (A `#[path]` inside this file resolves relative to `src/server/failover_suffix/`.)
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e1-review-tests.md` (NEW): your evidence.

Don't touch `contract.rs`, `journal.rs` or any other file. Reuse the existing test helpers (the fake stores and fault
hooks already used in `journal_tests.rs`, e.g. `Memory::fault`) through `super::` paths. If a test needs a helper
that is private elsewhere, write a local one in your new file. If a test can only be written with a product change,
stop and record it under "Needed outside scope".

## Required tests (each passes on the current code)

- **F2: literal bounds.** Accept/reject pairs at the literal values, one limit varied at a time, using literals rather
  than the constants:
  - a 2048-byte subject is accepted and a 2049-byte one rejected; use a multi-byte UTF-8 case so bytes are counted,
    not characters;
  - 128/129 references;
  - 65536/65537 encoded event bytes;
  - 256/257 events.
  Cover encode/decode, and check that the journal writes nothing on a rejected append.
- **F3: byte-exact compatibility.**
  - The report's 193-byte E0 golden decodes and re-encodes byte-for-byte, with SHA-256
    `bfab26636c55620d63373a8b95a5c5764e53242951e8f5b34e55aa7fb5c3138e`.
  - Add the exact expected bytes when each optional field is first set.
- **F4:** `review_ambiguous_retry_requires_exact_resulting_generation`: read P, claim A, commit one event, retry the
  claim with A and P, expect `actuator_fence_stale`.
- **F5:**
  - `review_claim_captures_cancellation_at_readback`: cancellation set inside the claim's journal-Put hook; the grant
    is cancelled and `suffix_holds` refuses.
  - `review_cancelled_route_observation_remains_appendable`.
  - Every one of the nine permitted settling variants is appendable under cancellation, and every excluded acting
    variant is refused (see dd009-e1-suffix-journal.md "decisions").
- **F6:** close refuses when, after the close CAS, the readback carries the same owner and fence but a different
  digest, no digest, or is unreadable.

## Mutants (each in a copy OUTSIDE the checkout, one at a time; killed by a named failing test, not a compile error)

- F2: `MAX_TEXT` 2048→2049 and 2048→2047, `MAX_REFERENCES` 128→129 and →127, `MAX_EVENT_BYTES` 65536→65537 and →65535,
  `MAX_EVENTS` 256→257 and →255. That is 8 mutants.
- F3: move the persisted `schema` field to after `phase_two_id`.
- F4: delete `&& journal.generation == generation`.
- F5a: capture cancellation from the initial slot read instead of the final readback.
- F5b: add `RouteObserved` to the excluded (acting) variants.
- F6: delete the final read-back `completion_digest` comparison.

That is 13 mutants. Report each in a table: mutation, the killing test, and the observed `test result` line.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::failover_suffix`
- `cargo test --locked --features server --lib`

Record the exact counts in the evidence doc, and report honestly anything not run. Do not commit, push or switch
branches.
