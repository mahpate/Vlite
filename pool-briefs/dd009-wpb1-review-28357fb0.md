# DD-009 WP-B1 correctness and crash-consistency review

**Disposition: changes required.** Two defects were reproduced: an approval-request retry can adopt a seed created before that request, and the production malformed-target path does not return Amendment 1's exact refusal text. The existing targeted suites pass; neither result establishes that the approval chronology is sound.

**Validation status: INCOMPLETE for Unix-only execution and production integration.** This review ran the requested Windows targeted suites in both feature configurations. Unix-only tests could not run on this Windows worker. WP-B4's actual M19 projection and M24 bridge remain outside WP-B1 and were not run. No production C1-C6 or IAM qualification is claimed.

## Scope and sources

Reviewed checkout HEAD `61eb9eeeee493732bc0d8c1b72f9c9290b816bc7`, against parent `8c422bb1`: 11 changed files, 2,510 insertions and 87 deletions. Production code was inspected in this checkout; reproduction tests were added only to an external `git archive` copy. Only this report was created in the checkout. No commit, branch switch, or push was performed.

Normative inputs:

1. `docs/projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md:3414-3441`, especially C1 at line 3432 and C2-C6 at lines 3433-3437.
2. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md:81-196`: approved records, ordering, recovery, provenance, prefix-listing prerequisite, and Amendment 1 target binding. Its implementation-evidence section, lines 198-300, was read as historical implementation evidence, not as this review's executed results.
3. `git show a830a13d0655e78696e928b73abb91714021f37a:pool-briefs/dd009-wpb1-implement.md`, including Amendment 1: no backfill; one restricted production origin constructor with no WP-B1 production caller; exact target consistency refusal; no `WriterAuthority` field or `connect` change.
4. The referenced design brief at the same commit, `pool-briefs/dd009-wpb1-design.md`, sections 3-6, supplied the detailed persistence, crash/retry, and verifier contracts. In particular, its section 4 requires an ambiguous race to refuse rather than infer authenticated origin ownership.

All implementation file/line citations below refer to `61eb9eee`, not to the line-shifted external reproduction copy.

## Findings

### F1 — High: a failed fresh-admission check becomes an approved resume on retry

**Location:** `src/server/tenant_provisioning/seed/no_readers_authorization.rs:445-458`, particularly the request retention at line 454 and the `if fresh` guard around the second `pristine` check.

The request is persisted before the second pristine check, but the result of that check is not retained. If a valid, unapproved engine seed appears after the initial pristine check and before the request put, the first invocation correctly returns `Refused(LegacyOrigin)`. It nevertheless leaves an exact approval request behind. On the next invocation, `fresh` is false, both pristine checks are skipped, and `seed(...)` verifies and adopts the pre-request seed. The facade then creates the intent, authority, publication and authorization. The genesis verifier accepts that chain.

This is not a missing-hash or missing-record problem: all five retained records exist and are mutually consistent. The defect is that the retained request no longer proves approval preceded the seed effect. It violates the no-retrofit requirement and C1's authentic approved genesis. It requires a concurrent seed effect in the same staging/seed-ID namespace; the reproduction uses the actual unchanged engine `seed` function, not fabricated receipts or modified production code.

Observed deterministic ordering:

```text
initial pristine check passes
unapproved engine seed is created
approval-request.json is created and read back
second pristine check refuses
explicit retry adopts the request and the older seed
authorization is written; genesis verification succeeds
```

**Recommendation:** make approved resume depend on durable, exclusive ownership of the seed effect, rather than request existence alone. A first-attempt refusal or crash must not leave a request that later legitimizes a pre-request seed. The ownership/exclusion mechanism must cover competing seed producers, or ambiguous request-plus-local-artifact states must remain refused. Simply moving the check leaves a race; unconditionally requiring pristine state on every resume would instead abandon the documented valid post-seed recovery path. Add the retry reproduction below to the regression matrix.

### F2 — Low: malformed target bypasses Amendment 1's exact refusal

**Location:** `src/server/writer_authority/seed_publication.rs:99-102`.

The approved command calls `connect(...)?` before invoking `bind_target`. A stable malformed target file therefore fails inside unchanged `WriterAuthority::connect`, through `cloud_recovery::read_target`, and its diagnostic is propagated unchanged. `bind_target`'s unparseable-input unit test does not exercise this production command path.

For a target file containing the single byte `{`, the actual refusal was:

```text
invalid_target: the target file is not a valid target (line 1, column 1): it must be the policy's target object with only its documented fields
```

Amendment 1 requires exactly:

```text
invalid_target: the authority target could not be read consistently
```

The input still fails closed before seed/evidence writes; this finding concerns the required observable contract, not unauthorized publication. The underlying diagnostic originates at `src/server/cloud_recovery.rs:192-217`, and `WriterAuthority::connect` forwards it at `src/server/writer_authority.rs:350-351`.

**Recommendation:** enforce the required target-refusal normalization in the approved seed command, including target-specific failures returned by `connect`, without changing `connect`, legacy behavior, or unrelated credential/store errors. Add a command-level test using the real connector, rather than only testing the pure helper.

## Executed reproductions

Both reproductions compiled and failed on assertions in an external archive of the exact reviewed commit. Production source in that copy was unchanged; only the two existing test files received additional tests. The object-store scheduling in F1 is fixture-based; F2 executes real local-file target parsing with `WriterAuthority::connect`, and makes no live cloud request.

External setup, in PowerShell:

```powershell
$root = Join-Path $env:TEMP 'dd009-review-ad51c6ac'
$copy = Join-Path $root 'repro'
New-Item -ItemType Directory -Force -Path $copy | Out-Null
git archive --format=tar --output="$root\base.tar" 61eb9eee
tar -xf "$root\base.tar" -C $copy
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:TEMP = $root
$env:TMP = $root
```

### F1 test

Add within the external copy's existing `src\server\tenant_provisioning\seed\no_readers_authorization_tests.rs`, using that module's existing helpers:

```rust
#[test]
fn review_racing_legacy_seed_must_not_be_adopted_on_retry() {
    use cloud::fake::Op;
    let env = Env::new();
    let staging = env.dir.path().to_path_buf();
    let seed_id = env.input().seed_id.to_owned();
    let config = env.input().config.clone();
    env.meta.hook(Op::Put, "approval-request.json", move || {
        seed(&staging, &seed_id, &config, None).unwrap();
    });
    let first = run(&env);
    eprintln!("first invocation = {first:?}");
    assert_code(first, Code::LegacyOrigin);
    assert!(env.meta.raw(&names("seed/", TENANT)[0]).is_some());
    let retry = run(&env);
    eprintln!("retry succeeded = {}", retry.is_ok());
    eprintln!("genesis verifier accepted = {}", load(&env).is_ok());
    assert_code(retry, Code::LegacyOrigin);
}
```

The existing fake-store hook runs **before** the matching put (`src/server/cloud_backup.rs:2676-2679,2722-2750,2794-2795`), so the seed in this schedule predates durable approval retention.

### F2 test

Add within the external copy's existing `src\server\writer_authority\seed_publication_tests.rs`:

```rust
#[test]
fn review_malformed_target_requires_exact_consistency_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    std::fs::write(&target, b"{").unwrap();
    let values = BTreeMap::from([
        ("--tenant-id", OsString::from("11111111111111111111111111111111")),
        ("--approve-no-readers", OsString::from("absent-v1")),
        ("--target-file", target.into_os_string()),
        ("--installation-id", OsString::from("installation")),
        ("--scope-id", OsString::from("scope")),
        ("--archive-policy-file", dir.path().join("unused-policy.json").into_os_string()),
        ("--staging-dir", dir.path().as_os_str().to_owned()),
        ("--seed-id", OsString::from("0123456789abcdef0123456789abcdef")),
        ("--dimensions", OsString::from("3")),
    ]);
    let error = command(values, WriterAuthority::connect).unwrap_err();
    eprintln!("actual refusal = {error}");
    assert_eq!(error, INCONSISTENT);
}
```

Focused command, from the external copy:

```powershell
cargo test --locked --features server --lib -- tests::review_racing_legacy_seed_must_not_be_adopted_on_retry tests::review_malformed_target_requires_exact_consistency_refusal --nocapture
```

Observed output, with thread IDs and external-copy line numbers omitted:

```text
running 2 tests
actual refusal = invalid_target: the target file is not a valid target (line 1, column 1): it must be the policy's target object with only its documented fields
assertion `left == right` failed
  left: "invalid_target: the target file is not a valid target (line 1, column 1): it must be the policy's target object with only its documented fields"
 right: "invalid_target: the authority target could not be read consistently"
