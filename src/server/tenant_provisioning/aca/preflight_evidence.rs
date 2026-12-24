//! OD-006: the production source of [`preflight`]'s proofs, each bound to
//! the one profile it was evaluated for ([`Profile::binding`]).
//!
//! - Qualification and budget come from the operator's record
//!   ([`RECORD`] under the locked admin directory), read strictly (unknown
//!   fields and duplicate keys refuse). The record asserts what the
//!   operator qualified and approved; this module only checks that the
//!   profile stays inside it and never invents either. Without the record,
//!   or a section of it, that proof is absent and preflight refuses as
//!   before (`qualification_missing`, `quota_unproven`, `budget_unapproved`).
//! - Qualification covers a profile only when every app it owns runs in the
//!   record's environment and only the record's digest-pinned images, and
//!   the record is unexpired. An owned app mounting Azure Files (SMB or NFS)
//!   refuses `storage_unqualified`: that storage is not power-loss
//!   qualified, and a live NFS mount refused `RENAME_NOREPLACE`.
//! - Quota is a live, read-only usage read of the record's environment
//!   (`ManagedEnvironmentConsumptionCores`): headroom is limit minus current,
//!   memory headroom is [`MIB_PER_CORE`] per core (the Consumption profile's
//!   ratio; ACA reports no memory quota), and the app headroom is the
//!   record's per-environment grant. An unreadable or ambiguous usage list
//!   leaves quota unproven.
//! - Budget covers a profile only when every owned resource and the
//!   environment are in the approved subscription and the profile's peak is
//!   within the approved caps.
use super::*;
use crate::server::tenant_provisioning::arm::ArmClient;
use std::path::{Path, PathBuf};

/// The operator's record, relative to the admin directory.
pub(in super::super) const RECORD: &str = "tenant-provisioning/preflight.json";
const SCHEMA: &str = "vlite.tenant-preflight/1";
const RECORD_MAX: u64 = 64 * 1024;
/// The usage the quota proof reads.
const CORES: &str = "ManagedEnvironmentConsumptionCores";
/// Consumption workload profile: 2 GiB of memory per core.
const MIB_PER_CORE: u64 = 2048;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    environment: String,
    #[serde(default)]
    qualification: Option<QualificationRecord>,
    #[serde(default)]
    quota: Option<QuotaRecord>,
    #[serde(default)]
    budget: Option<BudgetRecord>,
    #[serde(default)]
    isolation: Option<IsolationRecord>,
}

/// The create-fence boundary the operator declares
/// ([`super::isolation`]): proven live on every read, never asserted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IsolationRecord {
    resource_group: String,
    actuator_identity: String,
    actuator_hosts: Vec<String>,
    actuator_object_id: String,
    trusted_admins: Vec<String>,
    /// Principals the operator attests may hold privileged grants inherited
    /// from the tenant root, a management group or the subscription.
    /// Absent means none; `null` is invalid.
    #[serde(default, deserialize_with = "present")]
    inherited_attestation: Option<InheritedAttestation>,
    /// Built-in role definition GUIDs the actuator may hold in place of the
    /// exact-literal grants ([`super::isolation::relaxed_roles`]). Absent
    /// means strict; `null` or an empty list is invalid.
    #[serde(default, deserialize_with = "present")]
    relaxed_actuator_roles: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    workload_identities: Option<Vec<String>>,
}

impl IsolationRecord {
    fn workloads(&self) -> Result<BTreeSet<String>, ApiError> {
        match &self.workload_identities {
            None => Ok(BTreeSet::new()),
            Some(ids) => super::isolation::workload_identities(
                ids,
                &self.resource_group,
                &self.actuator_identity,
            )
            .ok_or_else(record_invalid),
        }
    }
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InheritedAttestation {
    attested_by: String,
    principals: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QualificationRecord {
    images: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    pending_writer_binary_sha256: Option<String>,
    evidence_sha256: String,
    qualified_by: String,
    expires_unix_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuotaRecord {
    apps_per_environment: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BudgetRecord {
    approved_by: String,
    subscription: String,
    max_apps: u32,
    max_cores_milli: u64,
    max_memory_mib: u64,
}

fn record_invalid() -> ApiError {
    conflict(
        "preflight_record_invalid",
        "the operator's preflight record does not match its schema",
    )
}

fn pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(repo, hash)| {
        !repo.is_empty()
            && !repo.chars().any(|c| c.is_whitespace() || c.is_control())
            && is_hex(hash, 64)
    })
}

/// The subscription GUID of a strict resource ID, lowercased.
fn subscription(id: &str) -> Option<String> {
    resource_id::parse(id)?;
    let rest = id.get("/subscriptions/".len()..)?;
    Some(rest.split('/').next()?.to_ascii_lowercase())
}

impl Record {
    fn parse(bytes: &[u8]) -> Result<Self, ApiError> {
        let UniqueJson(value) =
            serde_json::from_slice::<UniqueJson>(bytes).map_err(|_| record_invalid())?;
        let record: Self = serde_json::from_value(value).map_err(|_| record_invalid())?;
        let environment = resource_id::parse(&record.environment).map(|(kind, _)| kind);
        let qualification_ok = record.qualification.as_ref().is_none_or(|q| {
            !q.images.is_empty()
                && q.images.iter().all(|image| pinned(image))
                && q.pending_writer_binary_sha256
                    .as_ref()
                    .is_none_or(|hash| q.images.len() == 1 && is_hex(hash, 64))
                && is_hex(&q.evidence_sha256, 64)
                && text(&q.qualified_by)
        });
        let budget_ok = record.budget.as_ref().is_none_or(|b| {
            text(&b.approved_by)
                && b.subscription.len() == 36
                && subscription(&record.environment)
                    .is_some_and(|sub| sub.eq_ignore_ascii_case(&b.subscription))
        });
        let isolation_ok = record.isolation.as_ref().is_none_or(|i| {
            super::isolation::declared(
                &i.resource_group,
                &i.actuator_identity,
                &i.actuator_hosts,
                &i.actuator_object_id,
                &i.trusted_admins,
            ) && i.inherited_attestation.as_ref().is_none_or(|a| {
                super::isolation::attestation(&a.attested_by, &a.principals, &i.actuator_object_id)
                    .is_some()
            }) && i
                .relaxed_actuator_roles
                .as_ref()
                .is_none_or(|r| super::isolation::relaxed_roles(r).is_some())
                && i.workloads().is_ok()
        });
        if record.schema != SCHEMA
            || environment != Some(resource_id::Type::ManagedEnvironment)
            || !qualification_ok
            || !budget_ok
            || !isolation_ok
        {
            return Err(record_invalid());
        }
        Ok(record)
    }
}

/// A read-only source of a managed environment's usage list.
pub(in super::super) trait Usages {
    fn environment_usages(&self, environment: &str) -> Result<Value, String>;

    fn quota_usage(&self, environment: &str) -> Result<Value, ApiError> {
        self.environment_usages(environment).map_err(|reason| {
            let message = if reason == "http_403" {
                "Azure denied the environment usage read (403); check Microsoft.App/managedEnvironments/usages/read for the managed identity on this environment"
            } else {
                "could not read the managed environment's quota usage"
            };
            conflict("quota_unproven", message)
        })
    }
}

impl Usages for ArmClient {
    fn environment_usages(&self, environment: &str) -> Result<Value, String> {
        ArmClient::environment_usages(self, environment)
    }
}

impl super::isolation::Rbac for ArmClient {
    fn authorization(&self, path: &str, api: &str) -> Result<Vec<u8>, String> {
        ArmClient::authorization_read(self, path, api)
    }

    fn app(&self, id: &str) -> Result<Option<Value>, String> {
        ArmClient::app_readback(self, id)
    }
}

type Reader<T> = Box<dyn Fn() -> Result<Box<T>, ApiError>>;

/// The three proofs for one profile; any may be absent.
#[derive(Default)]
pub(in super::super) struct Resolved {
    pub(in super::super) qualification: Option<Qualification>,
    pub(in super::super) quota: Option<QuotaProof>,
    pub(in super::super) budget: Option<BudgetApproval>,
}

/// The production proof source: the record's path and a usage reader,
/// both used only when a profile is resolved.
pub(in super::super) struct Source {
    record: PathBuf,
    controller: Option<String>,
    usages: Reader<dyn Usages>,
    rbac: Reader<dyn super::isolation::Rbac>,
}

/// Isolation and compute must come from the same operator record, even
/// across the identity lookup, intent write and management token refresh.
pub(in super::super) struct SuccessorRecord<'a> {
    source: &'a Source,
    pinned: Option<(Record, String)>,
}

impl Source {
    /// The record under `admin_dir`, and usages and authorization listings
    /// read as the managed identity `client_id` selects.
    pub(in super::super) fn production(admin_dir: &Path, client_id: Option<String>) -> Self {
        let controller = client_id.clone();
        let client = move || {
            ArmClient::new(
                BTreeMap::new(),
                crate::server::cloud_backup::azure::IdentitySource::from_env(),
                client_id.clone(),
            )
        };
        let rbac = client.clone();
        Self {
            record: admin_dir.join(RECORD),
            controller,
            usages: Box::new(move || Ok(Box::new(client()?))),
            rbac: Box::new(move || Ok(Box::new(rbac()?))),
        }
    }

