# Task B: DD-009 seed-publish correctness review

**Verdict: NOT PASSED.** Three Major findings were reproduced against unchanged production code in an isolated temporary copy. The existing selected tests pass: 27 library tests and all 32 `server_cli` tests. The additional six adversarial fixtures produce three passes and three failures. No Blocker or supported-production-path overwrite of a live writer was established. Passing the existing tests is not a clean correctness verdict.

## Scope and evidence standard

Reviewed checkout base **`e53f7c78`**, including pool `9d105054`, S5 `a813042f` and S2 `6988d6b7`. Task A was not reviewed. Paths and line numbers below refer to this checkout, not the temporary instrumented test file.

Normative/reference material inspected:

- `pool-briefs\dd009-review-e0-seed.md`, Task B and its severity definitions.
- `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md:2823-2839`, decision 23(c); `:2970-2995`, the twin-bootstrap addendum.
- `docs\HA-ACA.md:1377-1413`, publication procedure and refusal actions; `:1599-1600`, refusal-code rows.
- `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s2-image.md:576-636`, CLI order, admission and recorded tests.
- `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s5-prefix.md:2218-2245`, seed integration and transfer composition.
- `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-seed-publish.md:28-65`, facade recovery contract.

Here, **executed** means tests run on this worker. **Fixture-only** means additional tests appended only to an exported temporary copy, using the repository's in-memory stores and real production methods. Those are not Azurite, real crashes, or production-live-writer qualification. Static conclusions and unexecuted mutant predictions are explicitly identified.

## Findings

### B1 — Major: a successor writer with an existing recovery base is misdiagnosed as an abandoned seed claim

**Locations:** `src\server\tenant_provisioning\seed\bootstrap.rs:98-105`, particularly the writer check at `:101` preceding the base check at `:104`. Documented meanings/actions: `docs\HA-ACA.md:1403-1404`.

**Concrete scenario:** publish the seed at E=1; transfer it to E=2, freezing the seed head as `base`; let the disposable successor claim E=2; rerun seed-publish with the original staging inputs. This is a normal reachable authority history. The facade returns **`seed_publish_claimed`**, although this is not a seed publisher stopped before committing its head: the target has a recovery base and its successor owns the claim. The same branch applies after that successor publishes its own head, because `base` remains present.

The runbook says `seed_publish_base_present` means the authority has a recovery base. Its `seed_publish_claimed` row instead directs the operator to clear a supposedly headless seed claim with a transfer and retry seed publication. That advice does not describe this state and can provoke an unnecessary transfer of a successor writer. Seed-publish does refuse without overwriting anything; this finding is wrong classification/recovery guidance, not a demonstrated fencing bypass.

**Test that fails today, executed fixture-only:** `review_b_live_successor_with_base_refuses_base_present_not_abandoned_seed_claim`. It publishes, calls real `prepare_transfer`, claims the successor, asserts the base is present, and expects `seed_publish_base_present`. Actual result:

```text
left:  "seed_publish_claimed"
right: "seed_publish_base_present"
```

**Recommendation/trade-off:** give an existing recovery base precedence over the claimed-writer refusal, retaining `seed_publish_claimed` for the genuinely headless, base-free interrupted publication. Alternatively revise the public contract and actions explicitly, but the current runbook's headless-recovery advice must not be used for a live successor. The facade implementation record currently describes writer-first precedence, so resolve that inconsistency rather than treating all documents as already agreeing.

### B2 — Major: receipt reconstruction does not bind the published database to the seed's exact digest

**Locations:** `src\server\tenant_provisioning\seed\bootstrap.rs:214-249`, especially the acceptance predicates at `:227-237` and receipt construction at `:244`. Contrast the upload-time digest check at `:154-157`.

Recovery checks lineage, authority identity and the baseline's format/dimensions/zero live-record summary, but never compares the baseline database object's SHA-256 with `seed.database_digest`. It also does not require the head to be the unextended seed baseline. A seed receipt digest in the output is therefore not sufficient evidence that the head contains that seed.

**Concrete scenario:** publish seed A; simulate the documented crash-before-local-publication-receipt boundary by removing that receipt. Under the same authority claim, publish a second, fully valid HA baseline B: copy A, insert and delete one vector, close it, build its correctly bound recovery bundle/manifest, and publish with real `Sets::publish_ha`. B preserves the lineage, format, dimensions and zero live-record count, but its exact database digest and commit sequence differ. A seed-publish rerun using the untouched A staging artifacts **succeeds**, creating a receipt that binds A's seed-receipt digest to B's head, at sequence 2.

