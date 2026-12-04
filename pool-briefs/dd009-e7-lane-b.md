# DD-009 E7 lane B (WP-B4 trusted no-readers adapter and the C4 v1 packet verification)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement packet B per `pool-briefs/dd009-e7-design-report.md` section 4.4, against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 3 and 4, lane B). For the C4 packets, implement **decision 36** (`pool-briefs/dd009-decision-36.md`), the v1 wire the S8 collector produces. Report `pool-briefs/dd009-c4-design-report.md` section 4.2 is background only. Your base includes WP-B1 with its fix round (`seed/no_readers_authorization.rs`); consume its verifier unchanged.

## Must hold

- **The sources.** Implement the three `no_readers::Sources` methods, the trusted `Domain` construction, and `Operations::no_reader_sources` and `no_reader_domain`, per 4.4:
  - Use the actual operation store, root and authority scope, never request-selected scan prefixes.
  - Authenticate every raw operation object through its real retained type, its name and `Operations::load`, and detect any same-tenant Create.
  - Load the live journal and high-water owner, slot, target, L and cancellation before and after every inventory call. A cached `SuffixOwned` is not enough.
  - Use lane R's `Objects::no_reader_route_history`. It is `Unsupported` until R lands, so your path must refuse on it today.
  - Call WP-B3 `reload` and `persist` with exact manifest readback.
- **The packets.** Declare decision 36's v1 packet types in your own files, exactly as `pool-briefs/dd009-decision-36.md` gives them: the foundation, the live packet, `Stage`, `Scan`, `Page`, `Finding` and the bypass summary. Where decision 36 differs from report section 4.2 or from item 0's `SuffixLiveStage`, decision 36 wins.
  - Amend item 0's `C4Stage::SuffixLive` in your file to decision 36(e)'s four fields, and update item 0's C4 stage test.
  - Reuse lane G's frozen common types from `failover_suffix/qualification.rs` (`CampaignBinding`, `ArtifactRef`, `TaggedDigest`, ...) read-only. Do not redeclare them.
  - The types are closed: unknown and duplicate keys are denied, and nothing has a `Default`.
  - The predicate is `no-legitimate-unretained-reader/1`. There is no `SignedC4`.
  - Bypass principals are enumerated, not refused, and no bypass row is ever in a packet.
- **`verify_campaign_c4`** implements decision 36(f) exactly, on every producer call:
  - canonical bytes, closed shapes, and every referenced artifact's `raw_sha256` and length, read from the evidence store;
  - the tagged digests and their domains. Raw SHA-256 artifact hashes and labelled semantic digests are never substituted for each other;
  - the packet binding equals the trusted `CampaignBinding`, the live and foundation binding digests are equal, and the foundation digest matches;
  - the live ledger's prefix equals the foundation's ledger;
  - the stage, which B derives itself from `expected` and never takes from the packet;
  - freshness (300 s, with 30 s skew), and single use: the `invocation_id`, journaled create-only before any effect;
  - the static scan matrix derived from the binding, the page chains, and both results CANDIDATE with no findings;
  - B's own re-check of custody before and after, route history, WP-B1 (`seed_authorization` against WP-B1's verifier) and the B3 reload.

  Unknown or incomplete evidence is Pending. A REFUSED packet refuses `c4_reader_capable_credential`. Any other RG, tenant or identity refuses (B8). WP-B3's inventory is never C4 (B7). B does not re-run the classifier (decision 36(f)).
- **What you never edit:** WP-B1's files (`seed.rs`, `seed/*`, `writer_authority/seed_publication*.rs`), lane G's `qualification.rs`, and R's or K's files.
- **The B-to-K seam** is frozen in scope.md section 3 (S5's item-0 amendment, in your base: `tenant_provisioning/no_readers_seam.rs`, which is lane I's file).
  - Add exactly one hunk to that file: `VerifiedNoReaders::new(seed: VerifiedSeedAbsent, c4: VerifiedCampaignC4) -> Self`, as section 3 specifies (it takes `seed.reference()` and `seed.configuration_sha256()`, and consumes both proofs). Nothing else in that file changes.
  - Implement B's `NoReadersAuthorizer` in your own file. On every call, with no caching, it:
    - runs WP-B1's `verify_no_readers_authorization` with a `ResolvedSeedOrigin` built from the held Transfer's trusted context, never from wire fields;
    - runs `verify_campaign_c4(.., C4Expected::SuffixLive { sources })`;
    - requires `c4.seed_authorization().raw_sha256` to equal the authorization's SHA-256 (decision 36(d));
    - only then calls `VerifiedNoReaders::new`.
  - Map errors exactly as section 3 says: `Pending(Changed)` becomes `Changed`; other `Pending` and `Unsupported` become `Unavailable`; `Refused` becomes `Invalid`.
  - Add the authorizer's factory as an `Operations` method returning `Arc<dyn NoReadersAuthorizer>`. Record its signature under "Requested interface changes" for lane I to freeze.
- There is no K2b access in ABSENT, and the v1 reader goldens are unchanged.

## Tests and mutants

- Red-first tests per 4.4, plus the C4 refusals: a foreign RG or tenant, a stale or reused live packet, a stage mismatch, a digest substitution (raw for tagged, and a wrong domain), a broken page chain, a truncated ledger prefix, a REFUSED or INCOMPLETE result, and an unknown field.
- Mutants B1-B10, plus:
  - the invocation is not journaled, so reuse is admitted;
  - the binding is not compared with the trusted `CampaignBinding`;
  - the ledger prefix is not checked;
  - the authorizer caches an earlier proof;
  - the `seed_authorization` SHA-256 comparison is removed;
  - `Pending(Changed)` is mapped to `Unavailable`.

## Scope (literal; everything else is forbidden)

- `src/server/tenant_provisioning/no_reader_sources.rs`
- `src/server/tenant_provisioning/no_reader_sources_tests.rs`
- `src/server/tenant_provisioning/no_readers_seam.rs`: only the `VerifiedNoReaders::new` hunk.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md` (your lane doc).