    pub(in super::super) fn controller(&self) -> Option<&str> {
        self.controller.as_deref()
    }

    #[cfg(test)]
    pub(in super::super) fn for_test(record: PathBuf, usages: Box<dyn Usages>) -> Self {
        let usages = std::sync::Mutex::new(Some(usages));
        Self {
            record,
            controller: None,
            usages: Box::new(move || {
                usages
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| invalid("test usages are read once"))
            }),
            rbac: Box::new(|| Err(invalid("no test authorization reader"))),
        }
    }

    #[cfg(test)]
    pub(in super::super) fn with_rbac(
        mut self,
        rbac: impl Fn() -> Box<dyn super::isolation::Rbac> + 'static,
    ) -> Self {
        self.rbac = Box::new(move || Ok(rbac()));
        self
    }

    /// The create-fence proof ([`super::isolation::prove`]), read live now
    /// when the record declares a boundary; `None` without one.
    pub(in super::super) fn isolation(
        &self,
    ) -> Result<Option<super::isolation::Isolated>, ApiError> {
        self.successor_record()?.isolation()
    }

    pub(in super::super) fn successor_record(&self) -> Result<SuccessorRecord<'_>, ApiError> {
        Ok(SuccessorRecord {
            source: self,
            pinned: self.read_version()?,
        })
    }

    fn prove_isolation(
        &self,
        declaration: Option<&IsolationRecord>,
    ) -> Result<Option<super::isolation::Isolated>, ApiError> {
        let Some(declared) = declaration else {
            return Ok(None);
        };
        let inherited = match &declared.inherited_attestation {
            None => None,
            Some(a) => Some(
                super::isolation::attestation(
                    &a.attested_by,
                    &a.principals,
                    &declared.actuator_object_id,
                )
                .ok_or_else(record_invalid)?,
            ),
        };
        let relaxed = match &declared.relaxed_actuator_roles {
            None => Default::default(),
            Some(roles) => super::isolation::relaxed_roles(roles).ok_or_else(record_invalid)?,
        };
        let boundary = super::isolation::Boundary {
            resource_group: declared.resource_group.clone(),
            actuator_object_id: declared.actuator_object_id.clone(),
            trusted_admins: declared.trusted_admins.iter().cloned().collect(),
            hosts: declared.actuator_hosts.clone(),
            inherited,
            relaxed,
            workload_identities: declared.workloads()?,
        };
        let reader = (self.rbac)()?;
        super::isolation::prove(&*reader, &boundary, &declared.actuator_identity).map(Some)
    }

    fn read(&self) -> Result<Option<Record>, ApiError> {
        Ok(self.read_version()?.map(|(record, _)| record))
    }

    fn read_version(&self) -> Result<Option<(Record, String)>, ApiError> {
        let metadata = match std::fs::symlink_metadata(&self.record) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(record_invalid()),
        };
        if !metadata.is_file() || metadata.len() > RECORD_MAX {
            return Err(record_invalid());
        }
        let bytes = std::fs::read(&self.record).map_err(|_| record_invalid())?;
        Ok(Some((Record::parse(&bytes)?, sha256_hex(&bytes))))
    }

    /// Evaluate only the regenerated successor, not its Azure Files installer.
    /// Never expose a dispatchable profile for this credential-bearing launch.
    pub(in super::super) fn check_successor(
        &self,
        launch: &seed::custody::delivery::Compute<'_>,
        confirm: impl FnOnce() -> Result<(), ApiError>,
    ) -> Result<Demand, ApiError> {
        let record = self.successor_record()?;
        let peak = record.check(launch, |env| self.usage(env))?;
        confirm()?;
        record.current()?;
        Ok(peak)
    }

    fn usage(&self, environment: &str) -> Result<Value, ApiError> {
        (self.usages)()?.quota_usage(environment)
    }

    /// The proofs that cover `profile` at `now_ms`. Quota is read only once
    /// qualification covers the profile, so an unqualified profile sends
    /// nothing.
    pub(in super::super) fn resolve(
        &self,
        profile: &Profile,
        now_ms: u64,
    ) -> Result<Resolved, ApiError> {
        if !profile.valid() {
            return Ok(Resolved::default());
        }
        let Some(record) = self.read()? else {
            return Ok(Resolved::default());
        };
        Self::resolve_record(profile, now_ms, &record, |environment| {
            self.usage(environment)
        })
    }

    fn resolve_record(
        profile: &Profile,
        now_ms: u64,
        record: &Record,
        usage: impl FnOnce(&str) -> Result<Value, ApiError>,
    ) -> Result<Resolved, ApiError> {
        let binding = profile.binding();
        let owned = owned_apps(profile);
        let Some(qualified) = &record.qualification else {
            return Ok(Resolved::default());
        };
        if !qualifies(record, qualified, &owned, now_ms)? {
            return Ok(Resolved::default());
        }
        let mut resolved = Resolved {
            qualification: Some(Qualification {
                profile: Some(binding.clone()),
            }),
            ..Resolved::default()
        };
        if let Some(quota) = &record.quota {
            resolved.quota =
                headroom(usage(&record.environment)?, quota.apps_per_environment).map(|headroom| {
                    QuotaProof {
                        headroom,
                        profile: Some(binding.clone()),
                    }
                });
        }
        if let Some(budget) = &record.budget {
            let peak = profile.peak;
            let within = budget.max_apps >= peak.apps
                && budget.max_cores_milli >= peak.cores_milli
                && budget.max_memory_mib >= peak.memory_mib
                && profile.resources.iter().all(|desired| {
                    subscription(&desired.resource)
                        .is_some_and(|sub| sub.eq_ignore_ascii_case(&budget.subscription))
                });
            if within {
                resolved.budget = Some(BudgetApproval {
                    profile: Some(binding),
                });
            }
        }
        Ok(resolved)
    }
}

