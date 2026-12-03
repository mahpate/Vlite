# WP-B1 facade owner review (S5) at 61eb9eee

Reviewer: S5 (facade/verifier owner). Inputs:
- the brief plus Amendment 1;
- the design (sections 1-10);
- the facade diff (`no_readers_authorization.rs`, its tests, the `SeedPublication` block, `bootstrap.rs`, the `bootstrap_tests.rs` visibility hunk);
- the WP-B1 evidence section in `dd009-seed-publish.md`;
- pool review 28357fb0 (F1, F2).

Method:
- a static read of all facade code and tests;
- independent source checks on a detached Q: worktree of 61eb9eee. These covered every list and list_page site, the engine `seed()`, `Sets::owner`, the `AuthorityError` variants, `ResolvedSeedOrigin` callers, and the S2 call site.

No build or mutant was run by this review. Pool 28357fb0 executed the F1 reproduction.

## Verdict: CHANGES REQUIRED before landing

F1 (High) is confirmed and must be fixed. R2-R5 go in the same follow-up; they are in the same files. None of them changes the verifier API that lane B (WP-B4) consumes:
- `ResolvedSeedOrigin`, `RetainedAuthorization`, `VerifiedSeedAbsent`;
- `load_no_readers_authorization` and `verify_no_readers_authorization`;
- `from_transfer` scope, `unavailable_origin`.

Lane B may therefore start against that API now. WP-B1 lands only after the fix.

What holds (verified):
- Production listings: every one over `{A}` is scoped to a child root. Those roots are `sets/` (`Sets::list`, cloud_backup.rs:1656-1668), `reader-pins/` (:1990-2013), and the janitor's `writer-attempts/` (:2419). WP-B3 scans `reader-pins/` and operation-store roots (no_readers.rs:470-495). Reservations, archive targets and operations live in the ops store. None classifies, counts or sweeps `{A}seed-origins/`, and the janitor refuses DisposableV1 prefixes outright (:2412-2417). Ruling 1's listing condition holds; the pin test is adequate.
- `ResolvedSeedOrigin::from_transfer` is `pub(in crate::server::tenant_provisioning)`, has no caller, and `for_test` is cfg(test). `VerifiedSeedAbsent` has private fields, no Clone, Default or Deserialize.
- Hash domains match ruling 3: `archive_target_sha256` = SHA-256(exact target bytes); policy digest = SHA-256(canonical Approval), golden-pinned; no `AuthorizedAbsent` is emitted.
- Verifier checks 1-9 of design section 5 are all present. Historical authentication uses `open_archive_ha_at(receipt.head)`. All five sources are re-read before success.
- `retain` follows the persistence table exactly: create-only, readback ETag, Conflict vs ReadbackMismatch, Pending(Readback). The legacy `/1` receipt bytes are unchanged (`legacy=true` keeps `write_receipt`).

## F1 (High, confirmed; pool 28357fb0): resume adopts a seed it does not own

Pool F1 is correct: request existence is used as ownership of the seed effect. There is also a second vector with the same root cause. The engine `seed()` (seed.rs:319-372) is create-or-adopt over the shared `{staging}/{seed_id}.vlite|.seed-receipt.json` namespace. A concurrent legacy run L that passed `legacy_preflight` before the request was durable therefore shares the same seed, and so the same lineage. If L wins `create_profiled`, P's retry passes `identity()` on lineage, so P can also adopt L's authority, claim and publication. P is blocked only when L's local `/1` receipt happens to occupy the shared local receipt path. No reordering of pristine checks closes this, because the adoption happens inside `seed()`.

### Required fix design (D-F1)

1. **Private approved seed namespace.** `S' = {staging}/{seed_id}.seed-absent-v1/` holds the approved engine database, the engine receipt and the local `/2` receipt.
   - Pass it as `staging` to `seed(...)`, to `publish_seed` (a `Publish` copy with `staging: &S'`), and to `write_local`.
   - The approved path never adopts, reads or writes the legacy top-level paths; it only checks that they are absent.
   - Consequence: the approved lineage always differs from any legacy seed's. A concurrent legacy authority or publication then fails `identity()` instead of being adopted.
