# Managed encrypted writer profile, installer-enabled: generation vs. create submission vs. installed ACA writer

**Pinned commit:** `d7aff29ad0d54a80ab504567a495db9c5064f239` (HEAD of this checkout)
**Scope:** research and report only. No product code, keys, live services, permissions or fixtures were changed or used.
**Verdict:** You can generate a profile that the Rust create submission **accepts**, the seed path **seeds**, and `deliver-writer-key` **would send**. Its main writer container **cannot start**, so real dispatch cannot produce a serving writer at this commit. I found three hard contradictions (C1–C3) and three softer gaps (C4–C6), listed below. C1 was confirmed by running the built binary.

Validation status: the offline checks I ran all passed (see §6). The Linux-only custody and installer suites could not run on this Windows worker. They are listed as **not run**, and I make no pass claim for them.

---

## 1. What "existing profile generation" is today

No product generator exists for a create `writer_profile`. The only "generation" is spread across test helpers and one offline CLI verb:

| Piece | Where | What it produces | Gap |
|---|---|---|---|
| Operation ID, bound app names, seed key reference | `vlite-server tenant-deployment app-names` (`src/server/tenant_provisioning/admin.rs:3348-3389`) | `operation_id`, `apps.<label> = <label>-<16hex>` (`aca::bound_app_name`, `aca.rs:996`), `seed_key_reference = s<16hex>-g1@<op>` (`aca.rs:975`) | Names only. It emits no body. |
| Pinned seeded launch | `seed_tests::create::launch` (`src/server/tenant_provisioning/seed_tests.rs:341-370`) | `command`, the 14-arg `args`, `env=[VLITE_ENCRYPTION_KEY_HEX secretRef]` | Test-only |
| Installer pair | `aca::seed_install_volume` / `aca::seed_install_init` (`aca.rs:1053`, `1066`), used by `seed_tests::create::installer_for` (`seed_tests.rs:585-596`) | `seed-install` init container plus the bundle Secret volume, with `/data` as an AzureFile volume | Product functions, but nothing composes them into a profile |
| Full encrypted create request | `admin/tests/custody.rs:11-42` (`request_with`) | Profile with `seed_configuration`, `launch()`, a verified `storages/tenant-data`, `archive_target` with `deployment_id`, `secret_versions=[ref]`, and `{"mode":"empty"}` init | Writer is named `containerApps/writer`, which is **not** operation-bound. The real `KeyDelivery` refuses it with `create_name_unbound` (`arm.rs:1565-1569`). |
| Bound-name installer body | `arm.rs:7071-7092` (`installer_body`) | Bound name plus the installer | Not the pinned launch. No storage or archive target. |
| HA writer template | `deploy/azure-container-apps/ha/templates.ps1:526-737` | The real runnable HA writer: Secret volume projections, `--token-file`, `VLITE_HA_PROJECTION_*` | Not a create profile. `secret-materialization.ps1:234-236` refuses any linked create with `writer_key` (`secret_materialization_encrypted_projection_unproven`). |

## 2. How to generate an ACCEPTABLE operation-bound installer-enabled profile

These are the gates, in submission order: `Profile::validate_submission`, then `writer_input`, `build`, `validate_inventory`, `seed_config_from`, `seed_launch` and `seed_key_binding` (`aca.rs:405-437`, `481-577`, `718-859`, `861-900`). After that come archive-target identity, custody and delivery.

1. **Operation ID first.** Run `app-names --key <idempotency key> --labels writer [--principal <actor>]` to get `op`, the writer name `writer-<16hex>`, and the reference `s<16hex>-g1@op`. Submit with the **same key and principal** (`Operations::operation_id(principal,key)`), because the CLI and REST surfaces differ.
2. **Document schema** (`aca.rs:295`, `deny_unknown_fields`). It holds exactly `resources[]` and `seed_configuration = {"dimensions": n, "encryption": {"mode": "secret_reference", "secretRef": "<ref>"}}`.
3. **Inventory** (`validate_inventory`, `aca.rs:884`; `configured_destination`, `seed.rs:1057-1088`):
   - exactly one `owned` container app at `.../containerApps/writer-<16hex>`;
   - exactly one `verified` `.../managedEnvironments/<env>/storages/<name>` whose environment equals the writer's `properties.environmentId`;
   - the request's `resources` must equal this set (case-insensitive, no duplicates).
   - The operation may own only apps, never a singleton (`aca.rs:520-528`).
4. **Init.** The initialization content must be exactly `{"mode":"empty"}` (`seed.rs:136-152`).
5. **Secret versions.** The reference must occur **exactly once** in `secret_versions` (`aca.rs:861-882`).
6. **Writer body:**
   - `location`.
   - `properties.environmentId` only. Delivery refuses a body that also states `managedEnvironmentId` (`custody.rs:2591-2594`).
   - `configuration.activeRevisionsMode = "Single"` (`aca.rs:1628-1632`). **No** `configuration.secrets` (`delivery.rs:356`).
   - No `vlite-tenant` tag.
   - An optional `identity` must name one of the bound `archive_target.writer_identities` (`archive_target.rs:255-300`).