test server::writer_authority::seed_publication::tests::review_malformed_target_requires_exact_consistency_refusal ... FAILED
first invocation = Err(Refused(LegacyOrigin))
retry succeeded = true
genesis verifier accepted = true
expected LegacyOrigin
test server::tenant_provisioning::seed::no_readers_authorization::tests::review_racing_legacy_seed_must_not_be_adopted_on_retry ... FAILED
test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 3687 filtered out; finished in 0.09s
```

Exit code: **101**, from compiled behavioral failures, not compiler errors. An earlier broader `review_` selector also ran these two failures plus 29 existing passing tests: **29 passed, 2 failed, 3658 filtered out**. The focused run above removes that incidental selection.

## Properties found correct

These are bounded source/test observations, not an overall approval. F1 qualifies the chronology property; F2 qualifies the exact-refusal property.

| Property | Evidence and result |
|---|---|
| Explicit, versioned admission | `writer_authority/seed_publication.rs:27-50,58`: the two flags are required together; tenant grammar and exactly `absent-v1` are checked before connect. No desired-count or default approval path. Both seed and CLI approval-pair tests passed. |
| C1 identity fields and acyclic graph | `tenant_provisioning/seed/no_readers_authorization.rs:146-212,430-554`: intent and `/2` receipt bind tenant, actual lineage, installation/scope/seed, locator, raw target digest and explicit approval. Authorization references every prerequisite; earlier objects do not reference authorization. This ensures structural completeness, not the chronology disproved by F1. |
| Strict new records; original engine receipt retained | Same file `:214-234,460-469,684-698`: fixed struct order, unknown-field rejection, canonical byte equality and 64-KiB bounds; original strict engine `/1` receipt is copied without canonicalizing away its LF. Independent canonical/hash goldens passed. |
| Legacy publication wire separation | `seed/bootstrap.rs:28-36,282-288,293-336`: `/1` has its original fields and newline/parsed-equality local recovery; approved mode suppresses this writer and writes the separate strict `/2`. `b1_legacy_seed_bytes_unchanged_and_not_authorized` passed. The entire legacy path is not literally unchanged: it now has the deliberate origin-prefix preflight discussed below. |
| Restricted trusted-origin construction | `no_readers_authorization.rs:565-594`: exactly one production constructor, `from_transfer`, is `pub(in crate::server::tenant_provisioning)`; the alternative is `#[cfg(test)]`. Repository search found no production call. Fields are private and the type is not deserializable. `unavailable_origin` at lines 638-640 provides `Unsupported(TenantProvenance)`; no WP-B4 adapter is enabled. |
| Requested target-binding checks | `writer_authority/seed_publication.rs:8-25,88-103`: approved calls bracket connect with bounded reads, require byte equality and parsed `Target == authority.target`, and retain the original bytes for hashing. Helper tests cover unequal bytes, unequal retained target, missing/malformed/oversized input, and exact digest. Command-level malformed-target text fails as F2. |
| No authority layout/connect change | Parent diff of `writer_authority.rs` contains only module declaration, flag/usage changes, dispatch, and extraction of the old seed command. No `WriterAuthority` field, literal, accessor, or `connect` implementation was changed. |
| Create-only evidence and lost acknowledgments | `no_readers_authorization.rs:250-303`: all five writes use the same helper and `Cond::Create`; success/conflict/unknown put outcomes require exact bounded readback with nonempty actual ETag. Unequal bytes refuse; missing or transient readback is pending. Existing exact objects are reread and adopted, not rewritten. Relevant create/readback tests passed. |
| Full retained chain required by verifier | Same file `:655-786`: all five fixed paths must be readable, strict schemas/approval and repeated identities must match, every referenced name/hash/ETag must match. Missing records, foreign paths, mismatched fields, malformed schemas and stale references were exercised by passing tests. No local or legacy fallback supplies missing genesis evidence. |
| Historical publication, not today's snapshot | Same file `:786-828`; `cloud_backup/archive.rs:445-510`: verifier opens the receipt's exact head and checks Published/manifest metadata, writer/epoch, stable identities, V5 empty baseline, no index, seed database digest and reconstructed config. It does not substitute current authority for genesis. Historical-publication tests passed, including verification after current authority removal. This is metadata/hash-chain authentication through the existing archive API, not a fresh download of every historical payload. |
| Live binding and hash domains | `no_readers_authorization.rs:851-899`: per-call verification reverifies K1, checks stable archive digest, identity/claim/nonce/generation, exact plan authorization ref and Approval-derived policy digest. It rejects nonzero desired count or reader memberships; zero alone is insufficient. The successor/K1 test passed with distinct stable-archive and claim-specific hashes. No `AuthorizedAbsent.target_sha256` projection exists here. |
| Closing evidence rechecks | Same file `:829-833`: all five retained objects must still have identical bytes/ETags before success. The source-change/reentry fixture passed. This detects observed changes; it is not an atomic snapshot or historical IAM proof. |
| New subtree does not enter existing strict listings | `cloud_backup.rs:1663-1668,1989-2013,2418-2419` scopes listings to `sets/`, `reader-pins/`, or `writer-attempts/`. `reader_apply/no_readers.rs:469-494` scopes scans to pin/materialization/target/operation child roots. `tenant_provisioning.rs:1012-1026` and `tenant_provisioning/archive_target.rs:217-218,434-436` use operation-store child roots. Writer-authority direct list calls are test-store forwarding. The subtree-isolation test passed. |

