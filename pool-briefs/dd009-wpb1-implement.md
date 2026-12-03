# DD-009 WP-B1 implementation brief (coordinator, 2026-12-03)

Implement WP-B1 exactly as designed in `pool-briefs/dd009-wpb1-design.md`, with the coordinator rulings below. That file is a verbatim copy of the design report from pool plan 19a68dc9, report commit 4471a65f. Base: this commit, which is HA `ee1d9ac7` plus the two brief files. The owners (S5: facade and verifier; S2: CLI) review your result before it lands. Do not edit either brief file.

## Coordinator rulings on the design's section 9

1. **Approved: the retained-origin chain and the anti-retrofit rule.**
   - The chain lives at `{A}seed-origins/v1/{T}/`: request, engine-receipt copy, intent, approved `/2` publication receipt, authorization.
   - The approved `/2` publication receipt is a separate strict type. The legacy `/1` receipt and its behaviour stay byte-for-byte unchanged and remain ordinary-seed-only.
   - No approval is ever added to an existing seed, database, receipt or authority. No backfill.
   - Condition: before adding objects under `{A}`, find every existing listing of the authority or archive prefix (list or list_page calls over that prefix, in cloud_backup, reader_apply, writer_authority and tenant_provisioning). Show that none treats an unknown `seed-origins/` subtree as corruption, as a set or as an object it must classify. Add a test that pins this. If one does, stop and report rather than changing that code.
2. **Tenant provenance.**
   - `ResolvedSeedOrigin` has exactly one production constructor. It is S5-owned, scoped no wider than `pub(in crate::server::tenant_provisioning)`, and no production code calls it in WP-B1.
   - WP-B4 (later, not you) builds it from the held Transfer's authentic retained intent and live lifecycle slot, plus that Transfer's authority-target bytes.
   - In WP-B1, any production path that would need it returns `Unsupported::TenantProvenance`. Tests use a `#[cfg(test)]` constructor.
3. **Approved: the hash domains.**
   - `archive_target_sha256` is the SHA-256 of the exact consistent target-file bytes, which is K1's domain.
   - The ABSENT reader-policy configuration digest is `SHA256(canonical Approval bytes)`.
   - K3's claim-specific `target_sha256` is unchanged. Never return the seed archive hash as `AuthorizedAbsent.target_sha256`.

None of this enables readers, changes C1-C6, or changes any gate. Gates stay NOT PASSED.

## Exclusive write scope

- New files:
  - `src/server/tenant_provisioning/seed/no_readers_authorization.rs`
  - `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`
  - `src/server/writer_authority/seed_publication.rs` and, if separate, `src/server/writer_authority/seed_publication_tests.rs`
- Narrow hooks, with the smallest possible hunks:
  - `src/server/tenant_provisioning/seed.rs`: module declaration only.
  - `src/server/tenant_provisioning/seed/bootstrap.rs` and `seed/bootstrap_tests.rs`.
  - `src/server/tenant_provisioning.rs`: only the `SeedPublication` block (around lines 2956-3009) and seed module declarations.
  - `src/server/writer_authority.rs`: seed-publish flags and usage, dispatch to `seed_publication.rs`, and at most one read-only accessor (see Amendment 1; no `connect` or struct change).
- Docs:
  - `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`: approved-mode records, order, recovery, and an implementation-evidence section.
  - `docs/HA-ACA.md`: only the seed-publish CLI guidance, if it changes.
  - `site/api.html`: only if `python tests/api_reference.py` requires a row for the new flags.
- Forbidden: every other path. That includes `transfer.rs`, `admin.rs`, `suffix_seal.rs`, `src/server/writer_authority/image/**`, `src/server/cloud_backup/**`, `src/server/reader_apply/**` (no K3, WP-B2 or WP-B3 changes), `Cargo.toml`, `Cargo.lock` (no dependencies), `.github/**` and `src/bin/**`, unless usage text there truly must change. In that case change only the usage text, and say so.

## Process

1. **Red first.**
   - Add compiling stub APIs that refuse, and the section 8 tests, except `b1_wpb4_bridge_preserves_k3_protections`, which belongs to WP-B4.
   - Record the red run: command, counts and failing test names. Assertion failures count as red; compile errors do not.