No raw authority, manifest or Published-record tampering was needed in this fixture: both publications passed the ordinary HA protocol. The missing local receipt is important; an existing original receipt would catch the different head by full receipt comparison.

**Reachability limitation:** the fixture deliberately exercises an additional publisher using the same valid claim. I did not establish that the supported disposable-server startup can obtain a base-free serving claim this way: it requires a transfer/base, which the facade then refuses. This is a proven facade-level false acceptance and missing exact-seed binding, not proof that the normal server CLI can become a concurrent E=1 live writer. That distinction is why this is Major rather than Blocker.

**Test that fails today, executed fixture-only:** `review_b_recovery_rejects_a_different_valid_empty_baseline`. Expected `seed_publish_receipt_mismatch`; actual `Ok(PublishReceipt)` naming the replacement set with `head.sequence == 2`.

**Recommendation/trade-off:** require the manifest database object digest to equal the verified seed receipt's database digest, and require an unextended baseline head (`index_sha256 == None` and the seed's baseline position). Preserve the legitimate same-head missing-receipt recovery and the E+1 retry after a headless transfer. Checking authenticated metadata is inexpensive; downloading payloads again would be a separate, stronger integrity guarantee and should not be implied by this recommendation.

### B3 — Major: an oversized Published record escapes the documented receipt-mismatch classification

**Locations:** `src\server\cloud_backup.rs:1468-1469` and `src\server\tenant_provisioning\seed\bootstrap.rs:203-211`. `StoreError::TooLarge` becomes generic `cloud_store_failed` at `src\server\cloud_backup.rs:161-165`.

**Concrete scenario:** a valid seed head was committed, but its local publication receipt was not written. The head's `sets/<set-id>/record.json` is subsequently malformed/expanded beyond the 1 MiB metadata limit. On rerun, the first bounded Published-record read returns `TooLarge`. Unlike a malformed record within the limit, this becomes **502 `cloud_store_failed`**, not **409 `seed_publish_receipt_mismatch`**. The report's recovery contract says invalid head/manifest metadata is a receipt mismatch; the runbook requires preservation/investigation for that condition (`docs\HA-ACA.md:1405`, `:1600`). A size-invalid persisted record is not a transient service refusal.

**Test that fails today, executed fixture-only:** `review_b_oversized_published_record_is_receipt_mismatch`. Publish, remove the local publication receipt, replace the Published-record bytes with 1,048,577 bytes, then expect `seed_publish_receipt_mismatch`. Actual:

```text
left:  "cloud_store_failed"
right: "seed_publish_receipt_mismatch"
```

**Recommendation/trade-off:** retain typed size-invalid metadata information through resolution, or map this bounded read to a corruption error before facade translation. Do not blanket-convert every `cloud_store_failed` to mismatch: actual storage failures must continue to propagate as availability/service errors. Authority-record corruption before facade identity admission remains a separate `writer_authority_invalid` case.

## Crash/failure boundary analysis

This table combines static control-flow inspection with the tests identified below. It is not a claim that every OS-level power-loss boundary was injected.

