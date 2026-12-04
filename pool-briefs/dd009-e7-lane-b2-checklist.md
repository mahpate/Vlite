# Lane B round 2: S5's owner-review checklist (round 1 4d0c5477, accepted as PARTIAL)

S5 reviewed round 1 and accepted it as PARTIAL; round 2 supersedes it, so it must not land on its own. Round 2 (pool c6963c78) was dispatched before this review arrived.

Check the replay of round 2 against every item below. Any gap becomes a short B3 round on top of the round 2 replay.

1. **AB3 conflict.** Round 1's `consume_c4_invocation` "never adopts a conflict, even byte-identical". Round 2 must replace that rule:
   - single use is keyed by `invocation_id`, and bound to one `SuffixLiveStage`;
   - the consumption record carries:
     - the stage: operation, attempt, fence and reservation;
     - the binding digest;
     - the live ref;
   - re-verifying within the same grant adopts the existing record after an exact readback;
   - a different stage **or a different binding** under the same `invocation_id` refuses.
2. **P4.**
   - No bare `evidence: Arc<dyn ObjectStore>`. Packets are read only through the `invocation.evidence()` pair.
   - `foundation.evidence_container_id` is checked against that pair's scope.
   - Every `ArtifactRef` is read with `If-Match: retention_revision`, and its `raw_sha256` and `byte_length` are checked.
   - `retention_revision` is never compared with a product ETag.
3. **Frozen factory.**
   - `no_readers_authorizer(&self, campaign: NoReadersCampaign)` and `no_reader_roster` take the two-`Arc` campaign (invocation, held).
   - Round 1's campaign-versus-held identity checks may stay as defense in depth, but `TrustedInvocation::claimed` (P1) is the authority for them.
4. **Domain.**
   - Round 1's refusal "no trusted store identity" is resolved: the authority and operations scopes come from `invocation.authority()` and `invocation.operations()`.
   - The operations pair's prefix is checked as `format!("{}/", ops.prefix)`.
5. **P3 stage derivation.**
   - Suffix-live: the reservation product object is read through the **operations** pair, at `{ops.prefix}/failover/` + `reservation_name(..)`. It is not in the authority store.
   - Seed: `seed-intent.json` and `seed-receipt.json` are read through the authority pair.
   - The exact bytes, `raw_sha256` and `byte_length` are compared with the packet's stage refs.
6. **Evidence.**
   - B1-B10 are executed, plus round 1's integration mutants, each with its killing test.
   - Clippy 1.100.0 is run by the coordinator's replay verification, because pool workers lack the 1.100.0 toolchain.
