# DD-009 E7 lane B round 3: amendment 2 evidence read, fixed C4 vectors, positive composition, executed mutants

**Read first:**
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md` § "Round 2". It is your predecessor's report: what it implemented, its blockers and the NOT RUN mutant table.
- `pool-briefs/dd009-e7-lane-b2-checklist.md`: S5's owner-review checklist.
- `pool-briefs/dd009-decision-36-a2.md`: decision 36, amendment 2.
- `pool-briefs/dd009-decision-40a.md`: decision 40, amendment 1. It fixes the plan your positive composition hands WP-B1 (section 3).

This round closes round 2's blockers. Do not redesign what round 2 already satisfied.

## 1. Amendment 2: production evidence read (blocker 1)

- Replace the explicit non-test Pending in `Evidence::read` with a real read through the `invocation.evidence()` pair. Use ONE bounded unconditional `get(name, max)` and accept the artifact only if all of these hold:
  - the returned ETag equals the ArtifactRef's `retention_revision` exactly, byte for byte;
  - SHA-256 of the returned bytes == `raw_sha256`;
  - `len == byte_length`;
  - the name resolves beneath the connected evidence prefix.
- Any mismatch is Changed, which maps to Pending, never Refused.
  - An oversize object is Pending.
  - A transport failure maps through the existing status mapping.
- Do not add a conditional-request API, and do not claim that `If-Match` was sent. The doc must say "GET plus exact returned-ETag equality (amendment 2)".
- Never compare `retention_revision` with a product ETag.
- The test fakes must return a real ETag, so the same code path runs in tests and production.
- Tests:
  - an ETag mismatch, a hash mismatch, a length mismatch, an oversize object and a name outside the prefix are each Pending;
  - an exact match is accepted.

## 2. Fixed C4 vectors (blocker 2)

`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/` at this base is the CI child's fixed set (7a1fced6).

**What changed in the set:**
- `foundation.json`'s ledger is now exact JSONL: 13 records, 9685 bytes, `ledger_records` 13.
- `live.json`'s ledger byte-extends it: 15 lines, 10127 bytes, `ledger_records` 15.
- `objects.json` holds 76 objects.

**Pinned digests:**
- the foundation.json file `43cd8543…`;
- the foundation digest `fa8e0d34…`;
- live.json `8d39dba2…`;
- the live digest `df48a1d3…`;
- objects.json `327b826f…`.

`binding.json`, `bypass.json` and their digests are unchanged.

**Requirements:**
- `include_bytes!` the fixed files.
- Delete the in-memory ledger repair and every recomputed or republished reference that depended on it.
- The positive preflight must now pass on the vector bytes exactly as published. Assert the five digests above (full values from the files).
- The ledger rule (`verify_ledger_prefix` and the record count) must accept these vectors, and still refuse:
  - a non-JSONL ledger;
  - a count mismatch;
  - a live ledger that does not start with the foundation's exact bytes.

## 3. Positive composition (blocker 3)

- Add one positive end-to-end authorizer test. It composes:
  - B's `no_readers_authorizer(campaign)`;
  - WP-B1's chain verifier;
  - suffix C4 on the fixed vectors;
  - the reservation resolver over a fixture-retained product Transfer, i.e. a reservation in the operations pair at `{ops.prefix}/failover/` + `reservation_name(..)` whose operation, attempt, fence and reservation match the vector stage;
  - WP-B3 reload;
  - the final custody comparison.
  It must reach `VerifiedNoReaders`.
- **The plan you hand the authorizer is fixed by decision 40, amendment 1** (`pool-briefs/dd009-decision-40a.md`). It is WP-B1's approved-empty inventory, with these fields:

  | Field | Value |
  |---|---|
  | `binding` | from the K1 `VerifiedEnrollment` (epoch, writer, nonce, binding generation) |
  | authority | `NoReadersAuthorization(<WP-B1's final authorization ref>)` |
  | `inventory.configuration_sha256` | WP-B1's approval digest (`proof.configuration_sha256`) |
  | `desired` | 0 |
  | `old`, `successors`, `current`, `replacement`, `inflight`, `restores`, `writer_roots` | empty |
  | `route.readers` | empty |
  | `route.binding_generation` | the target's memory binding generation |

  WP-B1's own test `absent_plan` (`seed/no_readers_authorization_tests.rs`) shows this shape. Never build K3's round-3 plan (base in `current`, head in `replacement`); WP-B1 refuses it by design.
- **Add one pinned negative.** Run the same composition once with a non-empty `current` and once with a non-empty `replacement`. Each must be refused with WP-B1's `Code::Configuration`, through B's authorizer. Do not relax WP-B1 or B to make any plan pass.
- If the vectors' synthetic stage cannot be matched by any honest fixture:
  - record the exact field and reason;
  - keep the test as a positive composition over a fixture packet built by the test's own builder, with its digests computed by the test;
  - state both facts in the doc.
  Never mark the published vectors as accepted when they were not.

## Known red at this base (coordinator-observed)

The base compiles. `tenant_provisioning::no_reader` gives 22 passed and 3 failed:
- `c4_v1_vectors_pin_every_published_digest` pins the superseded vector digests. Update it to the fixed vectors.
- `c4_v1_vectors_verify_all_retained_packets_and_seed_preflight_end_to_end` asserts that the old invalid ledger is Pending. Make it assert acceptance of the published bytes (item 2).
- `incomplete_c4_is_never_an_inventory_authority` removes the live packet and asserts `Err(Pending { .. })`. That no longer holds on this base. **This is a safety test: do not weaken it.**
  - A missing, unreadable or incomplete evidence object must be Pending, never Refused and never success.
  - Find out why `verify` no longer returns Pending. The likely cause is that the in-memory ledger repair conflicts with the fixed vectors, so a refusal fires before the missing live object is read.
  - Fix the cause, not the assertion. Record the root cause in the doc. If production code mis-classifies a missing object, that is a real bug: fix it and add a killing mutant.

## 4. Checklist closure

Re-check S5's six items against your final code. Cite file:line for each in the doc. Item 1 in particular:
- the AB3 record carries the stage (operation, attempt, fence, reservation), the binding digest and the live ref;
- a same-grant re-verification adopts it after an exact readback;
- a different stage **or binding** under the same `invocation_id` refuses.

## 5. Mutants: execute all of them

External scratch is explicitly authorized: use one external copy and one external `CARGO_TARGET_DIR`, outside the checkout. Restore and hash-check after each mutant; the checkout must stay clean except for your scoped edits.
- **Selector:** `cargo test --locked --features server --lib -- tenant_provisioning::no_reader`. If a mutant survives, also run it with `--features "server ha-fault-barriers"`.
- **Mutants:**
  - B1 through B10;
  - the integration rows of round 2's table:
    - invocation not journaled;
    - trusted binding comparison removed;
    - ledger prefix check removed;
    - authorizer caches earlier proof;
    - seed authorization SHA-256 comparison removed;
    - Changed mapped to Unavailable;
  - BA1 through BA8;
  - BS1 through BS4;
  - new for this round:
    - BE1: the returned-ETag check is dropped;
    - BE2: the ETag is compared with a product ETag;
    - BE3: the length check is dropped;
    - BV1: the ledger prefix rule accepts a rewritten live ledger.
- **Record** for each: the exact edit, whether it compiled, the counts, and the killing test with its first assertion. Survivors need a reason, or a new killing test.
- **Red first:** show the red for items 1 to 3 on this base before your fix: the failing assertions.

## Scope (literal)

- `src/server/tenant_provisioning/no_reader_sources.rs`;
- `src/server/tenant_provisioning/no_reader_sources_tests.rs`;
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md`: append "Round 3".

No other file. Do not modify the vector files.

## Checks

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`;
- the lane selector, under both `server` and `server ha-fault-barriers`;
- the full `--features server --lib`;
- `python tests/api_reference.py`.

Anything not run is NOT RUN. Gates stay NOT PASSED.
