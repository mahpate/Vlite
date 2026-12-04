# DD-009 E7 lane S, round 2: S2's owner review (S-1, S-2) and the `ClaimHistory` seam

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Then read `pool-briefs/dd009-e7-s-r1-review.md`, S2's owner review of round 1, which is binding.

Your base is lane S round 1, merged with the current HA line. It contains:
- `src/server/failover_suffix/startup_adapter.rs` and `startup_adapter_tests.rs`;
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-s.md`, with round 1's section;
- S2's C2c history reader, `src/server/writer_authority/image/history.rs`, which is read-only for you.

Item 0 froze only `pub(super) struct StartupAdapter` and its `impl StartupPort`, so S's constructor and private inputs are yours.

## Implement, in S's files only

1. **S-1 (High).**
   - Remove the `record.claimed_unix_ms == Some(receipt.claimed_unix_ms)` comparison. `claimed_unix_ms` is an audit timestamp, and no decision reads it (PRD OD-002 item 4).
   - The claim stays bound by:
     - the epoch;
     - the full writer;
     - the claim revision while Recovering;
     - the exact receipt bytes and ETag, read twice around the authority.
   - The fixture must stamp the receipt later than the claim, as production does: at least 1 ms later, and in one test much later. Every round 1 test must pass on that fixture.
2. **S-2 (Medium): store identity, never credentials.**
   - Replace the whole-`Target` comparison `attempt.target != self.target` with a comparison of the fields that **name the store**: the endpoint, account, container, coordination container and prefix. Check `cloud_backup::Target` for the exact field names.
   - Never compare a field that **authenticates**: the auth mode, client ID, or any key or token material.
   - In the lane doc, list every `Target` field and classify it as identity or credential. Treat an ambiguous field as identity (fail closed), and record that choice.
   - This matches item-0 amendment 2's `TrustedStoreScope {resolver_id, endpoint, account, container, prefix}`, which has no credentials.
3. **The `ClaimHistory` seam (S2's proposal, adopted).**
   - Replace the `history_epoch: PathBuf` input with:

     ```rust
     pub(super) trait ClaimHistory: Send + Sync {
         fn registered(&self, nonce: &str) -> Evidence<history::Registered>;
     }
     ```

     Use the suffix contract's existing `Evidence`, or the closest existing Pending-carrying result type; if you use another type, record why. Use the registration type the C2c reader actually exposes.
   - Its first implementation, `LocalClaimHistory { history_epoch: PathBuf }`, wraps today's `history::read` and nonce lookup with **exactly** round 1's semantics. In particular, a present claim request is corroboration only, never proof that the CAS was sent.
   - `StartupAdapter::new` takes `Arc<dyn ClaimHistory>`. Port every round 1 test to `LocalClaimHistory`.
   - Add tests with a fake `ClaimHistory`:
     - Missing gives `Pending(Missing)`;
     - another nonce's registration gives `Pending(Invalid)`;
     - an unreadable history is Pending, never fencing;
     - S's decision depends only on the trait's result.
   - Producer 1's central member record (S2's follow-up) will add the central implementation later. Nothing else in S may assume a local path.

## Must not

- Edit `history.rs`, any S2 file, lane A's files or any other lane's files.
- Construct the adapter in production: that is item 8's job.
- Add a dependency.

## Tests and mutants

- **Red first.** S2's reproduction must be red against round 1's code: stamp the receipt 1 ms after the claim, and expect 3 failures (`canonical_s2_claim_succeeds_without_a_first_head`, `changed_claim_etag_is_pending_even_when_bytes_are_identical`, `later_authority_head_movement_does_not_require_ts_old_etag_or_revision`). Then go green.
- **S-2 tests:**
  - an attempt target that differs from the adapter's **only** in auth mode, or **only** in client ID, is observed;
  - one that differs in any single identity field is not, and stays Pending with the category S uses for a target mismatch.
- **Mutants,** each killed behaviourally:
  - SR1: the `claimed_unix_ms` comparison restored;
  - SR2: the whole-`Target` comparison restored;
  - SR3: the prefix dropped from the identity comparison;
  - SR4: the coordination container dropped from the identity comparison;
  - SR5: `LocalClaimHistory` ignores the nonce and returns the first registration.
- Re-run round 1's S1-S5 against the final code, and record the results.

## Doc

Append "Round 2: owner review and the ClaimHistory seam" to `dd009-e7-s.md`. Cover:
- S-1 and S-2 as fixed;
- the `Target` field classification;
- the seam;
- red and green evidence and the mutant table;
- the residual: **on ACA, S stays `Pending(Missing "attempt history")` until producer 1's central `ClaimHistory` implementation lands (S2)**, because the suffix runs inside `tenant-deployment work`, not on the successor's replica.

## Scope (literal; everything else is forbidden)

- `src/server/failover_suffix/startup_adapter.rs`
- `src/server/failover_suffix/startup_adapter_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-s.md`: append only.