7. **Main container** (`seed_launch`, `aca.rs:718-859`):
   - one container named `vlite`;
   - image `repo@sha256:<64hex>`;
   - `command ["/usr/local/bin/vlite-server"]`;
   - `args` exactly `["/data/vectors.vlite","--serve-mode","writer","--bind","0.0.0.0:8080","--allow-remote","--gateway-trust-file","/run/vlite/trust.json","--durability","full","--authority-target-file","/run/vlite/archive-target.json","--archive-policy-file","/run/vlite/archive-policy.json"]`;
   - `env` holding `VLITE_ENCRYPTION_KEY_HEX` with `secretRef = <ref before '@'>`, plus optionally `RUST_LOG` and `VLITE_SLOW_QUERY_MS` values. `VLITE_AUTH_TOKEN` is admitted here but refused by delivery; see C1.
   - `resources {cpu, memory}`;
   - `volumeMounts` limited to `/data` (required by the installer) and optionally `/run/vlite`, never the `seed-install` volume.
8. **Installer** (`aca.rs:1066-1141`):
   - `volumes = [{data AzureFile storageName <name>}, seed_install_volume(op)]`;
   - `initContainers = [seed_install_init(op, main)]`, generated and byte-exact (same image and resources, args `tenant-deployment seed-install --operation <op>`, key env, `/data` plus `/run/vlite-seed`);
   - no other Secret volume or init container.
   - Delivery also requires that every other volume is `AzureFile` or `EmptyDir` (`delivery.rs:357-369`), and that the body's `secretRef`s are exactly `{key, key, bundle}` (`delivery.rs:345-355`).
9. **Archive policy** (runtime file, not profile). Use the shape from `New-VLiteHaWriterArchivePolicy` (`templates.ps1:456-504`). Its `target` must equal the authority target (`writer_authority.rs:365-371`), and no `disposable_writer` member is allowed for a legacy writer.
10. **Bootstrap.** Accept under a locked admin directory, which provides custody; without it the create fails with `seed_key_custody_unproven` (`custody.rs:47-55`). Then reserve, run `seed-writer` (`admin.rs:2731-2770`) and `deliver-writer-key` (`admin.rs:2618-2700`). Delivery needs a live-proven isolation boundary plus actuator, otherwise it fails with `create_primitive_unproven` (`arm.rs:1489-1495`, `worker.rs:192-232`). The worker never dispatches an encrypted create: `seed_gate` fails with `seed_key_provenance_unproven` (`aca.rs:1985-2003`).
11. **Runtime** (what the installed main needs, from `vlite-server.rs`): exactly one token source (`:709-718`), a readable gateway trust file plus its control target and public keys, an authority target and policy, the key in env, and an authority record whose lineage equals the seed lineage (`writer_authority.rs:461-482`).

Schematic of the acceptable shape (placeholders only, not a fixture):

```json
{"resources":[
 {"id":"/subscriptions/<sub>/resourceGroups/<rg>/providers/Microsoft.App/containerApps/writer-<16hex>","ownership":"owned",
  "body":{"location":"<loc>","identity":{"type":"UserAssigned","userAssignedIdentities":{"<bound writer MI id>":{}}},
   "properties":{"environmentId":"<env id>","configuration":{"activeRevisionsMode":"Single","ingress":{...}},
    "template":{"containers":[{"name":"vlite","image":"<repo>@sha256:<64hex>","command":["/usr/local/bin/vlite-server"],
       "args":[<the 14 pinned args>],"env":[{"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"s<16hex>-g1"}],
       "resources":{"cpu":0.5,"memory":"1Gi"},"volumeMounts":[{"volumeName":"data","mountPath":"/data"}]}],
     "initContainers":[<aca::seed_install_init(op, main)>],
     "volumes":[{"name":"data","storageType":"AzureFile","storageName":"<name>"},<aca::seed_install_volume(op)>],
     "scale":{"minReplicas":1,"maxReplicas":1}}}}},
 {"id":"<env id>/storages/<name>","ownership":"verified","body":{"properties":{"azureFile":{"shareName":"<share>","accessMode":"ReadWrite"}}}}],
 "seed_configuration":{"dimensions":<n>,"encryption":{"mode":"secret_reference","secretRef":"s<16hex>-g1@<op>"}}}
```

## 3. Contradictions preventing real dispatch