| Boundary reached before interruption | Persistent state and rerun behavior |
|---|---|
| Argument/configuration validation | No connection or seed. Invalid seed ID/decimal syntax is `invalid_arguments`; unsupported dimensions are `seed_configuration_unsupported`. |
| Connection or policy admission | No seed or remote writes. Bad/missing policy, foreign target, or missing disposable budget refuses. Constructing the connection precedes reading the policy but does not itself read the authority. |
| Seed database creation before seed receipt is complete | Partial/missing/mismatched seed artifacts remain create-only; rerun refuses `seed_artifact_unverified`, with no authority created. A fresh seed ID/directory is appropriate only while no authority is already bound to the old lineage. |
| Verified seed complete, authority absent | Rerun reuses the seed and creates the matching marked authority. |
| Authority created, before claim | Unclaimed `Recovering`, no head/base; matching rerun can claim. Unknown create outcomes use exact readback in `AuthorityStore::create_profiled`. A racing `Exists` is reread and identity-checked. |
| Guard refuses, before claim | Local verified seed and possibly the new unclaimed authority remain. Held guard yields `lifecycle_write_disabled`; invalid/unavailable guards fail closed. Nothing was claimed. |
| Claim committed, before owner/set/head | Writer claim remains, no head. Rerun refuses `seed_publish_claimed`; ordinary headless transfer clears it and permits a fresh claim/publication at E+1. |
| Owner marker or Staging set/object/manifest written, no authority head committed | Claim remains; partially uploaded or even Published-but-unreferenced sets can remain. Rerun still refuses `seed_publish_claimed`, never chooses the newest listed set. Headless transfer then retry is the documented recovery; retry uses a new set ID. |
| T lands while upload/publication is in flight | Old writer verification or the head CAS fails. Partial/unreferenced set objects may remain; they are not an authority head. An E+1 retry can succeed after the guard permits it. |
| Published record exists but head CAS result is unknown | Depending on exact readback, publication returns success or an authority error. A later rerun recovers an actually committed head; absent a committed head, the claim refusal/headless-transfer path applies. It never adopts a listed set as a substitute head. |
| Head committed, local publication receipt absent | Read-only receipt reconstruction, without another claim or remote publication. B2 limits the claim that it always reconstructs the exact seed's receipt. |
| Local publication receipt is torn, oversized, nonregular, or valid but different | Preserved; `seed_publish_receipt_mismatch`. No overwrite or repair-by-default. |
| Full receipt written, sync/printing fails or process exits before stdout is received | If receipt bytes and head still agree, rerun returns the same receipt. A torn file stays refused instead. A failed directory sync does not prove directory-entry durability. |
| A normal bootstrap transfer has produced a recovery base | Seed publication must not replace it. Unclaimed base refusal is correct; a claimed successor is misclassified as described in B1. |

Sources: `seed\bootstrap.rs:75-141`, `:203-288`; `seed.rs:318-442`; `authority.rs:294-362`, `:390-416`, `:445-480`; `cloud_backup.rs:1273-1299`, `:1346-1477`.

**Does every rerun automatically converge? No, intentionally.** An abandoned claim requires the documented headless transfer. Torn local artifacts/receipts are preserved and refused. After a head is committed, transferring does not make it an empty seed target again: the base survives. There is deliberately no documented automatic command to replace a torn/mismatched publication receipt; the action is preservation and investigation. This is a terminal manual-recovery condition, not automatic convergence. The code also leaves unreferenced archive artifacts; managed collection is deliberately non-destructive, so do not promise they are automatically cleared.

## Target safety, concurrent operators, and pending transfers

- **Different installation/scope/lineage/profile:** the facade compares all four before claim or recovery (`bootstrap.rs:58-70`, `:96`). Existing tests mutate each independently and preserve the authority. An unrelated local seed normally has a different lineage, so a separate staging directory is not an alias for an existing installation. A foreign archive owner is additionally refused by `ensure_owner`, although that check occurs after claim and may leave an abandoned claim.
- **Existing writer without a seed head/base:** refuses `seed_publish_claimed`. It cannot take a second claim. The real claim is conditioned on the authority ETag and exact unknown-result readback (`authority.rs:329-362`).
- **Existing published head:** success is intentionally possible for receipt recovery, not for republishing. A head/base-free serving seed claim is not the same thing as a proven live server. Normal disposable startup requires a recovery base (`writer_authority\disposable.rs:124-136`), and transfer retains that base. Thus no supported startup trace that lets seed-publish overwrite a live successor was established. B1 concerns its refusal code, and B2 concerns insufficient proof of the recovered head.
- **Pending transfer:** a held guard blocks a new seed claim. `Guards::hold` retires the authority version with a barrier, preventing a claim based on a pre-hold observation from sneaking through (`guard.rs:14-23`, `:268-280`; `authority.rs:419-442`). An already-claimed seed publisher can race T; T and its head CAS cannot both commit against the same authority version.
- **Receipt recovery during a pending transfer can return success.** Recovery is selected before the guard check and only reads remote state. The extra fixture `review_b_receipt_recovery_is_read_only_even_with_a_held_guard` confirms that it reconstructs the same receipt with a held guard, preserving the authority and guard. This is consistent with the documented guard-before-claim contract, not evidence that a new publication was admitted. A transfer after the recovery observation can also make the printed receipt historical; the output is not a continuing ownership grant.
- **Two operators with the same verified seed:** only one conditional claim can win. The fixture `review_b_competing_claim_loser_refuses_and_transfer_allows_epoch_two` injects the competing real claim immediately before the loser's PUT: loser gets `seed_publish_claimed`; headless transfer then rerun succeeds at E=2. A later invocation that observes the completed seed head can instead return the identical receipt. If operators concurrently create local seed files, the loser can first see `seed_artifact_unverified` for an incomplete local artifact; after completion it re-verifies rather than overwriting.
- **T during publication:** `review_b_transfer_during_upload_fences_publisher_and_rerun_uses_epoch_two` injects real T at the first data PUT. The old invocation returns `writer_fenced`, leaves no head, and rerun publishes at E=2. This was fixture-only, not an actual two-process or Azurite experiment.