Paths in this table without a leading `src/server/` are relative to that directory.

**Legacy qualification:** `seed/bootstrap.rs:80-81` now calls `legacy_preflight`, which lists `{A}seed-origins/v1/` and refuses if any object or continuation marker exists (`no_readers_authorization.rs:319-327`). This is documented anti-downgrade behavior, not an unchanged network/permission contract. The `/1` wire protocol remains unchanged, but ordinary seed publication now also needs a successful prefix listing, even on a previously empty origin namespace. Qualify that permission requirement for deployments; no live IAM check was performed here.

## Durable-write and recovery analysis

The following follows the production call chain. “Exercised” means the existing in-memory/local fixture tests ran in this review, not that power loss was injected into Azure or a physical filesystem.

| Durable boundary / interruption | Recovery behavior and evidence |
|---|---|
| Before request | Fresh path checks local database, engine/publication receipts, authority, and other origin objects. Existing artifacts refuse. Exercised by anti-retrofit tests. The race across request retention is F1. |
| Request put / lost reply | `retain` checks exact readback before seeding. Unknown-without-readback is pending; an explicit retry can adopt the exact request. Exercised for all five evidence leaves. An abandoned request cannot presently distinguish the F1 race from a legitimate approved resume. |
| During seed database/engine receipt creation | Existing engine writes the database, flushes it, syncs the directory, then create-writes/syncs the LF-terminated receipt and directory (`seed.rs:340-390`). A torn or mismatched artifact is preserved/refused, not repaired. Torn-seed fixtures passed. |
| Retained engine receipt, before intent | Exact receipt bytes are retained before intent construction (`no_readers_authorization.rs:460-486`). A valid request-backed engine seed can resume and finalize intent; unequal existing evidence conflicts. |
| Intent, before authority | Exact intent retention/readback precedes authority create (`:488-507`). A new intent refuses a preexisting authority; an already retained identical intent permits ordinary creation/recovery. Request/intent readback-order tests passed. |
| Authority creation / claim | Existing authority implementation uses create-only initial creation and conditional claim; unknown results require exact-byte readback (`authority.rs:296-366`). The approved path invokes normal guard/identity checks and one claim through `bootstrap::publish_seed`. |
| Claimed, before successful head | The ordinary baseline sequence creates owner, Staging record, database/bundle objects, manifest, Published record, then conditionally advances authority head (`bootstrap.rs:132-156`; `cloud_backup.rs:1394-1533`). A partial archive without head cannot be used as approval; rerun refuses the held headless claim rather than inventing another claim. Fixture coverage includes a failed object upload. Managed headless-transfer recovery is not implemented by WP-B1. |
| Head CAS / lost reply | Existing authority head CAS resolves unknown outcomes through exact readback (`authority.rs:391-420`). On retry, a current unextended seed head is recovered and verified without claiming or republishing (`bootstrap.rs:108-109,238-289`). |
| Head, before local `/2` | Approved path constructs `/2` only after ordinary baseline recovery (`no_readers_authorization.rs:508-526`). Existing local `/2` requires exact bytes; new write is exclusive, followed by full write, file sync, directory sync, and bounded readback (`:345-384`). Torn/oversized/nonregular local-receipt fixtures passed. |
| Local `/2`, before remote `/2` | Remote receipt is retained next, using the same immutable byte sequence (`:526-527`). Missing receipt/auth reconstruction while the authority is still the seed head was exercised without a new claim. |
| Remote `/2`, before authorization | Authorization is built with actual retained refs and is written last (`:528-544`). A changed prerequisite cannot silently update the fixed graph: exact bytes/ETags must agree. |
| Authorization, before reply / explicit retry | Authorization readback is followed by full genesis verification before success (`:544-554`). Existing current-seed retries preserve the authority and receipt. After a later transfer the read-only loader can verify retained historical genesis; the publishing facade itself still requires recoverable current seed state and is not a general post-transfer repair tool. |

