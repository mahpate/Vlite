# DD-009 E7 lane B, round 2: WP-B4 and C4 v1 verification on the trusted invocation

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Your base already contains:
- lane B round 1: `src/server/tenant_provisioning/no_reader_sources.rs`, `no_reader_sources_tests.rs`, the `VerifiedNoReaders::new` hunk in `no_readers_seam.rs`, and `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md`. Read its "Requested interface changes" and "Mutants" sections first;
- WP-B1's final form (`seed.rs`, `seed/*`, `writer_authority/seed_publication*.rs`), lane I, and item-0 amendments 2 and 3 (`tenant_provisioning/campaign_binding.rs`, `tenant_provisioning/trusted_invocation.rs`);
- the S8 C4 v1 collector contract, `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-evidence.md`, with its vectors in `dd009-s8-c4-vectors/`.

These are binding, and each later item wins over earlier ones:
1. `dd009-e7-scope.md` section 3 (the B->K seam);
2. section 4, "Item 0 amendment 2" and "Item 0 amendment 3";
3. `pool-briefs/dd009-decision-36.md`;
4. `pool-briefs/dd009-decision-36-a1.md`;
5. the C4 v1 contract.

The amendments answer all four of round 1's requested interface changes. Round 1 was written before them, so the base may not compile where it uses removed fields. Fixing that is part of this round.

## Implement, in B's files only

1. **Shapes.**
   - Use amendment 2's `CampaignBinding`: no `incarnation_id`, and `TrustedStoreScope {resolver_id, endpoint, account, container, prefix}`.
   - Use `ArchiveTargetDigest`, and never `account_resource_id`.
   - Reuse G's types read-only.
2. **Amendment 3's B view.**
   - Implement `Operations::no_readers_authorizer(&self, campaign: NoReadersCampaign)` and `no_reader_roster(&self, &NoReadersCampaign) -> Result<AbsentRoster, ClosureError>` exactly as frozen. Drop round 1's proposed struct and factory.
   - The roster `revision` is `H("vlite.dd009-absent-roster/1", C({authorization, configuration_sha256}))`.
   - `C4Expected::SeedPreflight { invocation }` reads the seed chain through `authority()` and the packets through `evidence()`.
   - `no_reader_domain` takes only `operations()`, never a bare store.
3. **The full C4 v1 verifier** (`verify_campaign_c4`). Decode the foundation, the live packet, `Finding` and `Time` exactly as the contract specifies. Then:
   - the static matrix is amendment 1(b)'s, with lowercase keys; dynamic scans follow amendment 1(c); pages follow amendment 1(d);
   - scans are sorted bytewise by kind;
   - findings are sorted by code then subject, and deduplicated on `code|subject`;
   - the bypass digest uses the contract's preimage;
   - tagged digests use the decision-36 domains and the frame/H construction;
   - every `ArtifactRef` is read through `evidence()` with `If-Match: retention_revision`, then checked for its raw SHA-256 and length, and its name is `objects/<raw_sha256>`;
   - `foundation.evidence_container_id` must equal the lowercased container ID derived from `evidence()`'s scope and the binding's RG. The evidence container is in the archive's account, and is not the archive's, the authority's or the operation records' container;
   - B never re-runs the classifier.
4. **Expected stage** (decision 36 as ruled; B derives it, never the packet).
   - **seed-preflight:** read WP-B1's `seed-origins/v1/{tenant}/seed-intent.json` and `seed-receipt.json` through `authority()`, and compare their exact bytes, `raw_sha256` and `byte_length` with the packet's evidence refs.
   - **suffix-live:**
     - `operation_id`, `attempt_id` and `fence` come from the held grant and live custody;
     - `reservation` is the claim object in the **operations** store's phase-two journal (`{prefix}failover/`), resolved through lane I's `resolve_suffix_reservation`, compared on its exact bytes.
   - Never compare `retention_revision` with a product ETag.
5. **Freshness and single use (AB3).**
   - Freshness is 300 s, with 30 s skew, on `now_unix_ms()` at second precision. Check it on every call.
   - `invocation_id` is journaled create-only and bound to exactly one `SuffixLiveStage`.
   - Re-verifying within the same grant (same `invocation_id` and identical stage bytes) adopts the existing record after an exact readback.
   - A different stage, a conflict, or an ambiguous write refuses.
6. **The authorizer**, per section 3, on every call with no cache:
   - WP-B1's verifier;
   - then `verify_campaign_c4(.., SuffixLive)`;
   - `seed_authorization.raw_sha256` must equal the authorization's SHA-256;
   - recheck custody;
   - then `VerifiedNoReaders::new`.
7. **Result mapping, unchanged.**
   - REFUSED refuses `c4_reader_capable_credential`, naming its codes (including `c4_binding_mismatch`).
   - INCOMPLETE, or any doubt, is Pending.
   - For the seam: `Pending(Changed)` maps to `Changed`, other Pending or Unsupported to `Unavailable`, and Refused to `Invalid`.

## Must not

- Edit `no_readers_seam.rs`, `trusted_invocation.rs`, `campaign_binding.rs`, `qualification.rs`, WP-B1's files, or any other lane's files.
- Construct a production `TrustedInvocation`. Tests use the item-0 test constructors, or fakes over in-memory stores.
- Invent a contract field. If the contract is silent, refuse, and record it.

## Tests and mutants

- **Vector conformance, red-first.**
  - Load `dd009-s8-c4-vectors/*.json` with `include_bytes!`, decode them, and recompute every digest in the contract's table, byte for byte.
  - Then run `verify_campaign_c4` end to end on the foundation and live vectors. Use an in-memory evidence store holding `objects.json`'s objects, a fixed clock and a fake trusted invocation that carries the vector binding. Both the positive path and one refusal per check in item 3 must be covered.
- Round 1's refusal list, plus:
  - a non-lowercase key;
  - an out-of-RG or unknown dynamic family;
  - a duplicate kind;
  - a non-200 page in a complete scan;
  - a broken `next` hash;
  - an evidence container in another account, or one equal to the archive's;
  - a stage whose bytes differ from the product object's;
  - AB3's same grant adopting while a different stage refuses.
- Mutants, each killed behaviorally, with the results recorded:
  - B1-B10;
  - round 1's six named mutants;
  - BA1-BA8 (from the previous round-2 draft):
    - BA1: keys not lowercased;
    - BA2: the archive container derived from another account or path;
    - BA3: run's `principal-assignments:` dropped;
    - BA4: an out-of-RG dynamic key accepted;
    - BA5: an unknown family accepted;
    - BA6: an incomplete dynamic scan accepted;
    - BA7: a duplicate kind accepted;
    - BA8: a non-200 page accepted in a complete scan;
  - BS1: the stage taken from the packet;
  - BS2: `retention_revision` compared with the product ETag;
  - BS3: freshness skipped on re-verify;
  - BS4: the evidence-container account check removed.

## Scope (literal; everything else is forbidden)

- `src/server/tenant_provisioning/no_reader_sources.rs`
- `src/server/tenant_provisioning/no_reader_sources_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md`: append a "Round 2" section.
