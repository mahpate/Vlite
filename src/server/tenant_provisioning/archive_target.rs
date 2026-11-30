//! design-tenant-provisioning: the trusted create-time archive target
//! binding (per tenant and target generation).
//!
//! A create request may name its tenant's writer archive (`archive_target`:
//! account, data and coordination containers, prefix, the writer-side
//! user-assigned identities and a target generation). It is validated and
//! retained in the intent under the request digest, and [`bind`] then
//! writes one create-only record,
//! `{prefix}/archive-targets/{tenant}/g{generation}.json`, binding exactly
//! that target to the tenant the control plane allocated, the operation and
//! its request digest. A retry or restart re-derives the same bytes from the
//! stored intent and accepts only an exact readback; any other record there
//! is a create-only conflict (`archive_target_conflict`).
//!
//! The record, not any later request, is the authority. Its consumers
//! reload it from the store and re-derive it from the create intent it
//! names, refusing before any claim, adapter or cloud call:
//!
//! - the writer worker ([`writer`]): the record of its own create must
//!   exist (`archive_target_unbound`), equal its intent byte for byte
//!   (`archive_target_mismatch`, malformed `operation_state_invalid`) and be
//!   the tenant's newest generation (`archive_target_stale`), and every
//!   identity an owned app declares must be a bound writer identity
//!   (`archive_target_identity_mismatch`);
//! - the reader worker ([`for_tenant`]): the tenant's newest record, checked
//!   the same way against the create intent it names, becomes the
//!   [`Archive`] of the reader evidence; a `set_readers` request never
//!   supplies one;
//! - the HA writer-secret materializer ([`writer_secret`], CLI
//!   `tenant-deployment archive-target`): the same checks as the writer
//!   worker, rendered for `secret-materialization.ps1` to compare its
//!   writer archive-target secret against before any plan or intent.
//!
//! A binding is a declaration of where the tenant's archive is, never proof
//! that it exists, that the identities may reach it, or that any secret
//! holds a matching target file. It grants nothing and dispatches nothing.
use super::*;
use crate::server::cloud_backup::{AuthMode, Target};
use reader_inputs::{Archive, Identity};

const SCHEMA: &str = "vlite.archive-target-binding/1";
const MAX_GENERATION: u64 = 1_000_000;
const MAX_WRITER_IDENTITIES: usize = 16;

/// The tenant's writer archive as named at create time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ArchiveTarget {
    /// The target generation, `1..=1000000`.
    pub(super) generation: u64,
    pub(super) account: String,
    pub(super) container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) coordination_container: Option<String>,
    pub(super) prefix: String,
    /// Every writer-side user-assigned identity that can write the archive.
    pub(super) writer_identities: Vec<Identity>,
}

impl ArchiveTarget {
    /// The storage grammar of a managed-identity target at the account's
    /// default endpoint, and one to sixteen distinct writer identities.
    pub(super) fn valid(&self) -> bool {
        let identities = &self.writer_identities;
        let distinct = identities.iter().enumerate().all(|(i, identity)| {
            identities[..i]
                .iter()
                .all(|earlier| !identity.shares(earlier))
        });
        let target = Target {
            account: self.account.clone(),
            container: self.container.clone(),
            coordination_container: self.coordination_container.clone(),
            prefix: self.prefix.clone(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: identities
                .first()
                .map(|identity| identity.client_id.clone()),
        };
        (1..=MAX_GENERATION).contains(&self.generation)
            && (1..=MAX_WRITER_IDENTITIES).contains(&identities.len())
            && identities.iter().all(Identity::valid)
            && distinct
            && target.validate().is_ok()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    tenant_id: String,
    operation_id: String,
    request_digest: String,
    target: ArchiveTarget,
}

fn name(ops: &Operations, tenant: &str, generation: u64) -> String {
    format!("{}g{generation}.json", root(ops, tenant))
}

fn root(ops: &Operations, tenant: &str) -> String {
    format!("{}/archive-targets/{tenant}/", ops.prefix)
}

/// The create intent's target and the exact record bytes it binds.
fn expected(intent: &Intent) -> Option<(&ArchiveTarget, Vec<u8>)> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    else {
        return None;
    };
    let record = Record {
        schema: SCHEMA.to_owned(),
        tenant_id: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        request_digest: intent.request_digest.clone(),
        target: target.clone(),
    };
    let bytes = serde_json::to_vec(&record).expect("a plain record serializes");
    Some((target, bytes))
}

fn unbound() -> ApiError {
    conflict(
        "archive_target_unbound",
        "no archive target is bound to this tenant at create time; nothing is provisioned",
    )
}

fn mismatch() -> ApiError {
    conflict(
        "archive_target_mismatch",
        "the bound archive target record does not match the tenant's create intent",
    )
}

/// Refuses a create whose writer profile declares an identity on an owned
/// app other than a named writer identity (before anything is retained).
pub(super) fn check_submission(payload: &Payload, profile: &[u8]) -> Result<(), ApiError> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = payload
    else {
        return Ok(());
    };
    identities(&aca::Profile::parse(profile)?, target)
}