Structurally, a missing prerequisite cannot yield a verified approval: the verifier requires all five retained records and the exact historical publication metadata. That conclusion does **not** establish authentic before-effect approval: F1 produces a complete verifying chain with the wrong seed/request ordering.

File sync is real for local files; `cloud_recovery::sync_directory` is Unix directory sync and a Windows no-op (`cloud_recovery.rs:368-374`). The Windows results therefore do not establish Unix directory durability or power-loss behavior. This is an existing platform boundary, not a new WP-B1 change.

## Checks actually executed

Environment: Windows, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo 1.99.1 (5f94df478 2026-08-27)`. For all Cargo test runs, `CARGO_TARGET_DIR` was the task-specific external `%TEMP%\dd009-review-ad51c6ac\target`, `CARGO_PROFILE_TEST_DEBUG=0`, and runtime `TEMP`/`TMP` were redirected to the task directory. The original checkout was not used for build output or reproduction fixtures.

| Check | Executed result |
|---|---|
| `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority server::reader_apply::closure` | **355 passed, 0 failed, 0 ignored, 3332 filtered out**; exit 0. Test execution 36.75 s. |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::tenant_provisioning::seed server::writer_authority server::reader_apply::closure` | **403 passed, 0 failed, 0 ignored, 3332 filtered out**; exit 0. Test execution 37.25 s. |
| External-copy focused reproduction command above | **0 passed, 2 failed, 0 ignored, 3687 filtered out**; exit 101; both intended assertions failed after successful compilation. |
| External-copy initial broader `review_` selector | **29 passed, 2 failed, 0 ignored, 3658 filtered out**; exit 101. |
| `cargo fmt --all -- --check` in the original checkout | Passed, exit 0. |
| `git diff --check` in the original checkout | Passed, exit 0. |

