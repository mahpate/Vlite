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
  - `src/server/writer_authority.rs`: seed-publish flags and usage, dispatch to `seed_publication.rs`, and the consistent target-byte handoff in `connect`.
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