/// Every identity an owned container app's body declares must be one of
/// the bound writer identities (resource IDs compared ASCII
/// case-insensitively). A body declaring none is not compared.
fn identities(profile: &aca::Profile, target: &ArchiveTarget) -> Result<(), ApiError> {
    let refused = || {
        conflict(
            "archive_target_identity_mismatch",
            "an owned writer app declares an identity that is not a bound writer identity",
        )
    };
    for desired in profile.resources() {
        if !desired.app || desired.ownership != aca::Ownership::Owned {
            continue;
        }
        let Some(identity) = profile
            .bodies()
            .get(&desired.resource)
            .and_then(|body| body.get("identity"))
        else {
            continue;
        };
        let declared = identity
            .get("userAssignedIdentities")
            .and_then(Value::as_object)
            .ok_or_else(refused)?;
        let bound = |id: &String| {
            target
                .writer_identities
                .iter()
                .any(|writer| writer.resource_id.eq_ignore_ascii_case(id))
        };
        if !declared.keys().all(bound) {
            return Err(refused());
        }
    }
    Ok(())
}

/// Writes (or exactly re-reads) the binding of a create `intent` that names
/// a target; does nothing for any other intent.
pub(super) fn bind(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    let Some((target, bytes)) = expected(intent) else {
        return Ok(());
    };
    let name = name(ops, &intent.tenant_id, target.generation);
    if ops.create(&name, &bytes)? {
        return Ok(());
    }
    let (stored, _) = ops.get(&name)?.ok_or_else(indeterminate)?;
    if stored != bytes {
        return Err(conflict(
            "archive_target_conflict",
            "a different archive target is already bound to this tenant and generation",
        ));
    }
    Ok(())
}

/// The record at `(tenant, generation)` equals `intent`'s exactly and no
/// newer generation is bound for the tenant.
fn verify(ops: &Operations, intent: &Intent) -> Result<Archive, ApiError> {
    let (target, bytes) = expected(intent).ok_or_else(unbound)?;
    let (stored, _) = ops
        .get(&name(ops, &intent.tenant_id, target.generation))?
        .ok_or_else(unbound)?;
    if stored != bytes {
        let record: Record = Operations::parse(&stored)?;
        if record.schema != SCHEMA {
            return Err(state_invalid());
        }
        return Err(mismatch());
    }
    if newest(ops, &intent.tenant_id)? != Some(target.generation) {
        return Err(conflict(
            "archive_target_stale",
            "a newer archive target generation is bound to this tenant",
        ));
    }
    Ok(Archive {
        tenant_id: intent.tenant_id.clone(),
        account: target.account.clone(),
        container: target.container.clone(),
        coordination_container: target.coordination_container.clone(),
        prefix: target.prefix.clone(),
        writer_identities: target.writer_identities.clone(),
    })
}