Unique passing tests by requested filter prefix:

| Filter | `server` | `server ha-fault-barriers` |
|---|---:|---:|
| `server::tenant_provisioning::seed` | 151 | 151 |
| `server::writer_authority` | 135 | 183 |
| `server::reader_apply::closure` | 69 | 69 |
| Total | 355 | 403 |

The seed prefix also selects the sibling `seed_tests` module. Counts deduplicate the capacity test's nested subprocess output; the top-level Rust test summaries above are authoritative. The reviewed documentation's older 350-test result was not substituted for this run's 355.

Static inspection consisted of the 11-file diff, the cited PRD/design/brief/evidence, production call paths through seed/authority/archive/enrollment, constructor/caller search, and the existing prefix-listing sites. It was not live deployment or cloud crash testing.

## Not run, uncertainty, and boundaries

- **Unix-only execution: INCOMPLETE.** This worker is Windows. In particular, `b1_local_symlink_receipt_is_preserved_and_refused` (`no_readers_authorization_tests.rs:945-958`) and `b1_non_utf8_approval_refuses_before_connect` (`seed_publication_tests.rs:113-122`) are compiled out, as are Unix permission/mode branches in the selected seed/writer suites. The corresponding Windows invalid-UTF-16 test did run. Linux CI results were not queried or inferred.
- **Exact M19 projection: not run, WP-B4 ownership.** WP-B1 returns `VerifiedSeedAbsent` and has no `AuthorizedAbsent.target_sha256` output. The live-K1 hash-domain fixture ran successfully, but that is not execution of WP-B4's erroneous-return mutant. The existing evidence section explicitly distinguishes its earlier WP-B1 boundary variation from the actual projection.
- **M24 / production drain-holds bridge: not run, WP-B4 ownership.** No production Transfer provenance adapter or bridge is present in this work package. Constructor visibility and lack of production callers are established statically, not through an enabled adapter.
- **Other implementation-brief checks not repeated:** full library suite, workspace/all-target/all-feature Clippy, API-reference script, and M01-M23 mutation campaign. Their earlier recorded results were read but not treated as this review's validation. The two new regression reproductions are not a rerun of that mutant campaign.
- **Live Azure/IAM and physical crash qualification: not run.** The write/retry/crash results are local-file and existing in-memory fault fixtures. No credential, tenant, route, ARM resource, control-state or shared machine configuration was changed.
- **Read bracketing is bounded observation, not an atomic snapshot.** Exact-byte bracketing, retained-target equality and closing evidence reads were inspected/tested at their documented boundaries. Unobserved ABA filesystem/store schedules are not exhaustively excluded by these checks. The semantically equal rewrite/restoration residual described in Amendment 1 remains applicable.
- **C2-C6 are not established by this C1 package.** In particular, empty inventories do not establish absent genesis, production C4 remains NOT PASSED, and the future adapter must preserve custody, provenance, drain, archive holds and the correct K3 target-hash domain. F1 must be resolved before treating this producer as a sound authentic-genesis source.

The external archive, generated build/test artifacts and task-local logs were removed after the runs completed; the reproduction code and decisive outputs are retained above so the findings do not depend on those temporary paths. Report delivery was checked for nonempty, valid UTF-8 content below the 1-MiB limit, separately from the behavioral validation results.