## CLI, encryption, disclosure, and admission visibility

**Ordering, statically inspected and supported by executed tests:** flag allowlist/required arguments; 32 lowercase-hex seed ID; digits-only dimensions; `SeedPublication::new`; connect; `read_writer_policy`; `check_writer_target`; required disposable budget; `Admitted { revision: Some(now), ... }.capture()`; facade with `Guards::of(&authority.store)`; serialized receipt. See `writer_authority.rs:79-156`, `:170-234`, and `tenant_provisioning.rs:2923-2974`. Invalid installation/scope syntax is intentionally deferred to authority record validation; it can leave a verified local seed but not a valid new authority.

**Unencrypted construction is confirmed:** the adapter always uses `Encryption::None` with the fixed empty initialization manifest (`tenant_provisioning.rs:2943-2950`); the facade separately refuses an encrypted configuration before writes (`bootstrap.rs:76-78`). The ordinary CLI serving parser is bypassed by `authority` dispatch (`src\bin\vlite-server.rs:1751-1766`), so `VLITE_ENCRYPTION_KEY` does not encrypt this seed.

There is **no encrypted-policy mode** in `backup_policy::Policy` or `Target`; they deny unknown fields (`backup_policy.rs:78-112`; `cloud_backup.rs:246-266`). A policy containing an encryption field is rejected as `archive_policy_invalid` before seeding. A disabled or budgetless policy is also rejected. Existing encrypted HA manifests are not accepted as seed heads: manifest validation refuses `encrypted == true` (`cloud_backup.rs:832-835`) and recovery maps corruption to mismatch. Azure storage-side encryption is a different concern and is not controlled by this CLI.

**The literal statement "No environment variable is read" cannot be confirmed.** It is too broad in `dd009-s2-image.md:596`. The explicit connector does not use ambient `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` (`cloud_recovery.rs:255-266`), and ordinary server/encryption configuration is bypassed. However `azure::connect` calls `IdentitySource::from_env()` (`cloud_backup\azure.rs:92-96`), which reads `IDENTITY_ENDPOINT` and `IDENTITY_HEADER` (`:43-53`), even before auth selection. Managed-identity authentication intentionally uses those platform settings. This is static evidence, not an environment-read instrumentation test; distinguish explicit command configuration from the platform credential provider when documenting the guarantee.

**Disclosure review:** no secret/key/SAS/token/file-content disclosure was found in the inspected normal success/refusal paths. The printed object contains schema, seed-receipt digest, full writer ID, epoch and head; the writer ID is intentional. Flag errors use positions/names, not values (`gateway_mode.rs:1270-1303`); policy parse errors are fixed text (`backup_policy.rs:193-209`); authority errors are fixed mappings; seed artifact errors do not echo file contents. Cloud JSON parsing reports positions instead of values (`cloud_backup.rs:1106-1114`); transport errors omit URLs (`cloud_backup\azure.rs:383-396`), and HTTP error codes are bounded/sanitized (`:398-410`). Cloud object keys and OS error descriptions can appear, so this is not a claim of zero diagnostic metadata. The existing argument test's non-echo sentinel assertions passed. I did not fuzz every possible lower-layer error or inject token-bearing HTTP responses in this review.

