# S2 owner review of lane V round 2 (f85b9fd9): ACCEPT, landing as PARTIAL

The review covered pool result 2b346393, whose `src` tree is identical to f85b9fd9's. The code is safe: every path fails closed, and `assess` never returns Committed.

## V2-1 (Medium; liveness of the decision-34 minimum, reproduced): RESOLVED BY DECISION 39

**The defect**
- `ClassificationAdapter::sealed()` called `custody.check(inputs.lifecycle)`, and then `SealOwnership` re-checked the same lifecycle before `seal()`.
- Amendment 3 says `check` "accepts exactly a lifecycle that `expected_lifecycle` returned in this invocation, field for field". `expected_lifecycle` needs a `VolumeRoundRef`, but rounds only exist after the seal.
- So no conforming custody can accept the constructor's lifecycle. `rounds()`, and `assess` through `sealed()`, stay Pending, and the known-member projection never appears.
- V's `LiveCustody` double ignores the round, so its tests missed this.

**The repro.** `pool-briefs/dd009-e7-v2-1-repro-test.rs` uses a custody that accepts only lifecycles its `expected_lifecycle` returned:
- the amendment-3 custody gives `Changed`, refused before the seal;
- V's double gives `Missing ... (membership unwired)`.

**Resolution: decision 39.** `SuffixCustody: RecordOwnership + MembershipOwnership`.
- V passes the custody as the seal's ownership.
- V compares the seal facts with the identity.
- V drops the pre-round `check(inputs.lifecycle)`.

## V2-2 (Low; mutation gap): FIX IN ROUND 3

- **The gap.** In `records.rs::immutable`, the production custody check is `#[cfg(not(test))]`, and tests compile a separate `#[cfg(test)] if !self.legacy_fixture` twin. By construction, no lib test can observe the production line being deleted.
- **The fix.** Use `check_installed`'s pattern: a `#[cfg(test)] if self.legacy_fixture { skip }` early exit, then one shared `self.ownership.check(lifecycle)?`.
- **The result.** `custody_loss_after_payload_prevents_the_next_effect` then kills the deletion.

## Integration notes for item 8 and P1 (not V defects; keep them true)

- **(a)** `SealOwnership::check` required `*seal == self.seal`, including `sealed_unix_ms`. P1 therefore calls `ownership.check` with the *caller's* seal, never the stored one; otherwise a resumed invocation with a new timestamp would make the idempotent re-seal `Changed` forever. (P1 conforms: `membership.rs` ~420-461.)
- **(b)** S6 `validate` requires exact `Context` equality, including the capacity measurement. A capacity-profile change between E's starts makes the round `Invalid` rather than `Missing`, which is still Pending. This is a producer-4 residual.
- **(c)** E5's `validate_rounds` refuses an empty roster and more than 128 volumes, and V mirrors the empty-roster refusal. So an epoch whose starts all refused before registering, or a crash loop over more than 128 replicas, stays Pending. This is a residual.
- **(d)** `assess` re-seals and re-walks the sealed chain for every round: at most 4096 GETs and 128 rounds, bounded but heavy. Cache it per invocation later.
- **(e)** Nits:
  - `emulator_http_date` duplicates `cloud_backup::azure::rfc1123`, which is private and outside V's scope;
  - the doc's "first-member sequence order" is implemented but not asserted, because the test sorts both sides.

## What held

- **The seal:**
  - the seal is E: `membership.epoch()+1 == successor`;
  - every identity field is compared with the lifecycle;
  - the post-seal readback allows only same-operation idempotence (fence and L no higher).
- **`rounds`:**
  - one round per volume, in seq order;
  - the native head ETag is unchanged (`roster_revision`), and the tip is `inventory_revision`.
- **The roster** is schema 2, sealed and complete, with the operation taken from the seal.
- **Members:** every member is an honest Pending that names producer 4.
- **V-3 and V-4:**
  - V-3 is on `PendingReason.subject`;
  - V-4 uses `read_exact` with full-record equality.
- **D2 (`azurite_old_owner_append_rejected_at_actual_store_request`)** passes on Azurite 3.35.0 (3/3) and 3.38.0 (1/0). It killed a real-backend mutant equivalent to VM2.