/// The newest bound generation of `tenant`; any other object under its
/// root is invalid state.
fn newest(ops: &Operations, tenant: &str) -> Result<Option<u64>, ApiError> {
    let root = root(ops, tenant);
    let names = ops.store.list(&root).map_err(|_| unavailable())?;
    let mut newest = None;
    for name in names {
        let generation = name
            .strip_prefix(&root)
            .and_then(|rest| rest.strip_prefix('g'))
            .and_then(|rest| rest.strip_suffix(".json"))
            .filter(|digits| !digits.starts_with('0'))
            .and_then(|digits| digits.parse::<u64>().ok())
            .filter(|generation| (1..=MAX_GENERATION).contains(generation))
            .ok_or_else(state_invalid)?;
        newest = newest.max(Some(generation));
    }
    Ok(newest)
}

/// The writer consumer: the create's own bound target, checked against its
/// writer profile.
pub(super) fn writer(
    ops: &Operations,
    loaded: &Loaded,
    profile: &aca::Profile,
) -> Result<Archive, ApiError> {
    let archive = verify(ops, &loaded.intent)?;
    if let Payload::Create {
        archive_target: Some(target),
        ..
    } = &loaded.intent.payload
    {
        identities(profile, target)?;
    }
    Ok(archive)
}

/// The writer-secret consumer (`vlite-server tenant-deployment
/// archive-target --operation <id>`): a create's own binding, re-read from
/// the authenticated operation store and checked exactly as [`writer`]
/// checks it against the create's retained writer profile, rendered as the
/// facts an HA writer archive-target secret must carry. Any other kind, a
/// create without a target, a lost, tampered or stale record, or a profile
/// identity outside the binding refuses; it reads and writes nothing else.
pub(super) fn writer_secret(ops: &Operations, loaded: &Loaded) -> Result<Value, ApiError> {
    if loaded.intent.kind() != Kind::Create {
        return Err(unbound());
    }
    let (target, _) = expected(&loaded.intent).ok_or_else(unbound)?;
    let profile = aca::Profile::resolve(loaded)?;
    let archive = writer(ops, loaded, &profile)?;
    Ok(json!({
        "tenant_id": archive.tenant_id,
        "operation_id": loaded.intent.operation_id,
        "request_digest": loaded.intent.request_digest,
        "generation": target.generation,
        "account": archive.account,
        "container": archive.container,
        "coordination_container": archive.coordination_container,
        "prefix": archive.prefix,
        "writer_identities": archive.writer_identities,
    }))
}

