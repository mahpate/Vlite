# DD-009 E7 lane B (WP-B4 trusted no-readers adapter and decision 35's C4 verification)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement packet B per `pool-briefs/dd009-e7-design-report.md` section 4.4, against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 3 and 4, lane B). For the packets, use `pool-briefs/dd009-c4-design-report.md` section 4.2 as decision 35 amends it. Your base includes WP-B1 with its fix round (`seed/no_readers_authorization.rs`); consume its verifier unchanged.

## Must hold

- **The sources.** Implement the three `no_readers::Sources` methods, the trusted `Domain` construction, and `Operations::no_reader_sources` and `no_reader_domain`, per 4.4:
  - Use the actual operation store, root and authority scope, never request-selected scan prefixes.
  - Authenticate every raw operation object through its real retained type, its name and `Operations::load`, and detect any same-tenant Create.
  - Load the live journal and high-water owner, slot, target, L and cancellation before and after every inventory call. A cached `SuffixOwned` is not enough.
  - Use lane R's `Objects::no_reader_route_history`. It is `Unsupported` until R lands, so your path must refuse on it today.
  - Call WP-B3 `reload` and `persist` with exact manifest readback.
- **The packets.** Declare the section 4.2 packet types in your own files: `C4Foundation`, `C4Live`, `LedgerEvidence`, `Grant`, `Scan`, `Page` and the findings.
  - They are closed: unknown and duplicate keys are denied, and nothing has a `Default`.
  - The predicate is `no-legitimate-unretained-reader/1`. There is no `SignedC4`.
  - Bypass principals are enumerated, not refused.
- **`verify_campaign_c4`** checks, on every producer call:
  - the canonical bytes (the restricted RFC 8785/JCS profile) and the digests. Raw SHA-256 artifact names and labelled semantic digests are never substituted for each other;
  - the live binding against the foundation's binding;
  - the stage, which B derives itself from `expected` and never takes from the packet;
  - freshness, and single use (journaled);
  - B's own re-check of custody, route history, WP-B1 and the B3 reload.

  Unknown or incomplete evidence is Pending. A product-path witness refuses `c4_reader_capable_credential`. Any other RG, tenant or identity refuses (B8). WP-B3's inventory is never C4 (B7).
- **What you never edit:** WP-B1's files (`seed.rs`, `seed/*`, `writer_authority/seed_publication*.rs`), and R's or K's files.
- The B-to-K seam type is open (scope.md section 3). Do not define it.
- There is no K2b access in ABSENT, and the v1 reader goldens are unchanged.

## Tests and mutants

- Red-first tests per 4.4, plus the C4 refusals: a foreign RG or tenant, a stale or reused live packet, a stage mismatch, a digest substitution, and an unknown field.
- Mutants B1-B10.

## Scope (literal; everything else is forbidden)

- `src/server/tenant_provisioning/no_reader_sources.rs`
- `src/server/tenant_provisioning/no_reader_sources_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-b.md` (your lane doc).