**C1. No deliverable token source. Hard blocker, confirmed by execution.**
- The pinned argv has no `--token-file` (`aca.rs:783-802`), and `--insecure-local` is refused with `--gateway-trust-file`.
- `seed_launch` admits `VLITE_AUTH_TOKEN` as a secretRef (`aca.rs:836-845`). Delivery refuses it, because the refs must be exactly key and bundle (`delivery.rs:345-355`; pinned by `custody.rs:2584-2622`).
- `create_writer` sends only the key and bundle secrets (`delivery.rs:704-721`), and `KeyDelivery::checked` requires a count of 1 or 2 (`arm.rs:1635-1663`).
- `vlite-server` requires exactly one token source before anything else (`vlite-server.rs:709-718`).
- Result: every deliverable seeded launch exits 1. Admission and delivery also disagree, so an immutable accepted intent can be undeliverable.

**C2. `/run/vlite` configuration has no deliverable source. Hard blocker.**
- The pinned argv reads `/run/vlite/{trust,archive-target,archive-policy}.json`. Trust in turn names a control target and a public-key bundle.
- A Secret volume (the way `templates.ps1:668-669` projects them) is refused in three places:
  - the `writer_input` secret screen: the `secrets` key matches `credential_name`'s `secret` substring (`aca.rs:1638-1653`, `1723-1749`); only the generated bundle volume is exempt;
  - `seed_install_operation`, which forbids any other Secret volume (`aca.rs:1136-1140`);
  - delivery, which allows only AzureFile or EmptyDir (`delivery.rs:357-369`).
- EmptyDir is empty. Nothing in the product writes these files to an AzureFile share, and the installer mounts only `/data` and `/run/vlite-seed`.
- `VLITE_HA_PROJECTION_*` (the nonsecret witness binding) is outside the env allowlist (`aca.rs:822-848`).
- `deploy.ps1` refuses encrypted creates (`secret-materialization.ps1:234-236`).
- Case B in §6 shows the next startup refusal once a token exists: `gateway_trust_invalid`.

**C3. The authority bootstrap has no production caller. Hard blocker, from static evidence.**
- The writer refuses with `writer_authority_missing` without an authority record (`writer_authority.rs:334`; `authority.rs:260`). It also refuses a lineage mismatch.
- `establish_authority` (`tenant_provisioning.rs:2171-2228`) binds the record to the seed lineage and enables guard writes. A grep found callers only in tests (`tests.rs:3532`, `admin/tests/custody.rs:1320,2077`, `candidate_tests.rs`). No CLI or REST verb runs it.
- A manual `authority init --lineage` would skip the guard hold and enable step.

**C4. Storage. Gap.**
- Delivery admits only `AzureFile` (SMB) for `/data` (`delivery.rs:366`).
- `NfsAzureFile` is refused, yet the installed-writer ACA test that passed was on NFS (`docs/HA-ACA.md:1259-1266`), and offline maintenance needs NFS because SMB rename is refused (`templates.ps1:497-516`; `cloud_recovery.rs:625-650`).

**C5. Generator mismatch. Gap.**
- The full create helper uses an unbound writer name, which `KeyDelivery` refuses.
- No product code composes `app-names` with launch, installer, storage and archive target.

**C6. Unchecked binding. Gap, low confidence.**
- For an installer body, nothing found by grep compares the `/data` volume's `storageName` to the verified `storages/<name>` resource.
- FileREST (`seed/filerest.rs:97-118`) checks it, but it rejects any body with `initContainers`.

Out of scope here and still refused by design: live isolation and RBAC proof, OD-002, OD-006 and activation (`admin.rs:2696`).

## 4. Design trade-offs for C1 and C2

| Option | Pros | Cons |
|---|---|---|
| A. **Generated operation-bound token Secret volume** at `/run/vlite-token` plus `--token-file` in the pinned argv. Delivery mints the inert 64-hex token as a third secret. | Matches the existing W-AUTH contract (`templates.ps1:601-611`, `aca.rs:1445-1447`). Delivery owns the value. | Touches the pinned argv, `writer_input` exemption, delivery `wanted`, `create_writer`, `checked` count, and `bound()` secret names. |
| B. Allow a `VLITE_AUTH_TOKEN` secretRef that delivery creates | Smaller argv change | Env token, versus the W-AUTH file design. Admission already admits arbitrary secret names, which must be pinned. |
| C2-a. Generated writer layout of Secret projections (like `GENERATED_READER_VOLUMES`, `aca.rs:1531`), filled by delivery | Same pattern as readers. Value-free admission. | Delivery needs the deployment-level trust, control target and keys, which are now in `deploy.ps1` private state. |
| C2-b. Nonsecret files on a second AzureFile share | No product change to delivery | The writer can write its own trust root. Not in inventory. Weak integrity. |
| C2-c. Extend the install bundle to also place nonsecret config | One delivered artifact | The init container writes the main's config, which grows the installer's authority. |

## 5. Most useful next code change, with a failing-first case

