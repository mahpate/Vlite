# DD-009 E7 lane S (startup-claim adapter)

Read `pool-briefs/dd009-e7-lane-common.md` first and follow it exactly. Implement packet S per `pool-briefs/dd009-e7-design-report.md` section 4.3 (the S part only; A is another owner's), against `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-scope.md` (sections 1-3, lane S).

Your base includes S2's C2c (the per-nonce attempt history in `src/server/writer_authority/image/history.rs`, with its frozen, fail-closed reader) and C2d (`DisposableWork`). It also includes S3's mandatory-port flip.

## Must hold

- `StartupAdapter` does a bounded, read-only, canonical `claim.json` resolution through S2's typed evidence: `image::coordination_name`, `decode_claim_receipt`, the witness DTOs and the C2c history reader. It never uses a CLI projection or parsed logs.
- It verifies:
  - the exact record bytes and ETag;
  - the full writer and nonce;
  - the target, store, prefix and context;
  - E+1;
  - the original T revision and base. The native revision is a String compared for equality only; never parse or hash it.
- It does not require T's old ETag once the authority has moved on.
- A missing first head does not invalidate an authentic claim observation. First-head validation belongs to A.
- Definitely-fenced is kept separate from unreadable or unresolved.
- No restore, spawn, re-claim, allocation, or CLI/log projection.
- **No edits to S2's files** (`writer_authority/**`, `cloud_backup/**`). If an accessor you need is missing or not visible, record it under "Requested interface changes" in your lane doc, and keep that branch refusing.

## Tests and mutants

- Red-first tests per 4.3's S list:
  - a canonical valid S2 claim succeeds;
  - each of these stops: an absent, oversized or malformed claim; a changed ETag; a wrong full writer or nonce; a wrong target; a wrong T revision or base;
  - later authority-head movement must not require T's old ETag.
- Mutants S1-S5.

## Scope (literal; everything else is forbidden)

- `src/server/failover_suffix/startup_adapter.rs`
- `src/server/failover_suffix/startup_adapter_tests.rs`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-e7-s.md` (your lane doc).