impl SuccessorRecord<'_> {
    pub(in super::super) fn check_pending_image(
        &self,
        image: &str,
        binary: &str,
    ) -> Result<(), ApiError> {
        let record = self.current_record()?;
        if !record.qualification.as_ref().is_some_and(|q| {
            q.images == [image] && q.pending_writer_binary_sha256.as_deref() == Some(binary)
        }) {
            return Err(Self::missing());
        }
        Ok(())
    }

    pub(in super::super) fn isolation(
        &self,
    ) -> Result<Option<super::isolation::Isolated>, ApiError> {
        self.source.prove_isolation(
            self.pinned
                .as_ref()
                .and_then(|(record, _)| record.isolation.as_ref()),
        )
    }

    fn missing() -> ApiError {
        conflict(
            "qualification_missing",
            "the successor needs current preflight evidence",
        )
    }

    pub(in super::super) fn current(&self) -> Result<(), ApiError> {
        self.current_record().map(|_| ())
    }

    pub(in super::super) fn unchanged(&self) -> Result<(), ApiError> {
        let current = self.source.read_version()?;
        if current.as_ref().map(|(_, version)| version)
            != self.pinned.as_ref().map(|(_, version)| version)
        {
            return Err(Self::missing());
        }
        Ok(())
    }

    fn current_record(&self) -> Result<&Record, ApiError> {
        let (record, _) = self.pinned.as_ref().ok_or_else(Self::missing)?;
        let qualified = record.qualification.as_ref().ok_or_else(Self::missing)?;
        self.unchanged()?;
        if qualified.expires_unix_ms <= crate::server::serve_mode::unix_ms() {
            return Err(Self::missing());
        }
        Ok(record)
    }

    pub(in super::super) fn check(
        &self,
        launch: &seed::custody::delivery::Compute<'_>,
        usage: impl FnOnce(&str) -> Result<Value, ApiError>,
    ) -> Result<Demand, ApiError> {
        let (operation, writer, body) = launch.launch();
        let profile = Profile::build(serde_json::json!({"resources":[{
            "id":writer, "ownership":"owned", "body":body,
        }]}))?;
        profile.require_bound_creates(operation)?;
        let peak = profile.peak;
        let record = self.current_record()?;
        let proofs = Source::resolve_record(
            &profile,
            crate::server::serve_mode::unix_ms(),
            record,
            usage,
        )?;
        preflight(
            profile,
            proofs.qualification.as_ref(),
            proofs.quota.as_ref(),
            proofs.budget.as_ref(),
        )?;
        Ok(peak)
    }
}

/// The bodies of the apps the profile creates.
fn owned_apps(profile: &Profile) -> Vec<&Value> {
    profile
        .resources
        .iter()
        .filter(|desired| desired.app && desired.ownership == Ownership::Owned)
        .filter_map(|desired| profile.bodies.get(&desired.resource))
        .collect()
}

