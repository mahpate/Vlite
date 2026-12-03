# DD-009 E7 lane G (typed D9 qualification verifier)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement the design report's section 5 and packet G (4.7) against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 3 and 4, lane G) and its frozen D9 wire.

## Must hold

- The record follows PRD decisions 34(c) and 35(f):
  - the schemas are `vlite.dd009-d9-candidate/1` and `vlite.dd009-d9-acceptance/1`, per `pool-briefs/dd009-c4-design-report.md` sections 6.1 to 6.3;
  - `acceptance_key` excludes the candidate, evidence and build hashes, so contradictory candidates collide;
  - `publish_acceptance` is create-only, with exact readback; `read_acceptance` reads it back exactly.
- **The admin CLI verb is lane I's `admin.rs` hunk. Do not edit `admin.rs`.** You implement the record API that verb calls (`acceptance_key`, `publish_acceptance`, `read_acceptance`) and `verify`. Their names, inputs and results are frozen. `LiveBindings` is provisional: you finalize it in your file and lane I implements it.
- `VerifiedSuffixQualification` is constructible only by `verify`, from a create-only, read-back acceptance record in the operations store. It has no serde, Clone or Default. `measurement_profile()` returns the verified capacity file's `measurement_profile_id`.
- `verify` binds one coherent scope and freshly re-verifies every live-checkable field on each invocation, before any claim:
  - the running binary SHA-256 and platform;
  - the scope, tenant, lineage and target;
  - the capacity file and measurement digests, through `LiveBindings`;
  - the C4 digests (from the `VerifiedCampaignC4` argument) and the WP-B1 digests.
- The `Invocation` binding comes from trusted context only, never from the request or the record.
- The only admitted domain is `s8-campaign` with the exact RG resource ID. Any other domain, or anything missing, unreadable, expired or changed, refuses before any claim. The code is `qualification_missing`, or a more specific code that scope.md names.
- No flag, env var, config, default or fixture constructor, and no reuse of `tenant_provisioning::aca::Qualification`. In tests, build the C4 input with `VerifiedCampaignC4::for_test`.

## Tests and mutants

- Red-first tests: the refusal matrix plus a positive round trip (publish, read back, verify).
- Mutants:
  - G1-G4;
  - a domain other than s8-campaign is admitted;
  - the binary hash is not rechecked;
  - the S7 evidence digest is unchecked;
  - the acceptance key includes the candidate digest.

## Scope (literal; everything else is forbidden)

- `src/server/failover_suffix/qualification.rs`
- `src/server/failover_suffix/qualification_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-g.md` (your lane doc).