2. **Ownership step**, after the request is created and read back, on every invocation:
   - `S'` is a real directory (`symlink_metadata`, not a symlink): resume inside it.
   - `S'` is absent: run the full pristine check again **after** the durable request (item 4 below). Any failure refuses `LegacyOrigin` and creates nothing. Otherwise `std::fs::create_dir(S')`, then `sync_directory(staging)`. `AlreadyExists` is accepted only if it is now a real directory, which means a concurrent approved run won.
   - `S'` exists but is not a directory, or is a symlink: refuse and preserve it.
   - Invariant: `S'` comes into existence only after a durable exact request and a post-request pristine check. Every seed effect inside it therefore postdates approval. Ambiguous request-plus-artifact states without `S'` stay refused.
   - The pool's retry reproduction stays a refusal: `LegacyOrigin` on the first run and on the retry.
3. **Fresh admission**, when no request exists: pristine as today, plus `S'` absent, before the request is written.
4. **Pristine (shared by 2 and 3)** must show all of the following. Unknown or unreadable is Pending, never absence.
   - The three legacy local paths are absent, and so is `S'`.
   - The authority is `Missing`.
   - This tenant root has no origin object other than the exact request.
   - **R2** (below) holds.

Tests: red-first on 61eb9eee, as assertion failures.
- **T-F1a.** The pool's `review_racing_legacy_seed_must_not_be_adopted_on_retry`, verbatim. Also assert:
  - no intent, authority or authorization exists;
  - the legacy artifacts are byte-identical;
  - `load` → `MissingAuthorization`.
- **T-F1b.** A legacy seed (the actual engine `seed(staging, ...)`) and/or a legacy authority created **after** the post-request pristine check:
  - the approved chain's `seed-receipt.json` equals `S'`'s engine receipt, and its lineage differs from the legacy seed's;
  - the legacy files are untouched;
  - a legacy authority created first makes the approved run refuse, and is never adopted.
  - Hook on an operation between the post-request pristine check and `seed`.
- **T-F1c.** Post-seed recovery inside `S'`:
  - a Put fault on `seed-receipt.json`, Before and After, then a rerun succeeds;
  - database, engine receipt and local `/2` are all under `S'`;
  - nothing is written at the legacy paths.
- **T-F1d.** `S'` pre-existing as a regular file, and as a symlink (`#[cfg(unix)]`):
  - on the fresh path, refused before the request;
  - with the request present, refused;
  - preserved in both cases.

Mutants (each must survive the old suite or be justified, and must be killed by the new one):
- MF1-1: approved path seeds in `staging`, not `S'`. Killed by T-F1a, T-F1b, T-F1c.
- MF1-2: skip the post-request pristine when `S'` is absent. Killed by T-F1a.
- MF1-3: accept a non-directory or symlink `S'`. Killed by T-F1d.
- MF1-4: create `S'` before the post-request pristine. Killed by T-F1a; argue equivalence if it survives.

## R2 (Medium): fresh genesis on a prefix with prior archive history

`pristine` treats `AuthorityError::Missing` as a genuinely fresh archive. Suppose the authority record of a previously used prefix is lost or deleted. A fresh-staging approved run then passes, and `ensure_owner` accepts the same installation. A new approved genesis is published beside the old unapproved sets, and C1 is issued for an archive with prior history.

The codebase already refuses this downgrade pattern for collection: "known managed history never downgrades on a later missing or re-created record" (cloud_backup.rs:2401-2425).

Required, inside pristine:
- `sets.owner()` is `None`;
- `sets.list()` has no sets and no tombstones;
- bounded `list_page` returns nothing for `{A}reader-pins/` and `{A}writer-attempts/`;
- `{A}seed-origins/v1/` holds no object other than this tenant's exact request.

Unknown is Pending; anything present is `LegacyOrigin`, before any write. S8 archives are fresh per run, so this does not affect the campaign.

Test **T-R2**, red on 61eb9eee:
- a legacy publish, then remove the authority record and the local files, then an approved run → `LegacyOrigin`, with no request written;
- parameterize over: owner only, sets only, a reader-pin object, a writer-attempts object, and another tenant's origin object.

## R3 (Low-Medium): transient failures reported as permanent refusals

All of these are safe but wrong to report. The operator sees 409 `seed_publish_receipt_mismatch` "...artifacts are preserved" where a rerun would succeed.
- `create_profiled(..).map_err(|_| LegacyOrigin)` turns `Unavailable` and `Unresolved` into `LegacyOrigin`.
- `pristine` and the new-intent authority read map every error to `Store`.
- `publication_error` turns every non-`cloud_store_*` error into `Publication`, including 503 guard and authority unavailability.
- `seed()` errors all become `ReceiptBinding`.