**`Admitted` visibility:** the S2 diff in `backup_policy.rs:298-304` is visibility-only. A whole-source search found only one external constructor/capture use: this seed CLI at `writer_authority.rs:218`. The non-seed runtime constructors remain at `backup_policy.rs:1705` and `:2010`, capturing policy/revision from the same state update. No present non-seed caller was found bypassing admission or forging a revision as a consequence of this change. Visibility now permits server-subtree code to construct arbitrary `Admitted` values; it is not a type-level admission capability. Nevertheless `PolicyCapture` already has accessible fields, so `Admitted` privacy was not the sole security boundary. Do not claim that `capture()` itself validates admission: it only serializes/hashes/copies selected policy fields.

## Twin bootstrap and S5 composition

Static inspection of `tenant_provisioning\transfer.rs:240-306` confirms one authority observation checks the marker and installation/scope/lineage; `authority.names(target)` checks store/prefix. A `MarkedTarget` binds that observation to the tenant/target. The transfer reserve closure reserves the slot, checks lifecycle generation, and marks the profile in the same control-state CAS.

Executed existing tests:

- `dd009_only_the_transfer_reserve_sets_the_twin_and_nothing_unsets_it`: absent twin becomes Managed on reserve; classifier and `refuse_managed` protect it; cancel preserves it; a subsequent reservation keeps the twin bytes.
- `dd009_work_and_cancel_never_write_the_twin`: neither path recreates a removed twin.
- `dd009_a_published_seed_is_the_base_of_its_first_transfer`: E=1 seed becomes E=2 base, publisher is fenced, successor writes enabled, and seed rerun refuses the unclaimed base without remote writes.
- `dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`: an upload failure leaves the E=1 claim; transfer ends/releases headlessly; E=2 publication succeeds; a second transfer reaches E=3.
- `a_published_seed_is_the_base_a_disposable_writer_restores_after_the_transfer`: restores the actual empty three-dimensional seed through the disposable image path.

The unmarked/binding-mismatch assertions elsewhere in `transfer_verbs.rs:1235-1425` were inspected, not independently selected for execution here. No broader transfer/suffix correctness claim is made.

## Checks actually executed

Windows; `rustc 1.99.1`, `cargo 1.99.1`. Build output and the exported fixture tree were directed to task-specific temporary directories outside this checkout. No production source changes, commits, branch changes or pushes were made.

| Execution | Result |
|---|---|
| `cargo test --locked --features server,ha-fault-barriers --lib -- seed_publish` | **5 passed** |
| `cargo test --locked --features server,ha-fault-barriers --lib -- bootstrap_tests a_published_seed dd009_only_the_transfer_reserve dd009_work_and_cancel_never_write_the_twin` | **22 passed**, including all 17 facade tests |
| `cargo test --locked --features server --test server_cli` | **32 passed** |
| Exported temporary copy, unchanged production code, six extra tests: `cargo test --locked --features server,ha-fault-barriers --lib -- review_b_` | **3 passed, 3 failed**, exit 101; failures B1-B3 above |

The first temporary-fixture run contained five tests and produced 3 passes/2 failures; the final six-test run reproduced both failures and added B1. These are regression demonstrations, not passing validation or production-code mutants.

## Test gaps and mutant expectations

The three failing fixtures expose gaps in the current repository tests: base-plus-writer refusal precedence, exact seed-database binding during missing-receipt recovery, and oversized Published-record classification.

Additional **static predictions, not executed mutation results**:

| Candidate mutation | Why the reviewed seed-focused tests appear insufficient | Targeted regression test |
|---|---|---|
| Remove `record != &expected.record` from `recover` | Existing identity/manifest rewrite tests modify state before invocation, not between its two authority observations. | Advance to another valid same-seed head between the first authority read and resolver read; expect mismatch despite compatible identity/digest. |
| Replace the `create_profiled` `Exists` readback branch with immediate `writer_authority_exists` | Precreated-record tests enter through successful initial reads; they do not force a concurrent create after the Missing read. | Inject another matching create at the first create-only authority PUT; require normal race resolution rather than this undocumented refusal. Also test a foreign concurrent creator. |
| Drop publication-receipt file/directory synchronization | Tests inspect returned bytes and simulate torn files; they do not assert flush ordering or simulate actual filesystem power loss. | Add filesystem-operation spying/fault injection to verify write, file sync, close, directory sync, and refusal after each error. |

The repository records earlier SP1-SP9 and facade mutant kills. I did not re-run those mutation campaigns and do not count their historical results as checks executed here.