2. **Implement to green.** Keep the crash matrix, create-only plus exact readback, and the canonical goldens exactly as designed.
3. **Commands.** Set CARGO_TARGET_DIR outside the checkout.
   - `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority server::reader_apply::closure`
   - `cargo test --locked --features server --lib` (full)
   - `cargo test --locked --features "server ha-fault-barriers" --lib -- server::tenant_provisioning server::writer_authority`
   - `cargo fmt --all -- --check`
   - `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
   - `python tests/api_reference.py`
   - Unix-only cases (symlinks, modes) must be `#[cfg(unix)]`. Say that CI's Linux jobs run them.
4. **Mutants.** Run M01-M23 from section 8, each in an isolated copy outside the checkout. M24 is WP-B4's; mark it not applicable. Every survivor gets a killing test or a written equivalence argument.
5. **Evidence.** Add a "WP-B1 implementation evidence" section to `dd009-seed-publish.md` with red/green counts, the commands and the mutant table. Report honestly anything not run.
6. **Commit.** One or more commits titled `DD-009 32(b) WP-B1: ...`. Do not merge other branches.

## Amendment 1 (coordinator, 2026-12-03 12:30): replaces the design's `connect` handoff

S2's C2d part 1, landing in the same batch window, adds a field to `WriterAuthority`. It also edits `connect`, its `Ok(Self { .. })` and every `WriterAuthority { .. }` literal. At this base, a literal exists at `src/server/writer_authority/disposable/tests.rs:160` and a destructuring at `src/server/writer_authority/disposable.rs:315`, both outside your scope. Therefore:

- Do NOT add a field to `WriterAuthority`. Do NOT change `connect`, its `Ok(Self { .. })`, or any `WriterAuthority { .. }` literal or destructuring, in any file.
- Capture the archive-target bytes in `src/server/writer_authority/seed_publication.rs`. Facts at this base: `connect` (writer_authority.rs:395-421) reads the file with `backup_policy::read_limited` (bounded by MAX_FILE; a missing file is `None`) before and after `cloud_recovery::connect_explicit`. It refuses `invalid_target: the authority target could not be read consistently` on any difference. It keeps only the parsed `cloud_backup::Target`, in the private field `target`. `Target` derives `PartialEq, Eq`. Both items are `pub(super)` in `crate::server`.
  1. `before = read_limited(target)`. Missing, unreadable or too large refuses.
  2. `authority = WriterAuthority::connect(target, key)?`, unchanged.
  3. `after = read_limited(target)`.
  4. Require `before == after` byte for byte. Also require `serde_json::from_slice::<Target>(&before)` to equal `authority.target`. Read that private field directly: `seed_publication` is a child module of `writer_authority`, as `disposable.rs:315` already does. No accessor is needed or allowed.
  5. Any failure refuses with exactly `connect`'s text, `invalid_target: the authority target could not be read consistently`, before any seed or evidence write. `archive_target_sha256` = SHA-256(`before`).
- Factor steps 1-5 as a pure function, e.g. `bind_target(before, after, &retained) -> Result<[u8; 32], String>`. Unit-test each refusal:
  - before ≠ after;
  - before == after but parsing differently from the retained target (the A→X→A swap during `connect`);
  - missing;
  - unparseable.
  Also test the success case's exact digest.
- Residual, to be stated in the evidence section: `connect`'s internal bytes are not visible, so a file rewritten to a semantically equal but byte-different form, and then restored, during `connect` hashes the restored bytes. Those bytes describe exactly the connected target (same `Target`, `deny_unknown_fields`). This replaces the design's "no third read" handoff (section 10, S2 row), by ruling.
- `writer_authority.rs` hunks are limited to:
  - `mod seed_publication;` (plus `#[cfg(test)]` tests module if separate), placed after the `request_site` declaration;
  - the seed-publish flag pair and usage;
  - dispatch to `seed_publication.rs`.
  No accessor, no `impl WriterAuthority` change, no test-constructor change.