Required mapping:
- `Exists` → `LegacyOrigin`;
- `Unavailable` and `Unresolved` → `Pending` (Readback for the create, Unreadable for reads);
- for `ApiError`s, by status: 503 → Pending, 502 → `Store`, otherwise the specific refusal.

Test **T-R3**: a Put fault (Before) on `authority.json` gives `Pending(_)`, not `Refused(LegacyOrigin)`, and the rerun succeeds.

## R4 (Low-Medium): per-call verifier checks are not pinned

Only `binding.epoch` and a K1 reverify failure are tested (tests.rs:750-760). The following are never exercised by any test, so deleting any of them survives the suite:
- in the plan binding: the `writer`, `nonce` and `binding_generation` comparisons, and `route.binding_generation`;
- in the inventory: `desired != 0`, plus non-empty `old`, `successors`, `current`, `replacement`, `inflight` or `restores`.

The origin-versus-K1 checks (installation, scope, lineage, archive-target digest) are different: deleting one changes the error code, but no test asserts that code.

This is the authoritative per-call check WP-B4 relies on (design section 5, items 7-8).

Required, as one parameterized test, plus one mutant per deleted comparison:
- each binding field → `LiveBinding`;
- each origin field against K1 → `LiveBinding`, asserting that exact code (these checks run before `verify_chain`);
- each inventory field → `Configuration`.

## R5 (Low): fail before effect

`approved_publish` writes the local and remote `/2` receipts and the authorization, and only then runs `verify_chain`. Any predicate checked only there leaves a create-only tenant root that can never verify. Retries then hit `Conflict` forever. Before the first write, check:
- `bounded(target_bytes)` (the CLI also enforces it);
- that `input.config` equals the verifier's reconstruction, unencrypted with `{"mode":"empty"}`;
- that `published.seed_receipt_digest == seed_ref.sha256`, before `write_local`.

Build the `/2` receipt from `seed_ref.sha256`.

Test **T-R5**: change the local engine receipt to semantically equal, different bytes between retention and recovery → refused, with no local or remote `/2` and no authorization.

## R6 (nits)

- tenant_provisioning.rs:2959-2962: the new `pub(in crate::server) use ...AbsentSeedApproval;` sits between `SeedPublication`'s doc comment and the struct, so the doc now attaches to the re-export. Move the `use` above the comment.
- An oversize local engine receipt reports `MissingReceipt`: `read_regular_within` returns `None` for "larger than max". It should report `Capacity`.

## Process and evidence

- The disclosed red-first deviation is accepted with its oracle qualification. The fix must be red-first: T-F1a-d, T-R2, T-R3 and T-R5 each fail by assertion on 61eb9eee. R4 is mutant-qualified instead.
- Re-run M01-M23 on the fix SHA; they last ran on a pre-final snapshot. Add MF1-1..4, the R4 mutants and the R2/R3 mutants (drop each new check).
- Update `dd009-seed-publish.md`:
  - the approved local layout (`S'`);
  - the crash table (resume = `S'` present; otherwise a post-request pristine check);
  - the F1 race analysis;
  - the R2 precondition;
  - new red/green and mutant evidence.
- Write scope: unchanged WP-B1 facade files plus that doc. No engine (`seed.rs`) change is needed: `S'` is just a different `dir` argument to the unchanged engine.
- F2 (CLI) is S2's.

## Notes, not changes

- **N1, a WP-B4 obligation (S5):** `load_no_readers_authorization` returns the same `VerifiedSeedAbsent` type as the K1-bound per-call verifier. WP-B4 must feed `AuthorizedAbsent` only from `verify_no_readers_authorization`, never from the loader.
- **N2, behaviour change to document in the runbook:** legacy publication now lists `{A}seed-origins/v1/` first. Any origin object, including an orphan request from a refused approved attempt, permanently blocks legacy publication and recovery on that prefix. Create-only means there is no in-product cleanup. This is intended (no downgrade).
- **N3, for S3 and hold owners:** chain refs bind ETags. Any metadata or property write that changes the ETag of a `{A}seed-origins/` blob makes C1 permanently unverifiable, so holds must not touch that subtree.
- **N4:** the approved local files move under `S'`. A harness that reads the top-level `{staging}/{seed_id}.seed-publish-receipt.json` after an approved run must use the CLI's stdout receipt or `S'` instead.
