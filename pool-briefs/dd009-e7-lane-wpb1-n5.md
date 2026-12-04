# DD-009 WP-B1 N5: R2 history predicate before every authority create; key S' by request digest

You are implementing S5's fix-round finding N5 (Low, non-blocking) in WP-B1's approved ABSENT seed flow. Read `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md` first: the S' layout, the ownership protocol, the crash table, and the "R3T" section. All code is in `src/server/tenant_provisioning/seed/no_readers_authorization.rs` (called A), in `approved_publish`, `pristine`, `own_staging` and `approved_staging`.

## N5(a): authority loss after the intent

**Today.** With S' and the intent present, `new_intent` is false. `bootstrap::publish_seed` then re-creates a missing authority and publishes a second genesis, with the same lineage, beside the approved one. The local and remote `/2` writes refuse `Conflict` only after that effect.

The `new_intent` path has the same gap after a crash between S' creation and the intent: `fresh` is false and S' exists, so no post-request `pristine` runs before `create_profiled`.

**Required.**
- Split `pristine` into named parts without changing its fresh-path behaviour:
  - the local-path checks;
  - the **R2 history predicate**: `sets.owner()` is None; `sets.list()` has no sets and no tombstones; a bounded `list_page` of `reader-pins/` and of `writer-attempts/` is empty, with no marker;
  - the seed-origins "only this request" check.
- Immediately before every authority create in the approved flow, require the history predicate:
  - (i) the `new_intent` `create_profiled`;
  - (ii) the resume path, where `new_intent` is false. Before calling `publish_seed`, read the authority. If it is Missing, require the predicate, then continue. If it is present, behaviour is unchanged. A read error maps through `authority_read_error`.
- A failed predicate refuses `Refused(LegacyOrigin)` with no effect: no authority, no genesis, no `/2` write. Each predicate read keeps its existing status mapping, which R3/R3T pinned.

## N5(b): S' reuse across requests

**Today.** `S' = {staging}/{seed_id}.seed-absent-v1` is keyed only by `(staging, seed_id)`. A second request with the same seed_id and staging resumes in the first request's S' without the post-request `pristine`.

**Required.**
- `S' = {staging}/{seed_id}.seed-absent-v1-{d}`, where `d` is the first 32 lowercase hex characters of the SHA-256 of the canonical request bytes, i.e. `request_bytes`, the bytes `retain` stores. Derive it once, in `approved_publish`. Pass it to `approved_staging`, `own_staging` and the fresh-path `pristine`.
- `pristine`'s local list must also contain the old unkeyed path `{staging}/{seed_id}.seed-absent-v1`. If it is present, refuse `LegacyOrigin` and preserve it.
- Nothing else about S' changes: its ownership, symlink handling, sync and rebinding stay as they are.

## Constraints

- **Literal write scope:**
  - A;
  - `src/server/tenant_provisioning/seed/no_readers_authorization_tests.rs`;
  - `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md`: update the S' layout lines and append an "N5" section;
  - `docs/HA-ACA.md`: only the S' path sentence near line 303.
- The CLI's stdout `/2` receipt bytes and schema stay unchanged; the S8 harness reads them.
- Keep R3T's `local_fault` hooks, and every existing test except S'-path literals, which update to the keyed name.
- No new dependencies.

## Tests (red first, then green)

- **(a)** Resume with the intent present and the authority deleted, plus any one of: owner, a set, a tombstone, a reader pin or a writer attempt. Expect `Refused(LegacyOrigin)`, with no authority, no new genesis and no `/2` write.
  - The same with empty history resumes and creates; that is the real "intent, before authority" window.
  - Cover both the `new_intent` and the resume variants.
- **(b)**
  - The first request is refused after S' was created. A second request with the same seed_id and staging, for a different target, gets its own S' and runs the post-request `pristine`.
  - A present unkeyed `.seed-absent-v1` dir refuses `LegacyOrigin` and is preserved.

## Mutants

External scratch copies are authorized; keep the checkout clean. Kill each behaviourally:
- N5a-1: the predicate is dropped on the resume path;
- N5a-2: the predicate is dropped on the `new_intent` path;
- N5a-3: the predicate checks only the owner;
- N5a-4: the predicate skips `writer-attempts/`;
- N5b-1: S' is unkeyed again;
- N5b-2: S' is keyed by tenant, not by the request digest;
- N5b-3: the legacy unkeyed path is dropped from `pristine`.

## Checks

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`;
- `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority::seed_publication`, also with `--features "server ha-fault-barriers"`;
- `cargo test --locked --features server --test server_cli`;
- `python tests/api_reference.py`.

Record every command and result in the doc's N5 section. Anything not run is NOT RUN. Gates stay NOT PASSED.