Fix C1 first. It is the first startup refusal and the narrowest. Adopt option A.

**Failing-first test.** Add this to `src/server/tenant_provisioning/seed_tests.rs`, `mod create`. It runs on all OSes and uses existing helpers.

```rust
#[test]
fn an_admitted_installer_launch_names_exactly_one_deliverable_token_source() {
    let mut valid: Value = serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
    with_installer(&mut valid);
    admit(&valid).unwrap();
    let body = &valid["resources"][0]["body"];
    let main = &body["properties"]["template"]["containers"][0];
    let args = main["args"].as_array().unwrap();
    let file = args.windows(2).filter(|w| w[0] == "--token-file").count();
    let env = main["env"].as_array().unwrap().iter()
        .filter(|e| e["name"] == "VLITE_AUTH_TOKEN").count();
    // vlite-server.rs:709-718 needs exactly one; delivery must be able to send it.
    assert_eq!(file + env, 1, "the pinned seeded launch has no startup token source");
    assert!(aca::seed_token_volume(&Operations::operation_id(ADMIN, IDEMPOTENCY)).is_some());
}
```

- It fails today on the first assertion (`file + env == 0`). `aca::seed_token_volume` does not exist yet.
- Make it pass by changing:
  - `aca::seed_launch`: append `--token-file /run/vlite-token/backend.token` to the pinned args, and admit exactly the generated `seed_token_volume(op)` (secret `t<16hex>-g1`, domain `vlite.seed-token/1`) mounted only on main at `/run/vlite-token`;
  - `writer_input` / `seed_install_operation`: exempt that volume like the bundle;
  - `delivery.rs`: add it to `wanted`, mint the token in `create_writer`, and add it to `secret_names` and `bound()`;
  - `arm.rs`: adjust the `checked` count;
  - remove `VLITE_AUTH_TOKEN` from the `seed_launch` allowlist so admission and delivery agree.
- Companion test (Linux, `admin/tests/custody.rs`): extend `an_installer_create_sends_the_key_then_its_exact_bundle_once` to expect three secrets.
- C2 and C3 need their own designs (§4) and an explicit bootstrap verb that calls `establish_authority`.

Note that changing the pinned argv changes the `config_digest` of new profiles. Already-accepted intents stay undeliverable, which is the same as today.

## 6. Checks

**Actually executed** (temp target `%TEMP%\vlite-bc80-target`, outside the checkout; `--offline`):
- `cargo test --features server --lib --no-run` built; `cargo build --features server --bin vlite-server` built.
- Lib tests: **7 passed** covering `only_the_exact_generated_seed_installer_is_admitted`, `a_seeded_launch_rejects_alternate_execution_and_key_sources_at_admission`, `cli_app_names_are_the_ones_the_create_binds`, `key_delivery_of_an_installer_sends_exactly_the_key_and_its_bundle`, `bound_app_names_are_deterministic_valid_and_operation_specific`, `a_profile_requires_bound_names_for_every_owned_app`, and `a_restart_rebinds_the_exact_key_version_to_the_authoritative_create`.
- Filters `tenant_provisioning::admin::tests::custody`, `tenant_provisioning::seed::` and `tenant_provisioning::seed_tests`: **190 passed**. On Windows only 2 custody tests exist.
- `pwsh deploy/azure-container-apps/ha/secret-materialization.test.ps1`: passed. This includes the encrypted `writer_key` refusal.
- Binary with the exact pinned argv:
  - case A, no token: exit 1, `select exactly one of token file, VLITE_AUTH_TOKEN, or --insecure-local`;
  - case B, synthetic non-secret `VLITE_AUTH_TOKEN`: exit 1, `gateway_trust_invalid: cannot read trust file`.
- `app-names --key onboard-contoso-synthetic --labels writer` printed the bound writer name and key reference.
- `seed-install` without a key printed `seed_key_unavailable`.
- `git status` was clean before the report was written.

**Static inspection only:** C2's Secret-volume refusals, C3 (grep for callers), C4, C5, C6, and the delivery `refs` rule (backed by Linux tests I did not run).

**Not run:** the `#[cfg(target_os = "linux")]` custody, installer and seed-install placement suites (`admin/tests/custody.rs` `mod linux`, `seed/install.rs`), because this worker is Windows. I also did not run the full `cargo test` suite, other `deploy/**/test.ps1` suites, or anything live (ARM, ACA, Azure Storage, RBAC), which is out of scope.

## 7. Uncertainties

- C3 rests on grep finding no non-test caller. A future verb may be intended.
- Whether the writer also needs the guard `WriteEnabled` at runtime was not traced.
- The ACA secret value size limit versus the 64 KiB `MAX_BUNDLE` (`install.rs:306`) is unverified.
- Whether SMB `AzureFile` sealed placement works on ACA is unverified. The NFS result is documented.
- C6 is low confidence.