## Reproducing the failing fixtures

These are additions to the existing `seed\bootstrap_tests.rs` test module **in a temporary export only**; existing `Env`, `ID` and `PREFIX` helpers are reused. The following code is the substance of the three tests executed, with formatting condensed for the report.

```rust
#[test]
fn review_b_live_successor_with_base_refuses_base_present_not_abandoned_seed_claim() {
    let env = Env::new();
    env.run().unwrap();
    let seeded = env.authority.read().unwrap();
    let transferred = env.authority
        .prepare_transfer(&seeded, 1, &seeded.record.revision).unwrap();
    env.authority.claim(&transferred, 2).unwrap();
    assert!(env.authority.read().unwrap().record.base.is_some());
    env.refuse("seed_publish_base_present");
}

#[test]
fn review_b_oversized_published_record_is_receipt_mismatch() {
    let env = Env::new();
    let published = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    env.meta.set_raw(
        &format!("{PREFIX}sets/{}/record.json", published.head.set_id),
        &vec![b'x'; 1024 * 1024 + 1],
    );
    env.refuse("seed_publish_receipt_mismatch");
}

#[test]
fn review_b_recovery_rejects_a_different_valid_empty_baseline() {
    use crate::server::{admin, authority::Claim, recovery_bundle, webhooks};
    use cloud::{HaManifest, Manifest, Upload};
    let env = Env::new();
    let original = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let path = env.dir.path().join("another-baseline.vlite");
    std::fs::copy(env.dir.path().join(format!("{ID}.vlite")), &path).unwrap();
    {
        let mut db = Database::open(&path).unwrap();
        db.put(1, &[1.0, 0.0, 0.0], b"another baseline").unwrap();
        db.delete(1).unwrap();
    }
    let database = Upload::file(cloud::ROLE_DATABASE, path.clone()).unwrap();
    assert_ne!(database.sha256, env.seed().database_digest);
    let now = admin::now_ms() as u64;
    let detail = crate::maintenance::inspect_detail(&path).unwrap();
    let bundle = recovery_bundle::bundle(
        recovery_bundle::capture(
            &admin::AdminState::default(), &webhooks::Dispatcher::default(), now,
        ).unwrap(),
        "installation", detail.lineage, &database.sha256,
        env.policy.clone(), None, now,
    );
    let uploads = vec![
        database,
        Upload::bytes(cloud::ROLE_BUNDLE, serde_json::to_vec_pretty(&bundle).unwrap()),
    ];
    let observed = env.authority.read().unwrap();
    let (_, _, previous) = env.sets
        .resolve_ha_baseline(&env.authority).unwrap().unwrap();
    let manifest = HaManifest {
        schema: previous.schema,
        authority: previous.authority,
        manifest: Manifest::new(
            &cloud::new_set_id(now).unwrap(), "installation", now,
            &crate::maintenance::verify(&path).unwrap(), &detail,
            &uploads, env.policy.clone(),
        ),
    };
    let claim = Claim {
        writer_id: original.writer_id,
        epoch: original.epoch,
        revision: observed.record.revision,
    };
    env.sets.publish_ha(
        &env.authority, &claim, &manifest, &uploads, now, &|| Ok(()),
    ).unwrap();
    assert_ne!(
        env.authority.read().unwrap().record.head.as_ref(), Some(&original.head),
    );
    env.refuse("seed_publish_receipt_mismatch");
}
```

## Limits and recommendations

Optional **Azurite tests were not run**; no task-owned emulator endpoint was provisioned or used. No live Azure/ACA deployment, real two-process publisher race, actual power-loss/disk-full crash injection, full library suite, clippy/MSRV matrix, fuzzing, or exhaustive mutation campaign was performed. Payload disappearance/corruption after original upload was not dynamically tested: receipt recovery resolves authenticated metadata, not a fresh download of every payload. The review therefore does not qualify those guarantees.

Fix B1-B3 with focused regressions before treating receipt recovery/refusal behavior as validated. Keep the current CAS/fencing and preserve-on-mismatch behavior. Clarify the managed-identity environment exception and the runbook's distinction between receipt recovery and permission to publish/serve; the section's opening at `docs\HA-ACA.md:1379` also predates the now-present command wrapper. The required local checks completed, but the reproduced failures mean the requested correctness validation did not pass.