/// Whether the record qualifies every owned app; Azure Files storage on any
/// of them refuses outright.
fn qualifies(
    record: &Record,
    qualified: &QualificationRecord,
    owned: &[&Value],
    now_ms: u64,
) -> Result<bool, ApiError> {
    for body in owned {
        let volumes: &[Value] = match at(body, &["properties", "template", "volumes"])? {
            None => &[],
            Some(Value::Array(volumes)) => volumes,
            Some(_) => return Ok(false),
        };
        for volume in volumes {
            let storage = at(volume, &["storageType"])?.and_then(Value::as_str);
            if storage.is_some_and(|kind| {
                kind.eq_ignore_ascii_case("AzureFile") || kind.eq_ignore_ascii_case("NfsAzureFile")
            }) {
                return Err(conflict(
                    "storage_unqualified",
                    "an owned app mounts Azure Files storage, which is not qualified for a writer",
                ));
            }
        }
    }
    if owned.is_empty() || qualified.expires_unix_ms <= now_ms {
        return Ok(false);
    }
    for body in owned {
        let named = [
            at(body, &["properties", "environmentId"])?,
            at(body, &["properties", "managedEnvironmentId"])?,
        ];
        let environment = match named {
            [Some(id), None] | [None, Some(id)] => id.as_str(),
            _ => None,
        };
        if !environment.is_some_and(|id| id.eq_ignore_ascii_case(&record.environment)) {
            return Ok(false);
        }
        let template = at(body, &["properties", "template"])?;
        let mut images = Vec::new();
        for key in ["containers", "initContainers"] {
            match template.map(|t| at(t, &[key])).transpose()?.flatten() {
                None => {}
                Some(Value::Array(containers)) => {
                    for container in containers {
                        images.push(at(container, &["image"])?.and_then(Value::as_str));
                    }
                }
                Some(_) => return Ok(false),
            }
        }
        if images.is_empty()
            || !images
                .iter()
                .all(|image| image.is_some_and(|image| qualified.images.iter().any(|q| q == image)))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The headroom one usage list proves, or `None`: exactly one
/// [`CORES`] entry with finite, non-negative values and a limit at least
/// its current value.
fn headroom(usages: Value, apps: u32) -> Option<Demand> {
    // The environment reader makes one GET. A later page could repeat the meter.
    match at(&usages, &["nextLink"]).ok()? {
        None | Some(Value::Null) => {}
        Some(Value::String(link)) if link.is_empty() => {}
        _ => return None,
    }
    let list = at(&usages, &["value"]).ok()??.as_array()?;
    let mut found = None;
    for usage in list {
        let name = at(usage, &["name", "value"]).ok()??.as_str()?;
        if name == CORES && found.replace(usage).is_some() {
            return None;
        }
    }
    let usage = found?;
    // Azure can omit its constant unit. A present unit must agree with it.
    if let Some(unit) = at(usage, &["unit"]).ok()?
        && unit != "Count"
    {
        return None;
    }
    let number = |key| {
        at(usage, &[key])
            .ok()??
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 1e9)
    };
    let (current, limit) = (number("currentValue")?, number("limit")?);
    if limit < current {
        return None;
    }
    // Millicores, rounded down: the headroom is never overstated.
    let cores_milli = ((limit - current) * 1000.0).floor() as u64;
    Some(Demand {
        apps,
        cores_milli,
        memory_mib: cores_milli.checked_mul(MIB_PER_CORE)? / 1000,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SUB: &str = "00000000-0000-0000-0000-000000000001";
    const IMAGE: &str = "example.azurecr.io/vlite@sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const NOW: u64 = 1_000_000;

    fn env() -> String {
        format!(
            "/subscriptions/{SUB}/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env1"
        )
    }

    fn app_id(name: &str) -> String {
        format!(
            "/subscriptions/{SUB}/resourceGroups/rg/providers/Microsoft.App/containerApps/{name}"
        )
    }

    fn body(image: &str, volumes: Value) -> Value {
        json!({"properties": {
            "environmentId": env(),
            "configuration": {"activeRevisionsMode": "Single"},
            "template": {
                "containers": [{"name": "vlite", "image": image,
                    "resources": {"cpu": 0.5, "memory": "1Gi"}}],
                "scale": {"maxReplicas": 1},
                "volumes": volumes,
            }
        }})
    }

    fn profile_with(body: Value, peak: Demand) -> Profile {
        let id = app_id("t-writer");
        let mut profile = Profile::for_test(
            vec![Desired {
                resource: id.clone(),
                config_digest: "a".repeat(64),
                app: true,
                ownership: Ownership::Owned,
            }],
            peak,
        );
        profile.bodies.insert(id, body);
        profile
    }

    fn peak() -> Demand {
        Demand {
            apps: 1,
            cores_milli: 1000,
            memory_mib: 2048,
        }
    }

    fn profile() -> Profile {
        profile_with(body(IMAGE, json!([])), peak())
    }

    fn record() -> Value {
        json!({
            "schema": SCHEMA,
            "environment": env(),
            "qualification": {"images": [IMAGE], "evidence_sha256": "b".repeat(64),
                "qualified_by": "operator", "expires_unix_ms": NOW + 1},
            "quota": {"apps_per_environment": 5},
            "budget": {"approved_by": "finance", "subscription": SUB,
                "max_apps": 5, "max_cores_milli": 4000, "max_memory_mib": 8192},
        })
    }

    struct Fixed(Result<Value, String>, std::rc::Rc<std::cell::Cell<usize>>);
    impl Usages for Fixed {
        fn environment_usages(&self, environment: &str) -> Result<Value, String> {
            assert_eq!(environment, env());
            self.1.set(self.1.get() + 1);
            self.0.clone()
        }
    }

    fn cores(current: f64, limit: f64) -> Value {
        json!({"value": [
            {"name": {"value": "ManagedEnvironmentCount"}, "currentValue": 1.0, "limit": 15.0},
            {"name": {"value": CORES, "localizedValue": "Cores"},
                "currentValue": current, "limit": limit, "unit": "Count"},
        ]})
    }

    struct World {
        _dir: tempfile::TempDir,
        source: Source,
        reads: std::rc::Rc<std::cell::Cell<usize>>,
    }

    fn world(record: Option<&[u8]>, usages: Result<Value, String>) -> World {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(RECORD);
        if let Some(bytes) = record {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = Source::for_test(path, Box::new(Fixed(usages, reads.clone())));
        World {
            _dir: dir,
            source,
            reads,
        }
    }

    fn bytes(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    fn check(resolved: Resolved, profile: Profile) -> Result<(), String> {
        preflight(
            profile,
            resolved.qualification.as_ref(),
            resolved.quota.as_ref(),
            resolved.budget.as_ref(),
        )
        .map(|_| ())
        .map_err(|error| error.code.to_string())
    }

    fn outcome(record: Option<Value>, usages: Result<Value, String>, profile: Profile) -> String {
        let w = world(record.as_ref().map(bytes).as_deref(), usages);
        match w.source.resolve(&profile, NOW) {
            Ok(resolved) => check(resolved, profile)
                .err()
                .unwrap_or_else(|| "ok".into()),
            Err(error) => error.code.to_string(),
        }
    }

    #[test]
    fn a_complete_record_and_usage_read_pass_preflight() {
        assert_eq!(
            outcome(Some(record()), Ok(cores(1.0, 3.0)), profile()),
            "ok"
        );
    }

    #[test]
    fn pending_writer_needs_one_current_image_and_its_exact_binary() {
        let binary = "a".repeat(64);
        let other = IMAGE.replace("1111", "2222");
        let mut input = record();
        input["qualification"]["expires_unix_ms"] = json!(u64::MAX);
        let w = world(Some(&bytes(&input)), Ok(cores(0.0, 3.0)));
        let check =
            |image: &str, sha: &str| w.source.successor_record()?.check_pending_image(image, sha);
        assert_eq!(
            check(IMAGE, &binary).unwrap_err().code,
            "qualification_missing"
        );
        let write = |doc: &Value| std::fs::write(&w.source.record, bytes(doc)).unwrap();
        for invalid in [Value::Null, json!("A".repeat(64)), json!("0".repeat(63))] {
            input["qualification"]["pending_writer_binary_sha256"] = invalid;
            write(&input);
            assert_eq!(
                check(IMAGE, &binary).unwrap_err().code,
                "preflight_record_invalid"
            );
        }
        input["qualification"]["pending_writer_binary_sha256"] = json!(binary);
        input["qualification"]["images"] = json!([IMAGE, other]);
        write(&input);
        assert_eq!(
            check(IMAGE, &binary).unwrap_err().code,
            "preflight_record_invalid"
        );
        input["qualification"]["images"] = json!([IMAGE]);
        write(&input);
        let pinned = w.source.successor_record().unwrap();
        pinned.check_pending_image(IMAGE, &binary).unwrap();
        assert!(check(&other, &binary).is_err());
        assert!(check(IMAGE, &"b".repeat(64)).is_err());
        input["qualification"]["qualified_by"] = json!("another operator");
        write(&input);
        assert!(pinned.check_pending_image(IMAGE, &binary).is_err());
        check(IMAGE, &binary).unwrap();
        input["qualification"]["expires_unix_ms"] = json!(NOW);
        write(&input);
        assert!(check(IMAGE, &binary).is_err());
        assert_eq!(w.reads.get(), 0);
    }

    #[test]
    fn each_missing_part_keeps_its_refusal() {
        let usages = || Ok(cores(1.0, 3.0));
        assert_eq!(outcome(None, usages(), profile()), "qualification_missing");
        let without = |key: &str| {
            let mut record = record();
            record.as_object_mut().unwrap().remove(key);
            Some(record)
        };
        assert_eq!(
            outcome(without("qualification"), usages(), profile()),
            "qualification_missing"
        );
        assert_eq!(
            outcome(without("quota"), usages(), profile()),
            "quota_unproven"
        );
        assert_eq!(
            outcome(without("budget"), usages(), profile()),
            "budget_unapproved"
        );
    }

    #[test]
    fn qualification_covers_only_its_images_environment_and_lifetime() {
        let usages = || Ok(cores(0.0, 10.0));
        let other = IMAGE.replace("1111", "2222");
        assert_eq!(
            outcome(
                Some(record()),
                usages(),
                profile_with(body(&other, json!([])), peak())
            ),
            "qualification_missing"
        );
        let tag = "example.azurecr.io/vlite:latest";
        let mut record_tag = record();
        record_tag["qualification"]["images"] = json!([tag]);
        assert_eq!(
            outcome(
                Some(record_tag),
                usages(),
                profile_with(body(tag, json!([])), peak())
            ),
            "preflight_record_invalid"
        );
        let mut elsewhere = body(IMAGE, json!([]));
        elsewhere["properties"]["environmentId"] = json!(env().replace("env1", "env2"));
        assert_eq!(
            outcome(Some(record()), usages(), profile_with(elsewhere, peak())),
            "qualification_missing"
        );
        let mut both = body(IMAGE, json!([]));
        both["properties"]["managedEnvironmentId"] = json!(env());
        assert_eq!(
            outcome(Some(record()), usages(), profile_with(both, peak())),
            "qualification_missing"
        );
        let mut expired = record();
        expired["qualification"]["expires_unix_ms"] = json!(NOW);
        assert_eq!(
            outcome(Some(expired), usages(), profile()),
            "qualification_missing"
        );
    }

    #[test]
    fn azure_files_storage_refuses_and_sends_nothing() {
        for kind in ["AzureFile", "NfsAzureFile", "nfsazurefile"] {
            let volumes = json!([{"name": "data", "storageType": kind, "storageName": "s"}]);
            let w = world(Some(&bytes(&record())), Ok(cores(0.0, 10.0)));
            let error = w
                .source
                .resolve(&profile_with(body(IMAGE, volumes), peak()), NOW)
                .err()
                .unwrap();
            assert_eq!(error.code, "storage_unqualified", "{kind}");
            assert_eq!(w.reads.get(), 0);
        }
        let empty = json!([{"name": "data", "storageType": "EmptyDir"}]);
        assert_eq!(
            outcome(
                Some(record()),
                Ok(cores(0.0, 10.0)),
                profile_with(body(IMAGE, empty), peak())
            ),
            "ok"
        );
    }

    #[test]
    fn an_unqualified_profile_reads_no_usage() {
        let mut record = record();
        record["qualification"]["images"] = json!([IMAGE.replace("1111", "3333")]);
        let w = world(Some(&bytes(&record)), Ok(cores(0.0, 10.0)));
        let resolved = w.source.resolve(&profile(), NOW).unwrap();
        assert!(resolved.qualification.is_none() && resolved.quota.is_none());
        assert_eq!(w.reads.get(), 0);
    }

    #[test]
    fn usage_denial_identifies_the_environment_read_without_granting_quota() {
        let w = world(Some(&bytes(&record())), Err("http_403".into()));
        let error = w.source.resolve(&profile(), NOW).err().unwrap();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "quota_unproven");
        assert!(
            error
                .message
                .contains("Microsoft.App/managedEnvironments/usages/read")
        );
        assert_eq!(w.reads.get(), 1);
    }

    #[test]
    fn cores_allow_an_omitted_unit_but_reject_an_explicit_non_count() {
        let mut live = cores(9.0, 10.0);
        live["value"][1].as_object_mut().unwrap().remove("unit");
        assert_eq!(outcome(Some(record()), Ok(live), profile()), "ok");
        for unit in [
            Value::Null,
            json!("Bytes"),
            json!("count"),
            json!(["Count"]),
        ] {
            let mut wrong = cores(9.0, 10.0);
            wrong["value"][1]["unit"] = unit;
            assert_eq!(
                outcome(Some(record()), Ok(wrong), profile()),
                "quota_unproven"
            );
        }
        let mut ambiguous = cores(9.0, 10.0);
        ambiguous["value"][1]["Unit"] = json!("Count");
        assert_eq!(
            outcome(Some(record()), Ok(ambiguous), profile()),
            "quota_unproven"
        );
    }

    #[test]
    fn quota_is_proven_only_by_one_well_formed_cores_usage() {
        let p = profile;
        assert_eq!(
            outcome(Some(record()), Ok(cores(9.5, 10.0)), p()),
            "quota_exceeded"
        );
        assert_eq!(outcome(Some(record()), Ok(cores(9.0, 10.0)), p()), "ok");
        assert_eq!(
            outcome(Some(record()), Ok(cores(5.0, 4.0)), p()),
            "quota_unproven"
        );
        assert_eq!(
            outcome(Some(record()), Err("http_403".into()), p()),
            "quota_unproven"
        );
        assert_eq!(
            outcome(Some(record()), Ok(json!({"value": []})), p()),
            "quota_unproven"
        );
        let mut twice = cores(0.0, 10.0);
        let entry = twice["value"][1].clone();
        twice["value"].as_array_mut().unwrap().push(entry);
        assert_eq!(outcome(Some(record()), Ok(twice), p()), "quota_unproven");
        let mut partial = cores(0.0, 10.0);
        partial["nextLink"] = json!("https://example.invalid/more");
        assert_eq!(outcome(Some(record()), Ok(partial), p()), "quota_unproven");
        let mut ambiguous = cores(0.0, 10.0);
        ambiguous["value"][1]["CurrentValue"] = json!(10);
        assert_eq!(
            outcome(Some(record()), Ok(ambiguous), p()),
            "quota_unproven"
        );
        let mut text = cores(0.0, 10.0);
        text["value"][1]["limit"] = json!("10");
        assert_eq!(outcome(Some(record()), Ok(text), p()), "quota_unproven");
        let mut few = record();
        few["quota"]["apps_per_environment"] = json!(0);
        assert_eq!(
            outcome(Some(few), Ok(cores(0.0, 10.0)), p()),
            "quota_exceeded"
        );
    }

    #[test]
    fn budget_covers_only_its_subscription_and_caps() {
        let mut small = record();
        small["budget"]["max_cores_milli"] = json!(999);
        assert_eq!(
            outcome(Some(small), Ok(cores(0.0, 10.0)), profile()),
            "budget_unapproved"
        );
        let mut other = record();
        other["budget"]["subscription"] = json!("00000000-0000-0000-0000-000000000002");
        assert_eq!(
            outcome(Some(other), Ok(cores(0.0, 10.0)), profile()),
            "preflight_record_invalid"
        );
    }

    #[test]
    fn proofs_cover_only_the_profile_they_were_read_for() {
        let w = world(Some(&bytes(&record())), Ok(cores(0.0, 10.0)));
        let resolved = w.source.resolve(&profile(), NOW).unwrap();
        let bigger = Demand {
            cores_milli: 1500,
            ..peak()
        };
        let mut drifted = profile_with(body(IMAGE, json!([])), bigger);
        assert_eq!(
            check(resolved, drifted.clone()).unwrap_err(),
            "qualification_mismatch"
        );
        let resolved = world(Some(&bytes(&record())), Ok(cores(0.0, 10.0)))
            .source
            .resolve(&profile(), NOW)
            .unwrap();
        drifted.resources[0].config_digest = "c".repeat(64);
        drifted.peak = peak();
        assert_eq!(
            check(resolved, drifted).unwrap_err(),
            "qualification_mismatch"
        );
    }

    #[test]
    fn a_malformed_record_refuses_rather_than_passing_or_vanishing() {
        let mut unknown = record();
        unknown["extra"] = json!(1);
        let mut schema = record();
        schema["schema"] = json!("vlite.tenant-preflight/2");
        let mut evidence = record();
        evidence["qualification"]["evidence_sha256"] = json!("nothex");
        for bad in [
            bytes(&unknown),
            bytes(&schema),
            bytes(&evidence),
            br#"{"schema":"a","schema":"b"}"#.to_vec(),
            b"not json".to_vec(),
        ] {
            let w = world(Some(&bad), Ok(cores(0.0, 10.0)));
            assert_eq!(
                w.source.resolve(&profile(), NOW).err().unwrap().code,
                "preflight_record_invalid"
            );
        }
    }

    /// Counts its reads and refuses each, so a test sees whether the
    /// boundary was read live at all.
    struct Denied(std::rc::Rc<std::cell::Cell<usize>>);
    impl super::super::isolation::Rbac for Denied {
        fn authorization(&self, _path: &str, _api: &str) -> Result<Vec<u8>, String> {
            self.0.set(self.0.get() + 1);
            Err("http_403".into())
        }
        fn app(&self, _id: &str) -> Result<Option<Value>, String> {
            self.0.set(self.0.get() + 1);
            Err("http_403".into())
        }
    }

    fn isolation_outcome(section: Option<Value>) -> (Result<bool, String>, usize) {
        let mut declared = record();
        if let Some(section) = section {
            declared["isolation"] = section;
        }
        let w = world(Some(&bytes(&declared)), Ok(cores(0.0, 10.0)));
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = reads.clone();
        let source = w
            .source
            .with_rbac(move || Box::new(Denied(counter.clone())));
        let result = source
            .isolation()
            .map(|proved| proved.is_some())
            .map_err(|error| error.code.to_string());
        (result, reads.get())
    }

    #[test]
    fn a_declared_isolation_boundary_is_read_live_and_never_asserted() {
        let rg = format!("/subscriptions/{SUB}/resourceGroups/tenants");
        let identity = format!(
            "/subscriptions/{SUB}/resourceGroups/ids/providers/Microsoft.ManagedIdentity/userAssignedIdentities/actuator"
        );
        let oid = "11111111-1111-1111-1111-111111111111";
        let host = format!(
            "/subscriptions/{SUB}/resourceGroups/ctl/providers/Microsoft.App/containerApps/control"
        );
        let section = |rg: &str, identity: &str| {
            json!({"resource_group": rg, "actuator_identity": identity,
                "actuator_hosts": [host], "actuator_object_id": oid,
                "trusted_admins": ["22222222-2222-2222-2222-222222222222"]})
        };
        // No section: unbound, and nothing read.
        assert_eq!(isolation_outcome(None), (Ok(false), 0));
        // A declared section is only a claim: the live read refuses here.
        let (result, reads) = isolation_outcome(Some(section(&rg, &identity)));
        assert_eq!(result, Err("isolation_unproven".into()));
        assert!(reads >= 1);
        // A malformed section is an invalid record, read nowhere.
        let mut extra = section(&rg, &identity);
        extra["note"] = json!("x");
        let mut hostless = section(&rg, &identity);
        hostless["actuator_hosts"] = json!([]);
        let mut job_host = section(&rg, &identity);
        job_host["actuator_hosts"] = json!([format!("{rg}/providers/Microsoft.App/jobs/j")]);
        for bad in [
            section(&format!("{rg}/providers/Microsoft.App"), &identity),
            section(&rg, &rg),
            extra,
            hostless,
            job_host,
        ] {
            assert_eq!(
                isolation_outcome(Some(bad)),
                (Err("preflight_record_invalid".into()), 0)
            );
        }
    }

    /// A recording reader that serves one resource group whose only
    /// privileged grants outside the actuator are inherited from the
    /// subscription, so the record alone decides the verdict.
    struct Inherited {
        group: String,
        identity: String,
        host: String,
        environment: String,
        /// Serve the actuator's only grant as Container Apps Contributor at
        /// the group instead, with no inherited Owner.
        relaxed: bool,
    }
    const INHERITED_OID: &str = "33333333-3333-3333-3333-333333333333";
    const ACTUATOR_OID: &str = "11111111-1111-1111-1111-111111111111";
    const CONTAINER_APPS_CONTRIBUTOR: &str = "358470bc-b998-42bd-ab17-a7e34c199c0f";
    impl super::super::isolation::Rbac for Inherited {
        fn authorization(&self, path: &str, _api: &str) -> Result<Vec<u8>, String> {
            let owner = format!(
                "/subscriptions/{SUB}/providers/Microsoft.Authorization/roleDefinitions/8e3af657-a8ff-443c-a75c-2fe8c4bcb635"
            );
            let writer = format!(
                "/subscriptions/{SUB}/providers/Microsoft.Authorization/roleDefinitions/aaaaaaaa-0000-0000-0000-000000000001"
            );
            let contributor = format!(
                "/subscriptions/{SUB}/providers/Microsoft.Authorization/roleDefinitions/{CONTAINER_APPS_CONTRIBUTOR}"
            );
            if path == contributor {
                return Ok(serde_json::to_vec(&json!({"id": path, "properties": {
                    "type": "BuiltInRole", "permissions": [{"actions": [
                        "Microsoft.Authorization/*/read",
                        "Microsoft.Insights/alertRules/*",
                        "Microsoft.App/containerApps/*/read",
                        "Microsoft.App/containerApps/*/write",
                        "Microsoft.App/containerApps/*/delete",
                        "Microsoft.App/containerApps/*/action",
                        "Microsoft.App/managedEnvironments/read",
                        "Microsoft.App/managedEnvironments/*/read",
                        "Microsoft.App/managedEnvironments/join/action",
                        "Microsoft.App/managedEnvironments/checknameavailability/action"
                    ], "notActions": []}]}}))
                .unwrap());
            }
            if path == owner || path == writer {
                let actions = if path == owner {
                    json!(["*"])
                } else {
                    json!([
                        "Microsoft.App/containerApps/write",
                        "Microsoft.App/containerApps/read"
                    ])
                };
                return Ok(serde_json::to_vec(&json!({"id": path, "properties":
                    {"permissions": [{"actions": actions, "notActions": []}]}}))
                .unwrap());
            }
            let value = if path
                != format!(
                    "{}/providers/Microsoft.Authorization/roleAssignments",
                    self.group
                ) {
                json!([])
            } else if self.relaxed {
                json!([
                    {"properties": {"roleDefinitionId": contributor, "principalId": ACTUATOR_OID,
                        "principalType": "ServicePrincipal", "scope": self.group}}
                ])
            } else {
                json!([
                    {"properties": {"roleDefinitionId": writer, "principalId": ACTUATOR_OID,
                        "principalType": "ServicePrincipal", "scope": self.group}},
                    {"properties": {"roleDefinitionId": owner, "principalId": INHERITED_OID,
                        "principalType": "Group", "scope": format!("/subscriptions/{SUB}")}}
                ])
            };
            Ok(serde_json::to_vec(&json!({ "value": value })).unwrap())
        }
        fn app(&self, id: &str) -> Result<Option<Value>, String> {
            assert_eq!(id, self.host);
            Ok(Some(json!({
                "identity": {"type": "UserAssigned",
                    "userAssignedIdentities": {&self.identity: {}}},
                "properties": {"environmentId": self.environment}
            })))
        }
    }

    /// The complete record, declaring the [`Inherited`] boundary with
    /// `attestation` as its `inherited_attestation`, if any.
    fn attested_record(attestation: Option<Value>) -> (Value, String, String, String) {
        let rg = format!("/subscriptions/{SUB}/resourceGroups/tenants");
        let identity = format!(
            "/subscriptions/{SUB}/resourceGroups/ids/providers/Microsoft.ManagedIdentity/userAssignedIdentities/actuator"
        );
        let host = format!(
            "/subscriptions/{SUB}/resourceGroups/ctl/providers/Microsoft.App/containerApps/control"
        );
        let mut section = json!({"resource_group": rg, "actuator_identity": identity,
            "actuator_hosts": [host], "actuator_object_id": ACTUATOR_OID,
            "trusted_admins": ["22222222-2222-2222-2222-222222222222"]});
        if let Some(attestation) = attestation {
            section["inherited_attestation"] = attestation;
        }
        let mut declared = record();
        declared["isolation"] = section;
        (declared, rg, identity, host)
    }

    fn attested_outcome(
        attestation: Option<Value>,
        live: bool,
    ) -> (Result<Option<String>, String>, usize) {
        let (declared, rg, identity, host) = attested_record(attestation);
        live_outcome(declared, rg, identity, host, live, false)
    }

    fn live_outcome(
        declared: Value,
        rg: String,
        identity: String,
        host: String,
        live: bool,
        relaxed: bool,
    ) -> (Result<Option<String>, String>, usize) {
        let w = world(Some(&bytes(&declared)), Ok(cores(0.0, 10.0)));
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = reads.clone();
        let environment = format!(
            "/subscriptions/{SUB}/resourceGroups/ctl/providers/Microsoft.App/managedEnvironments/ctl-env"
        );
        let source = w
            .source
            .with_rbac(move || -> Box<dyn super::super::isolation::Rbac> {
                if live {
                    counter.set(counter.get() + 1);
                    Box::new(Inherited {
                        group: rg.clone(),
                        identity: identity.clone(),
                        host: host.clone(),
                        environment: environment.clone(),
                        relaxed,
                    })
                } else {
                    Box::new(Denied(counter.clone()))
                }
            });
        let result = source
            .isolation()
            .map(|proved| proved.map(|proved| proved.actuator_object_id))
            .map_err(|error| error.code.to_string());
        (result, reads.get())
    }

    #[test]
    fn an_inherited_attestation_is_parsed_strictly_and_still_proven_live() {
        let good = json!({"attested_by": "platform-security",
            "principals": [INHERITED_OID.to_uppercase()]});
        // Unattested, the subscription-scope Owner refuses as before.
        let (result, reads) = attested_outcome(None, true);
        assert_eq!(result, Err("isolation_unproven".into()));
        assert!(reads >= 1);
        // Attested, the same live boundary is proven.
        assert_eq!(
            attested_outcome(Some(good.clone()), true).0,
            Ok(Some(ACTUATOR_OID.into()))
        );
        // A well-formed attestation leaves the other proofs untouched.
        assert_eq!(
            outcome(
                Some(attested_record(Some(good.clone())).0),
                Ok(cores(1.0, 3.0)),
                profile()
            ),
            "ok"
        );
        // The attestation is only a claim: an unreadable boundary refuses.
        let (result, reads) = attested_outcome(Some(good.clone()), false);
        assert_eq!(result, Err("isolation_unproven".into()));
        assert!(reads >= 1);
        // A malformed attestation is an invalid record, read nowhere.
        let mut extra = good.clone();
        extra["expires"] = json!(1);
        let mut unnamed = good.clone();
        unnamed["attested_by"] = json!("");
        let mut control = good.clone();
        control["attested_by"] = json!("a\u{7}b");
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove("attested_by");
        for bad in [
            extra,
            unnamed,
            control,
            missing,
            json!({"attested_by": "x", "principals": []}),
            json!({"attested_by": "x", "principals": ["not-a-guid"]}),
            json!({"attested_by": "x", "principals": [INHERITED_OID, INHERITED_OID.to_uppercase()]}),
            json!({"attested_by": "x", "principals": [ACTUATOR_OID.to_uppercase()]}),
            json!({"attested_by": "x", "principals": [INHERITED_OID, ACTUATOR_OID]}),
            json!(null),
            json!([INHERITED_OID]),
        ] {
            assert_eq!(
                attested_outcome(Some(bad.clone()), true),
                (Err("preflight_record_invalid".into()), 0),
                "{bad}"
            );
            // The whole record is invalid, so no other proof resolves.
            assert_eq!(
                outcome(
                    Some(attested_record(Some(bad.clone())).0),
                    Ok(cores(1.0, 3.0)),
                    profile()
                ),
                "preflight_record_invalid",
                "{bad}"
            );
        }
    }

    #[test]
    fn workload_identities_are_strict_distinct_in_group_and_not_the_actuator() {
        let (mut doc, group, _, _) = attested_record(None);
        let prefix = format!("{group}/providers/Microsoft.ManagedIdentity/userAssignedIdentities");
        let controller = format!("{prefix}/controller");
        doc["isolation"]["actuator_identity"] = json!(controller);
        let writer = format!("{prefix}/writer");
        let reader = format!("{prefix}/reader");
        doc["isolation"]["workload_identities"] = json!([writer, reader]);
        let section = Record::parse(&bytes(&doc)).unwrap().isolation.unwrap();
        assert_eq!(
            section.workloads().unwrap(),
            [writer.to_ascii_lowercase(), reader.to_ascii_lowercase()].into()
        );
        for bad in [
            json!(null),
            json!([]),
            json!(writer),
            json!([group]),
            json!([writer, writer.to_uppercase()]),
            json!([controller.to_uppercase()]),
            json!([writer.replace("/tenants/", "/tenants-other/")]),
            json!([format!("{prefix}/bad.name")]),
        ] {
            doc["isolation"]["workload_identities"] = bad;
            assert_eq!(
                Record::parse(&bytes(&doc)).unwrap_err().code,
                "preflight_record_invalid"
            );
        }
    }

    #[test]
    fn relaxed_actuator_roles_are_parsed_strictly_and_still_proven_live() {
        let relaxed = |roles: Option<Value>| {
            let (mut declared, rg, identity, host) = attested_record(None);
            if let Some(roles) = roles {
                declared["isolation"]["relaxed_actuator_roles"] = roles;
            }
            (declared, rg, identity, host)
        };
        let run = |roles: Option<Value>, live: bool, relaxed_grant: bool| {
            let (declared, rg, identity, host) = relaxed(roles);
            live_outcome(declared, rg, identity, host, live, relaxed_grant)
        };
        let good = json!([CONTAINER_APPS_CONTRIBUTOR.to_uppercase()]);
        // Undeclared, the built-in role is not the exact create literal.
        let (result, reads) = run(None, true, true);
        assert_eq!(result, Err("isolation_unproven".into()));
        assert!(reads >= 1);
        // Declared, the same live boundary is proven.
        assert_eq!(
            run(Some(good.clone()), true, true).0,
            Ok(Some(ACTUATOR_OID.into()))
        );
        // Declaring it changes nothing for a strict actuator that also
        // faces the unattested inherited Owner.
        assert_eq!(
            run(Some(good.clone()), true, false).0,
            Err("isolation_unproven".into())
        );
        // A well-formed list leaves the other proofs untouched.
        assert_eq!(
            outcome(
                Some(relaxed(Some(good.clone())).0),
                Ok(cores(1.0, 3.0)),
                profile()
            ),
            "ok"
        );
        // The list is only a claim: an unreadable boundary refuses.
        let (result, reads) = run(Some(good.clone()), false, true);
        assert_eq!(result, Err("isolation_unproven".into()));
        assert!(reads >= 1);
        // A malformed list is an invalid record, read nowhere.
        for bad in [
            json!(null),
            json!([]),
            json!(CONTAINER_APPS_CONTRIBUTOR),
            json!([
                CONTAINER_APPS_CONTRIBUTOR,
                CONTAINER_APPS_CONTRIBUTOR.to_uppercase()
            ]),
            json!(["b24988ac-6180-42a0-ab88-20f7382dd24c"]),
            json!(["not-a-guid"]),
            json!([1]),
        ] {
            assert_eq!(
                run(Some(bad.clone()), true, true),
                (Err("preflight_record_invalid".into()), 0),
                "{bad}"
            );
            assert_eq!(
                outcome(
                    Some(relaxed(Some(bad.clone())).0),
                    Ok(cores(1.0, 3.0)),
                    profile()
                ),
                "preflight_record_invalid",
                "{bad}"
            );
        }
    }

    /// A live check's refusal: its code and a fixed label, never the error's
    /// message, which may name scopes or principals.
    type Refusal = (&'static str, &'static str);

    /// [`super::super::isolation::evaluate`]'s refusal when a principal
    /// outside the boundary holds a privileged grant.
    const UNTRUSTED: &str =
        "an untrusted principal can create apps, act as the actuator or change grants";

    /// The live check's inputs: the admin directory holding the operator's
    /// record and the managed identity's client ID, both nonempty.
    fn live_inputs(var: impl Fn(&str) -> Option<String>) -> Result<(PathBuf, String), Refusal> {
        let input = |name: &str| var(name).filter(|value| !value.trim().is_empty());
        match (input("VLITE_LIVE_ADMIN_DIR"), input("VLITE_LIVE_CLIENT_ID")) {
            (Some(dir), Some(client)) => Ok((PathBuf::from(dir), client)),
            _ => Err(("live_input_missing", "admin_dir_and_client_id_required")),
        }
    }

    /// The live check's only output: the proven digest line, or a refusal.
    fn live_verdict(
        proved: Result<Option<super::super::isolation::Isolated>, ApiError>,
    ) -> Result<String, Refusal> {
        match proved {
            Ok(Some(isolated)) => Ok(format!("isolation_proven digest={}", isolated.digest)),
            Ok(None) => Err(("isolation_record_missing", "record_or_isolation_absent")),
            Err(error) => Err((
                error.code,
                match (error.code, error.message.as_str()) {
                    ("preflight_record_invalid", _) => "record_schema_mismatch",
                    ("isolation_unproven", UNTRUSTED) => "untrusted_principal",
                    ("isolation_unproven", _) => "boundary_not_proven",
                    _ => "refused",
                },
            )),
        }
    }

    #[test]
    fn the_live_isolation_check_prints_only_a_digest_or_a_fixed_refusal() {
        let inputs = |dir: Option<&str>, client: Option<&str>| {
            live_inputs(|name| match name {
                "VLITE_LIVE_ADMIN_DIR" => dir.map(String::from),
                "VLITE_LIVE_CLIENT_ID" => client.map(String::from),
                _ => None,
            })
            .map_err(|(code, _)| code)
        };
        for (dir, client) in [
            (None, Some("c")),
            (Some("d"), None),
            (Some(""), Some("c")),
            (Some("d"), Some(" ")),
        ] {
            assert_eq!(inputs(dir, client), Err("live_input_missing"));
        }
        assert_eq!(
            inputs(Some("d"), Some("c")),
            Ok((PathBuf::from("d"), "c".to_owned()))
        );
        let verdict = |declared: Option<Value>, live: bool, relaxed: bool| {
            let w = world(
                declared.as_ref().map(bytes).as_deref(),
                Ok(cores(0.0, 10.0)),
            );
            let (_, rg, identity, host) = attested_record(None);
            let environment = format!(
                "/subscriptions/{SUB}/resourceGroups/ctl/providers/Microsoft.App/managedEnvironments/ctl-env"
            );
            let reads = std::rc::Rc::new(std::cell::Cell::new(0));
            let counter = reads.clone();
            let source = w
                .source
                .with_rbac(move || -> Box<dyn super::super::isolation::Rbac> {
                    counter.set(counter.get() + 1);
                    if live {
                        Box::new(Inherited {
                            group: rg.clone(),
                            identity: identity.clone(),
                            host: host.clone(),
                            environment: environment.clone(),
                            relaxed,
                        })
                    } else {
                        Box::new(Denied(counter.clone()))
                    }
                });
            (live_verdict(source.isolation()), reads.get())
        };
        // No record, or one without an isolation section, refuses unread.
        let missing = Err(("isolation_record_missing", "record_or_isolation_absent"));
        assert_eq!(verdict(None, true, true), (missing.clone(), 0));
        assert_eq!(verdict(Some(record()), true, true), (missing, 0));
        // A malformed record refuses unread.
        let (strict, ..) = attested_record(None);
        let mut declared = strict.clone();
        declared["isolation"]["relaxed_actuator_roles"] = json!([]);
        assert_eq!(
            verdict(Some(declared.clone()), true, true),
            (
                Err(("preflight_record_invalid", "record_schema_mismatch")),
                0
            )
        );
        // An unreadable host is a generic refusal.
        declared["isolation"]["relaxed_actuator_roles"] = json!([CONTAINER_APPS_CONTRIBUTOR]);
        let (refused, reads) = verdict(Some(declared.clone()), false, true);
        assert_eq!(refused, Err(("isolation_unproven", "boundary_not_proven")));
        assert!(reads >= 1);
        // The unattested subscription Owner is the untrusted-principal
        // refusal, labelled apart from every other unproven boundary.
        assert_eq!(
            verdict(Some(strict.clone()), true, false).0,
            Err(("isolation_unproven", "untrusted_principal"))
        );
        // An undeclared relaxed grant is another refusal, not that one.
        assert_eq!(
            verdict(Some(strict), true, true).0,
            Err(("isolation_unproven", "boundary_not_proven"))
        );
        // A proven boundary prints its digest and nothing else.
        let line = verdict(Some(declared), true, true).0.unwrap();
        let digest = line.strip_prefix("isolation_proven digest=").unwrap();
        assert!(is_hex(digest, 64), "{line}");
    }

    /// OD-002, run by an operator on Linux as the actuator's managed
    /// identity, never in CI: the production source proves the record's
    /// declared boundary from live ARM reads.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "live Azure: needs VLITE_LIVE_ADMIN_DIR and VLITE_LIVE_CLIENT_ID"]
    fn live_managed_identity_isolation() {
        let verdict = live_inputs(|name| std::env::var(name).ok()).and_then(|(dir, client)| {
            live_verdict(Source::production(&dir, Some(client)).isolation())
        });
        match verdict {
            Ok(line) => println!("{line}"),
            Err((code, reason)) => panic!("code={code} reason={reason}"),
        }
    }
}
