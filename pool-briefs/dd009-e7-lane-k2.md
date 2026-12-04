# DD-009 E7 lane K, round 2 (the B-to-K seam: `Backend::with_no_readers`)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Your base already contains lane K's first round (in `src/server/reader_apply/closure/production.rs`, `production_tests.rs` and `failover_suffix/closure_adapter.rs`, with its lane doc `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md`) and S5's frozen B-to-K seam (`src/server/tenant_provisioning/no_readers_seam.rs`). Read `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` section 3, "The B->K seam", which is binding.

## Implement, in K's files only

Add `Backend::with_no_readers(self, authorizer: Arc<dyn NoReadersAuthorizer>) -> Backend`. Its `ClosurePort::verify_no_readers_authorization(bytes, verified, plan)`, in this order:
1. Without an authorizer, it stays `Unavailable`.
2. It requires the plan's authority to be `NoReadersAuthorization(expected)`; anything else is `Invalid`.
3. It calls `authorize` on every call, and never caches a proof.
4. It requires `proof.authorization() == expected` on name, SHA-256 and ETag; otherwise `Changed`.
5. It returns `AuthorizedAbsent { target_sha256: verified.binding().target_sha256, configuration_sha256: proof.configuration_sha256() }`. The target hash always comes from K1, never from the seed archive (WP-B1's two hash domains). Nothing is derived from `desired == 0`.

Then wire the positive ABSENT branch from round 1 to this method, replacing any `cfg(test)`-only seam you used in round 1. The branch still rechecks the approved empty selection and work roster, reads the E4 route back, and invents no reader records. Errors from the authorizer pass through unchanged.

## Must not

- Edit `no_readers_seam.rs` (lane I's file; lane B adds its constructor), `no_reader_sources*.rs` (lane B), WP-B1's files, or any other lane's files.
- Construct a real authorizer. Tests use a fake `NoReadersAuthorizer` returning `VerifiedNoReaders::for_test(..)` and `VerifiedCampaignC4::for_test(..)`, which exist only under `cfg(test)`.

## Tests and mutants

- Red-first tests for each of steps 1-5, including a proof whose authorization differs from `expected` in only its name, only its SHA-256, and only its ETag; two consecutive calls whose second proof changes (no caching); and the ABSENT branch end to end through the fake authorizer.
- Mutants, each killed behaviorally:
  - KS1: no authorizer returns success;
  - KS2: a non-`NoReadersAuthorization` authority is accepted;
  - KS3: the first proof is cached;
  - KS4: the ETag comparison is removed;
  - KS5: the SHA-256 comparison is removed;
  - KS6: `target_sha256` taken from the proof or seed rather than K1;
  - KS7: `desired == 0` yields `AuthorizedAbsent` without the authorizer.
- Re-run round 1's K1-K10 against the final code, and record the results.

## Scope (literal; everything else is forbidden)

- `src/server/reader_apply/closure/production.rs`
- `src/server/reader_apply/closure/production_tests.rs`
- `src/server/failover_suffix/closure_adapter.rs`
- `src/server/reader_apply/closure.rs`: only narrow exports, as in round 1.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-k.md`: append a "Round 2: the B-to-K seam" section.