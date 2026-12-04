# DD-009 E7 lane V (S6 production round adapters and the classification resource fence)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement packet V per `pool-briefs/dd009-e7-design-report.md` section 4.6, against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 1-3, lane V).

Your base includes S2's C2c (per-nonce attempt history, `writer_authority/image/history.rs`) and C2d (`DisposableWork`), and S3's B2 registration and settlement. D7 has landed: S6's `PreparedBinding.observed_revision` and `RestoreBinding.observed_revision` are native `String`s.

## Must hold (4.6 items 1-6)

**Order: deliver the honest known-member Pending first, then the Committed path.**

1. **The membership.** Resolve the closed operation volume membership with every registered and retained attempt.
   - Keep inaccessible known members in the suffix's ordered `VolumeRoundRef` roster.
   - Native local readers are supplemental evidence, never the authoritative fleet enumeration.
2. **The expected Lifecycle.** Build the expected S6 `Lifecycle` from the exact current operation, target, L, owner, fence, reservation, T, startup and head, and the opaque K3 kind and digest.
   - Bind native revision Strings unchanged.
   - Inputs owned by lanes R, K or I that are still refusing stubs on your base make the round Pending. Never fabricate them.
3. **The projections.** Implement the inventory, authority/dependency, protection and process projections from the accepted producers.
   - Every call revalidates the full expected round.
   - Store the full native ETag, head, base and object tuples in a hashed evidence envelope.
   - Use actual durable counters for the numeric dependency fields.
4. **Capacity.** Reuse `capacity::Work`'s sample and reservation types and `ObjectRecordStore`.
   - Never add another capacity ledger, and never refund retained or unknown allocations.
   - Classification only samples.
5. **The `records.rs` hunk.** Bind the authoritative lineage head to the installed resource owner and fence, and retire the old head ETag during takeover.
   - An append uses the version read before the final ownership check, and compares the installed owner in the same authoritative state.
   - Legacy chains are kept as retained history. Acting production appends without fence installation refuse.
   - No inventory schema change.
6. **Committed.** Return `Committed` only after S6 produces its opaque receipt and you have independently read back and validated:
   - the indexed record;
   - the full lifecycle;
   - the current dependency boundary.

   Map each `Unknown` category explicitly to Pending. For an inaccessible ACA member, return Pending with the exact member refs; never create a complete S6 record for it.

Never infer Closed from an epoch, ARM, a log, a PID or elapsed time. Never call a local or archive delete, rename, truncate, reuse, or unknown-work refund. No edits to S2's or S3's files (`writer_authority/**`, `cloud_backup/**`, `writer_fence/**`). Record any missing accessor under "Requested interface changes".

## Tests and mutants

- Red-first tests per 4.6, including the old-owner ledger append after takeover at the real store's request pause point (D2), and a restart that resolves the same Pending member without dropping any volume.
- Mutants V1-V12. Apply V10 at the actual store-request pause point.

## Scope (literal; everything else is forbidden)

- `src/server/image_quarantine/production.rs`
- `src/server/image_quarantine/production_tests.rs`
- `src/server/image_quarantine/records.rs`: only the resource-head owner and fence retirement and the exact readback API.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-v.md` (your lane doc).