/// The reader consumer: the tenant's newest binding, re-derived from the
/// create intent it names.
pub(super) fn for_tenant(ops: &Operations, tenant: &str) -> Result<Archive, ApiError> {
    let generation = newest(ops, tenant)?.ok_or_else(unbound)?;
    let (stored, _) = ops
        .get(&name(ops, tenant, generation))?
        .ok_or_else(unbound)?;
    let record: Record = Operations::parse(&stored)?;
    if record.schema != SCHEMA || !is_hex(&record.operation_id, 32) {
        return Err(state_invalid());
    }
    if record.tenant_id != tenant || record.target.generation != generation {
        return Err(mismatch());
    }
    let create = match ops.load(&record.operation_id) {
        Ok(loaded) => loaded.intent,
        Err(error) if error.code == "operation_not_found" => return Err(mismatch()),
        Err(error) => return Err(error),
    };
    if create.tenant_id != tenant || create.kind() != Kind::Create {
        return Err(mismatch());
    }
    verify(ops, &create)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::Memory;

    pub(in crate::server::tenant_provisioning) fn target(generation: u64) -> ArchiveTarget {
        ArchiveTarget {
            generation,
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
            writer_identities: vec![Identity {
                resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-writer".into(),
                client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            }],
        }
    }

    #[test]
    fn a_target_is_valid_only_within_its_grammar() {
        assert!(target(1).valid());
        let mut bad = vec![target(0), target(MAX_GENERATION + 1)];
        let mut t = target(1);
        t.account = "Not-An-Account".into();
        bad.push(t);
        let mut t = target(1);
        t.container = "x".into();
        bad.push(t);
        let mut t = target(1);
        t.writer_identities.clear();
        bad.push(t);
        let mut t = target(1);
        t.writer_identities[0].client_id = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE".into();
        bad.push(t);
        let mut t = target(1);
        let mut twin = t.writer_identities[0].clone();
        twin.client_id = "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee".into();
        twin.resource_id = twin.resource_id.to_ascii_uppercase();
        t.writer_identities.push(twin);
        bad.push(t);
        for t in bad {
            assert!(!t.valid(), "{t:?}");
        }
    }

    #[test]
    fn a_record_outside_the_generation_grammar_is_invalid_state() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), "ops");
        let tenant = "0123456789abcdef0123456789abcdef";
        assert_eq!(newest(&ops, tenant).unwrap(), None);
        for (file, ok) in [("g1.json", true), ("g10.json", true), ("g02.json", false)] {
            let memory = Arc::new(Memory::default());
            let ops = Operations::new(memory.clone(), "ops");
            memory
                .put(
                    &format!("ops/archive-targets/{tenant}/{file}"),
                    b"{}",
                    Cond::Create,
                )
                .unwrap();
            assert_eq!(newest(&ops, tenant).is_ok(), ok, "{file}");
        }
        assert_eq!(
            for_tenant(&ops, tenant).unwrap_err().code,
            "archive_target_unbound"
        );
    }

    const PREFIX: &str = "provisioning";
    const WRITER_MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-writer";
    const INIT: &[u8] = br#"{"dimension":"from-approved-profile"}"#;

    /// One owned writer app declaring `identity` (or none).
    fn profile_bytes(identity: Option<&str>) -> Vec<u8> {
        let mut body = json!({"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}});
        if let Some(id) = identity {
            body["identity"] = json!({"type":"UserAssigned","userAssignedIdentities":{id:{}}});
        }
        json!({"resources":[{"id":APP,"ownership":"owned","body":body}]})
            .to_string()
            .into_bytes()
    }

    const APP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer";

    fn payload(profile: &[u8], target: Option<ArchiveTarget>) -> Payload {
        Payload::Create {
            name: "contoso".into(),
            max_vectors: Some(1000),
            writer_profile: hex(&Sha256::digest(profile)),
            initialization: hex(&Sha256::digest(INIT)),
            resources: vec![APP.into()],
            secret_versions: vec!["archive-sas@3".into()],
            archive_target: target,
        }
    }

    fn accept(
        ops: &Operations,
        profile: &[u8],
        target: Option<ArchiveTarget>,
    ) -> Result<Intent, ApiError> {
        ops.accept(
            "admin",
            "onboard-contoso",
            &payload(profile, target),
            &[profile.to_vec(), INIT.to_vec()],
            1_700_000_000_000,
        )
        .map(|accepted| accepted.intent)
    }

    /// An accepted create bound to `target(1)` and its writer profile.
    fn bound() -> (Arc<Memory>, Operations, Intent, aca::Profile) {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(Some(WRITER_MI));
        let intent = accept(&ops, &bytes, Some(target(1))).unwrap();
        (memory, ops, intent, aca::Profile::parse(&bytes).unwrap())
    }

    fn record(ops: &Operations, intent: &Intent, generation: u64) -> String {
        name(ops, &intent.tenant_id, generation)
    }

    /// Replaces the stored record at `generation` with `edit` of the
    /// expected one (no create-only path can do this: tamper).
    fn tamper(
        memory: &Memory,
        ops: &Operations,
        intent: &Intent,
        generation: u64,
        edit: impl FnOnce(&mut Value),
    ) {
        let mut value: Value = serde_json::from_slice(&expected(intent).unwrap().1).unwrap();
        edit(&mut value);
        let name = record(ops, intent, generation);
        let _ = memory.delete(&name);
        memory
            .put(&name, &serde_json::to_vec(&value).unwrap(), Cond::Create)
            .unwrap();
    }

    fn writer_code(ops: &Operations, intent: &Intent, profile: &aca::Profile) -> String {
        let loaded = ops.load(&intent.operation_id).unwrap();
        writer(ops, &loaded, profile).unwrap_err().code.to_string()
    }

    #[test]
    fn acceptance_binds_the_exact_record_and_a_restart_rereads_it() {
        let (memory, ops, intent, profile) = bound();
        let (stored, _) = ops.get(&record(&ops, &intent, 1)).unwrap().unwrap();
        assert_eq!(stored, expected(&intent).unwrap().1);
        let value: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(value["schema"], SCHEMA);
        assert_eq!(value["tenant_id"], intent.tenant_id.as_str());
        assert_eq!(value["operation_id"], intent.operation_id.as_str());
        assert_eq!(value["request_digest"], intent.request_digest.as_str());
        // A restarted control plane over the same store: the duplicate
        // retry re-reads the exact record instead of writing another.
        let restarted = Operations::new(memory.clone(), PREFIX);
        let again = accept(&restarted, &profile_bytes(Some(WRITER_MI)), Some(target(1))).unwrap();
        assert_eq!(again.operation_id, intent.operation_id);
        let loaded = restarted.load(&intent.operation_id).unwrap();
        let archive = writer(&restarted, &loaded, &profile).unwrap();
        assert_eq!(archive, for_tenant(&restarted, &intent.tenant_id).unwrap());
        assert_eq!(archive.tenant_id, intent.tenant_id);
        assert_eq!(archive.account, "contosoarchive");
        assert_eq!(archive.writer_identities, target(1).writer_identities);
    }

    #[test]
    fn a_lost_bind_is_unbound_until_the_retry_completes_it() {
        let (memory, ops, intent, profile) = bound();
        memory.delete(&record(&ops, &intent, 1)).unwrap();
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_unbound"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_unbound"
        );
        accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(target(1))).unwrap();
        assert!(writer(&ops, &ops.load(&intent.operation_id).unwrap(), &profile).is_ok());
    }

    #[test]
    fn a_tampered_record_conflicts_on_retry_and_mismatches_every_consumer() {
        let (memory, ops, intent, profile) = bound();
        tamper(&memory, &ops, &intent, 1, |v| {
            v["target"]["account"] = json!("otherarchive")
        });
        let retry = accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(target(1))).unwrap_err();
        assert_eq!(
            (retry.status, retry.code),
            (StatusCode::CONFLICT, "archive_target_conflict")
        );
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_mismatch"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_mismatch"
        );
        // A record naming another tenant, another generation or another
        // operation is never the tenant's binding.
        let other = "fedcba9876543210fedcba9876543210";
        for edit in [
            Box::new(|v: &mut Value| v["tenant_id"] = json!(other)) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["target"]["generation"] = json!(7)),
            Box::new(|v: &mut Value| v["operation_id"] = json!("0".repeat(32))),
            Box::new(|v: &mut Value| v["request_digest"] = json!("0".repeat(64))),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(
                for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
                "archive_target_mismatch"
            );
            assert_eq!(
                writer_code(&ops, &intent, &profile),
                "archive_target_mismatch"
            );
        }
        for edit in [
            Box::new(|v: &mut Value| v["schema"] = json!("other/1")) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["extra"] = json!(true)),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(
                writer_code(&ops, &intent, &profile),
                "operation_state_invalid"
            );
        }
    }

    #[test]
    fn a_newer_generation_makes_the_create_binding_stale() {
        let (memory, ops, intent, profile) = bound();
        tamper(&memory, &ops, &intent, 2, |v| {
            v["target"]["generation"] = json!(2)
        });
        assert_eq!(writer_code(&ops, &intent, &profile), "archive_target_stale");
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_stale"
        );
    }

    #[test]
    fn an_invalid_or_mismatched_target_is_refused_before_anything_is_retained() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let mut invalid = target(1);
        invalid.prefix = "../escape".into();
        let error = accept(&ops, &profile_bytes(None), Some(invalid)).unwrap_err();
        assert_eq!(error.code, "operation_request_invalid");
        let other = WRITER_MI.replace("contoso-writer", "intruder");
        let error = accept(&ops, &profile_bytes(Some(&other)), Some(target(1))).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "archive_target_identity_mismatch")
        );
        assert!(memory.list("").unwrap().is_empty());
        // The identity is compared case-insensitively, and a body declaring
        // none is not compared.
        accept(
            &ops,
            &profile_bytes(Some(&WRITER_MI.to_ascii_uppercase())),
            Some(target(1)),
        )
        .unwrap();
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory, PREFIX);
        accept(&ops, &profile_bytes(None), Some(target(1))).unwrap();
    }

    fn secret_code(ops: &Operations, intent: &Intent) -> String {
        let loaded = ops.load(&intent.operation_id).unwrap();
        writer_secret(ops, &loaded).unwrap_err().code.to_string()
    }

    #[test]
    fn the_writer_secret_view_is_the_bound_record_reread_after_a_restart() {
        let (memory, _, intent, _) = bound();
        let restarted = Operations::new(memory.clone(), PREFIX);
        let loaded = restarted.load(&intent.operation_id).unwrap();
        let view = writer_secret(&restarted, &loaded).unwrap();
        assert_eq!(
            view,
            json!({
                "tenant_id": intent.tenant_id,
                "operation_id": intent.operation_id,
                "request_digest": intent.request_digest,
                "generation": 1,
                "account": "contosoarchive",
                "container": "sets",
                "coordination_container": "coordination",
                "prefix": "tenants/contoso/",
                "writer_identities": [{
                    "resource_id": WRITER_MI,
                    "client_id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                }],
            })
        );
        // Reading writes nothing.
        let before = memory.list("").unwrap();
        writer_secret(&restarted, &loaded).unwrap();
        assert_eq!(memory.list("").unwrap(), before);
    }

    #[test]
    fn the_writer_secret_view_refuses_a_lost_tampered_or_stale_binding() {
        let (memory, ops, intent, _) = bound();
        memory.delete(&record(&ops, &intent, 1)).unwrap();
        assert_eq!(secret_code(&ops, &intent), "archive_target_unbound");
        let other = "fedcba9876543210fedcba9876543210";
        for edit in [
            Box::new(|v: &mut Value| v["target"]["account"] = json!("otherarchive"))
                as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["target"]["prefix"] = json!("tenants/other/")),
            Box::new(|v: &mut Value| {
                v["target"]["writer_identities"][0]["client_id"] =
                    json!("bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee")
            }),
            Box::new(|v: &mut Value| v["tenant_id"] = json!(other)),
            Box::new(|v: &mut Value| v["target"]["generation"] = json!(7)),
            Box::new(|v: &mut Value| v["request_digest"] = json!("0".repeat(64))),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(secret_code(&ops, &intent), "archive_target_mismatch");
        }
        tamper(&memory, &ops, &intent, 1, |v| {
            v["schema"] = json!("other/1")
        });
        assert_eq!(secret_code(&ops, &intent), "operation_state_invalid");
        let name = record(&ops, &intent, 1);
        memory.delete(&name).unwrap();
        memory
            .put(&name, &expected(&intent).unwrap().1, Cond::Create)
            .unwrap();
        assert!(writer_secret(&ops, &ops.load(&intent.operation_id).unwrap()).is_ok());
        tamper(&memory, &ops, &intent, 2, |v| {
            v["target"]["generation"] = json!(2)
        });
        assert_eq!(secret_code(&ops, &intent), "archive_target_stale");
    }

    #[test]
    fn the_writer_secret_view_refuses_a_create_without_a_target() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory, PREFIX);
        let intent = accept(&ops, &profile_bytes(None), None).unwrap();
        assert_eq!(secret_code(&ops, &intent), "archive_target_unbound");
    }

    #[test]
    fn a_create_without_a_target_binds_nothing_and_consumers_refuse() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(None);
        let intent = accept(&ops, &bytes, None).unwrap();
        let profile = aca::Profile::parse(&bytes).unwrap();
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_unbound"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_unbound"
        );
        // Old intents (no target) keep their request digest.
        let value = serde_json::to_value(&intent.payload).unwrap();
        assert!(value.get("archive_target").is_none());
    }
}
