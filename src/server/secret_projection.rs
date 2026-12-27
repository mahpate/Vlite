//! Runtime secret-projection witness (design-tenant-provisioning PRD, "ACA
//! app-secret materialization contract"): a value-free report of the files
//! actually mounted under `/run/vlite` for this replica's HA role and secret
//! generation, added to `/ready` as `secret_projection`.
//!
//! Opt-in by four non-secret environment variables (`ENV_*`), all or none.
//! Each `/ready` reads the role's mounted files (bounded, following the
//! kubelet's `..data` links), hashes each file's bytes and zeroes them, and
//! reports the binding, the file names and one canonical digest:
//!
//! ```text
//! vlite.ha-secret-projection/1\n
//! deployment_id=<id>\n app_name=<app>\n role=<role>\n generation=<n>\n
//! file=<name> sha256=<hex of file bytes>\n   (one per file, names in byte order)
//! ```
//!
//! `projection_sha256` is the SHA-256 of that text. The materialization plan's
//! per-entry digests reproduce it offline (`secret-projection.ps1`). No file
//! content or per-file digest is returned or logged. A missing, unreadable,
//! oversized or unplanned file makes `/ready` fail with a 503 that names only
//! the files. This is a producer only: it does not authenticate the replica,
//! prove every replica was observed, or qualify anything.

use super::{ApiError, StatusCode, Value, gateway_trust, hex, json};
#[cfg(test)]
use super::{Database, Service, router};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

pub const SCHEMA: &str = "vlite.ha-secret-projection/1";
pub const ENV_DEPLOYMENT_ID: &str = "VLITE_HA_PROJECTION_DEPLOYMENT_ID";
pub const ENV_APP_NAME: &str = "VLITE_HA_PROJECTION_APP_NAME";
pub const ENV_ROLE: &str = "VLITE_HA_PROJECTION_ROLE";
pub const ENV_GENERATION: &str = "VLITE_HA_PROJECTION_GENERATION";
const MOUNT: &str = "/run/vlite";
/// The largest runtime configuration bound (`gateway_trust::MAX_CONFIG_BYTES`).
const MAX_FILE_BYTES: u64 = 65_536;

/// The mounted file names per role, in byte order. `capacity` is a writer
/// started with `--writer-image-capacity-file` (disposable-v1, DD-009 S2
/// section 8), whose measured capacity profile is projected beside its
/// archive policy. `templates.ps1` projects every set and
/// `secret-materialization.ps1` plans the legacy ones;
/// `disposable-writer-template.test.ps1` compares all three as written here.
fn role_files(role: &str, capacity: bool) -> Option<&'static [&'static str]> {
    match (role, capacity) {
        ("gateway", false) => Some(&[
            "control-target.json",
            "gateway.json",
            "public-keys.json",
            "signing-key",
        ]),
        ("writer", false) => Some(&[
            "archive-policy.json",
            "archive-target.json",
            "control-target.json",
            "public-keys.json",
            "trust.json",
        ]),
        ("writer", true) => Some(&[
            "archive-policy.json",
            "archive-target.json",
            "control-target.json",
            "public-keys.json",
            "trust.json",
            "writer-image-capacity.json",
        ]),
        ("reader", false) => Some(&[
            "archive-target.json",
            "control-target.json",
            "public-keys.json",
            "reader.json",
            "trust.json",
        ]),
        _ => None,
    }
}

/// The deployment, app, role and generation this replica's mounted secret
/// files must belong to.
#[derive(Clone, Debug)]
pub struct SecretProjection {
    deployment_id: String,
    app_name: String,
    role: &'static str,
    generation: u32,
    files: &'static [&'static str],
    dir: PathBuf,
}

fn invalid(detail: &str) -> String {
    format!("secret_projection_binding_invalid: {detail}")
}

fn grammar(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= max
        && bytes[0].is_ascii_alphanumeric()
        && !bytes[0].is_ascii_uppercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase() || *byte == b'-')
}

impl SecretProjection {
    pub(super) fn valid_deployment_id(id: &str) -> bool {
        grammar(id, 63)
    }

    /// `None` when no binding variable is set; an error when only some are,
    /// or any is malformed.
    pub fn from_env() -> Result<Option<Self>, String> {
        Self::from_vars(|name| std::env::var_os(name), PathBuf::from(MOUNT))
    }

    fn from_vars(
        get: impl Fn(&str) -> Option<OsString>,
        dir: PathBuf,
    ) -> Result<Option<Self>, String> {
        let values = [ENV_DEPLOYMENT_ID, ENV_APP_NAME, ENV_ROLE, ENV_GENERATION].map(&get);
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let [
            Some(deployment_id),
            Some(app_name),
            Some(role),
            Some(generation),
        ] = values
        else {
            return Err(invalid(
                "set all of VLITE_HA_PROJECTION_DEPLOYMENT_ID, _APP_NAME, _ROLE and _GENERATION, or none",
            ));
        };
        let text = |value: OsString, name: &str| {
            value
                .into_string()
                .map_err(|_| invalid(&format!("{name} is not UTF-8")))
        };
        let deployment_id = text(deployment_id, ENV_DEPLOYMENT_ID)?;
        let app_name = text(app_name, ENV_APP_NAME)?;
        let role = text(role, ENV_ROLE)?;
        let generation = text(generation, ENV_GENERATION)?;
        Self::bind(deployment_id, app_name, &role, &generation, dir).map(Some)
    }

    /// Checks a binding's grammar and plans its role's files.
    fn bind(
        deployment_id: String,
        app_name: String,
        role: &str,
        generation: &str,
        dir: PathBuf,
    ) -> Result<Self, String> {
        if !Self::valid_deployment_id(&deployment_id) {
            return Err(invalid(
                "deployment ID must match ^[a-z0-9][a-z0-9-]{0,62}$",
            ));
        }
        if !grammar(&app_name, 32) || app_name.ends_with('-') {
            return Err(invalid("app name must be a lowercase ACA app name"));
        }
        let (role, files) = ["gateway", "writer", "reader"]
            .into_iter()
            .find(|known| *known == role)
            .and_then(|known| Some((known, role_files(known, false)?)))
            .ok_or_else(|| invalid("role must be gateway, writer or reader"))?;
        let generation = generation
            .parse::<u32>()
            .ok()
            .filter(|value| {
                (1..=i32::MAX as u32).contains(value) && value.to_string() == generation
            })
            .ok_or_else(|| invalid("generation must be a canonical positive integer"))?;
        Ok(Self {
            deployment_id,
            app_name,
            role,
            generation,
            files,
            dir,
        })
    }

    /// Refuses a binding whose role is not the role this process serves.
    pub fn require_role(&self, serving: &str) -> Result<(), String> {
        if self.role == serving {
            Ok(())
        } else {
            Err(invalid(&format!(
                "role {} does not match the {serving} this process serves",
                self.role
            )))
        }
    }

    /// Plans the measured capacity profile of a writer started with
    /// `--writer-image-capacity-file` (`capacity_file`, disposable-v1): the
    /// file is then required. Without the flag the plan is unchanged, so a
    /// mounted capacity profile stays unplanned.
    pub fn plan_writer_image_capacity(self, capacity_file: bool) -> Result<Self, String> {
        if !capacity_file {
            return Ok(self);
        }
        let files = role_files(self.role, true).ok_or_else(|| {
            invalid(&format!(
                "the {} role reads no writer image capacity file",
                self.role
            ))
        })?;
        Ok(Self { files, ..self })
    }

    pub(super) fn matches_writer(
        &self,
        operation: &str,
        archive: &super::cloud_backup::Target,
    ) -> Result<bool, String> {
        let namespace = format!("tenants/{}/", self.deployment_id);
        let control = super::cloud_recovery::read_target(&self.dir.join("control-target.json"))
            .map_err(|error| format!("control projection store: {error}"))?;
        Ok(self.role == "writer"
            && self.generation == 1
            && Some(self.files) == role_files("writer", true)
            && archive.prefix.starts_with(&namespace)
            && control.prefix.starts_with(&namespace)
            && control.auth == archive.auth
            && control.client_id == archive.client_id
            && !control.shares_container(archive)
            && super::tenant_provisioning::writer_app(operation).as_deref() == Some(&self.app_name))
    }

    /// The binding a declared environment states (`get` returns the value of
    /// a binding variable it sets), checked exactly as [`Self::from_env`]
    /// checks the process's: reader profile admission
    /// (R-WAUTH-READER-ADOPTION). Returns `(deployment, app, role,
    /// generation)`; `None` when no variable is set.
    pub(crate) fn declared(
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<(String, String, &'static str, u32)>, String> {
        Self::from_vars(|name| get(name).map(OsString::from), PathBuf::from(MOUNT))
            .map(|binding| binding.map(|b| (b.deployment_id, b.app_name, b.role, b.generation)))
    }

    /// Public gateway `/ready` must not expose a fingerprint of its secret files.
    pub(super) fn ready_report(&self) -> Result<Option<Value>, ApiError> {
        if self.role == "gateway" {
            return Ok(None);
        }
        self.report().map(Some)
    }

    #[cfg(test)]
    pub(super) fn for_test(
        deployment_id: &str,
        app_name: &str,
        role: &str,
        generation: &str,
        dir: &Path,
    ) -> Result<Self, String> {
        let vars = [
            (ENV_DEPLOYMENT_ID, deployment_id),
            (ENV_APP_NAME, app_name),
            (ENV_ROLE, role),
            (ENV_GENERATION, generation),
        ];
        Self::from_vars(
            |name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| OsString::from(value))
            },
            dir.to_owned(),
        )
        .map(|binding| binding.expect("all variables set"))
    }

    /// Hashes the mounted files now; never returns their contents.
    pub(super) fn report(&self) -> Result<Value, ApiError> {
        let entries = std::fs::read_dir(&self.dir).map_err(|error| {
            unavailable(format!("cannot list the secret mount: {}", error.kind()))
        })?;
        let mut unplanned = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                unavailable(format!("cannot list the secret mount: {}", error.kind()))
            })?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // The kubelet's atomic-writer internals (`..data`, `..<timestamp>`).
            if name.starts_with("..") {
                continue;
            }
            if !self.files.contains(&name.as_ref()) {
                unplanned.push(name.into_owned());
            }
        }
        let mut missing = Vec::new();
        let mut digests = Vec::with_capacity(self.files.len());
        for name in self.files {
            let path = self.dir.join(name);
            match std::fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => return Err(unavailable(format!("{name} is not a regular file"))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing.push(*name);
                    continue;
                }
                Err(error) => return Err(unavailable(format!("{name}: {}", error.kind()))),
            }
            let mut bytes =
                gateway_trust::read_bounded(&path, MAX_FILE_BYTES, name).map_err(unavailable)?;
            digests.push(hex(&Sha256::digest(&bytes)));
            bytes.fill(0);
        }
        if !missing.is_empty() || !unplanned.is_empty() {
            unplanned.sort();
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "secret_projection_incomplete",
                format!(
                    "mounted secret files differ from the {} generation {} projection; missing: [{}], unplanned: [{}]",
                    self.role,
                    self.generation,
                    missing.join(","),
                    unplanned.join(",")
                ),
            ));
        }
        Ok(self.witness(&digests))
    }

    /// The witness of one SHA-256 per planned file (in plan order): the
    /// canonical text's digest and the binding. Reads nothing.
    fn witness(&self, digests: &[String]) -> Value {
        let mut canonical = format!(
            "{SCHEMA}\ndeployment_id={}\napp_name={}\nrole={}\ngeneration={}\n",
            self.deployment_id, self.app_name, self.role, self.generation
        );
        for (name, digest) in self.files.iter().zip(digests) {
            canonical.push_str(&format!("file={name} sha256={digest}\n"));
        }
        json!({
            "schema": SCHEMA,
            "deployment_id": self.deployment_id,
            "app_name": self.app_name,
            "role": self.role,
            "generation": self.generation,
            "files": self.files,
            "projection_sha256": hex(&Sha256::digest(canonical.as_bytes())),
        })
    }

    /// The witness a disposable-v1 writer's `/ready` reports when its six
    /// mounted files have these reviewed SHA-256 digests (file name to
    /// lowercase hex): the controller's expected writer witness. The binding
    /// is checked as [`Self::from_env`] checks it; `digests` must name
    /// exactly the writer's capacity-bearing files. Reads no file.
    pub(in crate::server) fn expected_writer(
        deployment_id: &str,
        app_name: &str,
        generation: u32,
        digests: &serde_json::Map<String, Value>,
    ) -> Result<Value, String> {
        Self::bind(
            deployment_id.to_owned(),
            app_name.to_owned(),
            "writer",
            &generation.to_string(),
            PathBuf::from(MOUNT),
        )?
        .plan_writer_image_capacity(true)?
        .expected(digests)
    }

    pub(super) fn expected_reader(
        deployment_id: &str,
        app_name: &str,
        generation: u64,
        digests: &serde_json::Map<String, Value>,
    ) -> Result<Value, String> {
        Self::bind(
            deployment_id.to_owned(),
            app_name.to_owned(),
            "reader",
            &generation.to_string(),
            PathBuf::from(MOUNT),
        )?
        .expected(digests)
    }

    fn expected(&self, digests: &serde_json::Map<String, Value>) -> Result<Value, String> {
        if digests.len() != self.files.len()
            || self.files.iter().any(|name| !digests.contains_key(*name))
        {
            return Err(format!(
                "secret_projection_digests_invalid: name exactly the {}'s files [{}]",
                self.role,
                self.files.join(",")
            ));
        }
        let digests = self
            .files
            .iter()
            .map(|name| {
                digests[*name]
                    .as_str()
                    .filter(|digest| super::cloud_backup::is_sha256(digest))
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        format!(
                            "secret_projection_digests_invalid: {name} must have one lowercase hex SHA-256"
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.witness(&digests))
    }
}

fn unavailable(detail: String) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "secret_projection_unavailable",
        format!("the mounted secret projection cannot be witnessed: {detail}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    const VECTOR: &str = include_str!("../../tests/fixtures/ha/secret-projection-vector.json");

    fn vector() -> Value {
        serde_json::from_str(VECTOR).unwrap()
    }

    /// The shared test-only vector, mounted into a fresh directory.
    fn mounted(vector: &Value) -> (tempfile::TempDir, SecretProjection) {
        let dir = tempfile::tempdir().unwrap();
        for (name, contents) in vector["files"].as_object().unwrap() {
            std::fs::write(dir.path().join(name), contents.as_str().unwrap()).unwrap();
        }
        let binding = &vector["binding"];
        let projection = SecretProjection::for_test(
            binding["deployment_id"].as_str().unwrap(),
            binding["app_name"].as_str().unwrap(),
            binding["role"].as_str().unwrap(),
            &binding["generation"].to_string(),
            dir.path(),
        )
        .unwrap();
        (dir, projection)
    }

    fn assert_no_contents(text: &str, vector: &Value) {
        for contents in vector["files"].as_object().unwrap().values() {
            assert!(!text.contains(contents.as_str().unwrap()), "{text}");
        }
    }

    #[test]
    fn the_report_matches_the_shared_cross_language_vector_without_contents() {
        let vector = vector();
        let (_dir, projection) = mounted(&vector);
        let report = projection.report().unwrap();
        assert_eq!(
            report,
            json!({
                "schema": SCHEMA,
                "deployment_id": "test-ha",
                "app_name": "test-gateway",
                "role": "gateway",
                "generation": 7,
                "files": ["control-target.json", "gateway.json", "public-keys.json", "signing-key"],
                "projection_sha256": vector["projection_sha256"],
            })
        );
        assert_no_contents(&report.to_string(), &vector);
    }

    #[test]
    fn the_digest_binds_contents_and_every_binding_field() {
        let vector = vector();
        let (dir, projection) = mounted(&vector);
        let base = projection.report().unwrap()["projection_sha256"].clone();
        for (deployment, app, generation) in [
            ("other-ha", "test-gateway", "7"),
            ("test-ha", "other-gateway", "7"),
            ("test-ha", "test-gateway", "8"),
        ] {
            let rebound =
                SecretProjection::for_test(deployment, app, "gateway", generation, dir.path())
                    .unwrap();
            assert_ne!(rebound.report().unwrap()["projection_sha256"], base);
        }
        std::fs::write(dir.path().join("signing-key"), "test-only-other-seed").unwrap();
        assert_ne!(projection.report().unwrap()["projection_sha256"], base);
        // A writer binding over gateway files is incomplete, not re-labelled.
        let writer =
            SecretProjection::for_test("test-ha", "test-gateway", "writer", "7", dir.path())
                .unwrap();
        assert_eq!(
            writer.report().unwrap_err().code,
            "secret_projection_incomplete"
        );
    }

    #[test]
    fn missing_unplanned_unreadable_or_oversized_files_fail_closed_by_name_only() {
        let vector = vector();
        let (dir, projection) = mounted(&vector);
        std::fs::create_dir(dir.path().join("..data")).unwrap();
        assert!(projection.report().is_ok(), "kubelet internals are ignored");

        std::fs::remove_file(dir.path().join("signing-key")).unwrap();
        let error = projection.report().unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "secret_projection_incomplete"
            )
        );
        assert!(
            error.message.contains("missing: [signing-key]"),
            "{}",
            error.message
        );
        assert_no_contents(&error.message, &vector);

        std::fs::write(dir.path().join("signing-key"), "test-only-not-a-seed").unwrap();
        std::fs::write(dir.path().join("admin-token"), "test-only-admin").unwrap();
        let error = projection.report().unwrap_err();
        assert_eq!(error.code, "secret_projection_incomplete");
        assert!(
            error.message.contains("unplanned: [admin-token]"),
            "{}",
            error.message
        );
        assert!(!error.message.contains("test-only-admin"));
        std::fs::remove_file(dir.path().join("admin-token")).unwrap();

        std::fs::write(
            dir.path().join("gateway.json"),
            vec![b'x'; MAX_FILE_BYTES as usize + 1],
        )
        .unwrap();
        assert_eq!(
            projection.report().unwrap_err().code,
            "secret_projection_unavailable"
        );
        std::fs::remove_file(dir.path().join("gateway.json")).unwrap();
        std::fs::create_dir(dir.path().join("gateway.json")).unwrap();
        assert_eq!(
            projection.report().unwrap_err().code,
            "secret_projection_unavailable"
        );

        let gone = SecretProjection::for_test(
            "test-ha",
            "test-gateway",
            "gateway",
            "7",
            &dir.path().join("absent"),
        )
        .unwrap();
        assert_eq!(
            gone.report().unwrap_err().code,
            "secret_projection_unavailable"
        );
    }

    #[test]
    fn the_binding_is_all_or_none_and_canonical() {
        let dir = PathBuf::from("/nonexistent");
        assert!(
            SecretProjection::from_vars(|_| None, dir.clone())
                .unwrap()
                .is_none()
        );
        let partial = SecretProjection::from_vars(
            |name| (name == ENV_ROLE).then(|| OsString::from("gateway")),
            dir.clone(),
        );
        assert!(
            partial
                .unwrap_err()
                .starts_with("secret_projection_binding_invalid")
        );
        for (deployment, app, role, generation) in [
            ("Test-ha", "app", "gateway", "1"),
            ("-ha", "app", "gateway", "1"),
            ("test\nha", "app", "gateway", "1"),
            ("test-ha", "app-", "gateway", "1"),
            ("test-ha", "a".repeat(33).as_str(), "gateway", "1"),
            ("test-ha", "app", "worker", "1"),
            ("test-ha", "app", "Gateway", "1"),
            ("test-ha", "app", "gateway", "0"),
            ("test-ha", "app", "gateway", "07"),
            ("test-ha", "app", "gateway", "+7"),
            ("test-ha", "app", "gateway", "2147483648"),
        ] {
            assert!(
                SecretProjection::for_test(deployment, app, role, generation, &dir).is_err(),
                "{deployment:?} {app:?} {role:?} {generation:?}"
            );
        }
        let writer = SecretProjection::for_test("test-ha", "app", "writer", "1", &dir).unwrap();
        assert!(writer.require_role("writer").is_ok());
        assert!(writer.require_role("reader").is_err());
        assert!(writer.require_role("gateway").is_err());
    }

    async fn ready(service: Service) -> (StatusCode, Value) {
        let response = router(service)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    fn backend() -> Service {
        Service::new(Database::create_in_memory(1, crate::CreateOptions::default()).unwrap())
    }

    #[tokio::test]
    async fn backend_ready_reports_the_witness_only_when_bound() {
        let (status, body) = ready(backend()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.get("secret_projection").is_none(), "{body}");

        let mut vector = vector();
        vector["binding"]["role"] = json!("writer");
        vector["binding"]["app_name"] = json!("test-writer");
        vector["files"] = json!({
            "archive-policy.json": "{\"test\":\"writer-archive-policy\"}",
            "archive-target.json": "{\"test\":\"writer-archive-target\"}",
            "control-target.json": "{\"test\":\"writer-control-target\"}",
            "public-keys.json": "{\"test\":\"verify\"}",
            "trust.json": "{\"test\":\"writer-trust\"}",
        });
        let (dir, projection) = mounted(&vector);
        let (status, body) =
            ready(backend().with_secret_projection(Some(projection.clone()))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "ready");
        assert_eq!(body["secret_projection"], projection.report().unwrap());
        assert_no_contents(&body.to_string(), &vector);

        std::fs::remove_file(dir.path().join("trust.json")).unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(projection))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body["error"]["code"], "secret_projection_incomplete",
            "{body}"
        );
        assert_no_contents(&body.to_string(), &vector);
    }

    /// The mount `templates.ps1` projects for a disposable-v1 writer: the
    /// writer's five files and its measured capacity profile.
    fn disposable_writer() -> Value {
        let mut vector = vector();
        vector["binding"]["role"] = json!("writer");
        vector["binding"]["app_name"] = json!("test-writer");
        vector["files"] = json!({
            "archive-policy.json": "test-only-writer-archive-policy",
            "archive-target.json": "test-only-writer-archive-target",
            "control-target.json": "test-only-writer-control-target",
            "public-keys.json": "test-only-verify",
            "trust.json": "test-only-writer-trust",
            "writer-image-capacity.json": "test-only-writer-image-capacity",
        });
        vector
    }

    #[test]
    fn only_a_writer_plans_its_capacity_profile_and_the_digest_binds_it() {
        let vector = disposable_writer();
        let (dir, projection) = mounted(&vector);
        assert_eq!(
            projection
                .clone()
                .plan_writer_image_capacity(false)
                .unwrap()
                .files,
            projection.files
        );
        let planned = projection.plan_writer_image_capacity(true).unwrap();
        let report = planned.report().unwrap();
        assert_eq!(
            report["files"],
            json!([
                "archive-policy.json",
                "archive-target.json",
                "control-target.json",
                "public-keys.json",
                "trust.json",
                "writer-image-capacity.json",
            ])
        );
        assert_no_contents(&report.to_string(), &vector);
        std::fs::write(
            dir.path().join("writer-image-capacity.json"),
            "test-only-other-capacity",
        )
        .unwrap();
        assert_ne!(
            planned.report().unwrap()["projection_sha256"],
            report["projection_sha256"]
        );
        for role in ["gateway", "reader"] {
            let other =
                SecretProjection::for_test("test-ha", "test-app", role, "7", dir.path()).unwrap();
            let error = other.clone().plan_writer_image_capacity(true).unwrap_err();
            assert!(
                error.starts_with("secret_projection_binding_invalid"),
                "{error}"
            );
            assert_eq!(
                other
                    .clone()
                    .plan_writer_image_capacity(false)
                    .unwrap()
                    .files,
                other.files
            );
        }
    }

    #[tokio::test]
    async fn a_disposable_writer_is_ready_only_with_its_planned_capacity_file() {
        let vector = disposable_writer();
        let (dir, projection) = mounted(&vector);
        // vlite-server plans the file for a writer started with
        // --writer-image-capacity-file (disposable-v1).
        let planned = projection.clone().plan_writer_image_capacity(true).unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(planned.clone()))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["secret_projection"], planned.report().unwrap());
        assert_no_contents(&body.to_string(), &vector);

        // Without the flag the plan is unchanged: the capacity file is unplanned.
        let unflagged = projection.plan_writer_image_capacity(false).unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(unflagged))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "secret_projection_incomplete");
        let message = body["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("missing: [], unplanned: [writer-image-capacity.json]"),
            "{message}"
        );

        // With it, the file is required.
        std::fs::remove_file(dir.path().join("writer-image-capacity.json")).unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(planned))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "secret_projection_incomplete");
        let message = body["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("missing: [writer-image-capacity.json], unplanned: []"),
            "{message}"
        );
        assert_no_contents(&body.to_string(), &vector);
    }

    /// The reviewed per-file digests of a vector's files.
    fn reviewed(vector: &Value) -> serde_json::Map<String, Value> {
        vector["files"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, contents)| {
                let digest = hex(&Sha256::digest(contents.as_str().unwrap()));
                (name.clone(), json!(digest))
            })
            .collect()
    }

    #[tokio::test]
    async fn the_expected_writer_witness_is_the_mounted_ready_report_for_any_capacity() {
        let mut vector = disposable_writer();
        let (dir, projection) = mounted(&vector);
        let planned = projection.plan_writer_image_capacity(true).unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(planned.clone()))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let expected =
            SecretProjection::expected_writer("test-ha", "test-writer", 7, &reviewed(&vector))
                .unwrap();
        assert_eq!(expected, body["secret_projection"]);
        assert_no_contents(&expected.to_string(), &vector);

        // The claiming member's own capacity profile is the sixth digest.
        vector["files"]["writer-image-capacity.json"] = json!("test-only-claimant-capacity");
        std::fs::write(
            dir.path().join("writer-image-capacity.json"),
            "test-only-claimant-capacity",
        )
        .unwrap();
        let (status, body) = ready(backend().with_secret_projection(Some(planned))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(
            body["secret_projection"]["projection_sha256"],
            expected["projection_sha256"]
        );
        assert_eq!(
            SecretProjection::expected_writer("test-ha", "test-writer", 7, &reviewed(&vector))
                .unwrap(),
            body["secret_projection"]
        );

        // Every binding field is bound, up to the largest generation.
        let rebound = SecretProjection::for_test(
            "other-ha",
            "other-writer",
            "writer",
            "2147483647",
            dir.path(),
        )
        .unwrap()
        .plan_writer_image_capacity(true)
        .unwrap();
        assert_eq!(
            SecretProjection::expected_writer(
                "other-ha",
                "other-writer",
                2_147_483_647,
                &reviewed(&vector)
            )
            .unwrap(),
            rebound.report().unwrap()
        );
    }

    #[test]
    fn the_expected_writer_witness_refuses_a_malformed_binding_or_digest_set() {
        let digests = reviewed(&disposable_writer());
        let witness = |deployment: &str,
                       app: &str,
                       generation: u32,
                       digests: &serde_json::Map<String, Value>| {
            SecretProjection::expected_writer(deployment, app, generation, digests)
        };
        assert!(witness("test-ha", "test-writer", 7, &digests).is_ok());

        let long_app = "a".repeat(33);
        for (deployment, app, generation) in [
            ("", "test-writer", 7),
            ("Test-ha", "test-writer", 7),
            ("-ha", "test-writer", 7),
            ("test\nha", "test-writer", 7),
            ("test-ha", "", 7),
            ("test-ha", "test-writer-", 7),
            ("test-ha", "Test-writer", 7),
            ("test-ha", long_app.as_str(), 7),
            ("test-ha", "test-writer", 0),
            ("test-ha", "test-writer", 2_147_483_648),
            ("test-ha", "test-writer", u32::MAX),
        ] {
            let error = witness(deployment, app, generation, &digests).unwrap_err();
            assert!(
                error.starts_with("secret_projection_binding_invalid"),
                "{deployment:?} {app:?} {generation}: {error}"
            );
        }

        let refused = |digests: &serde_json::Map<String, Value>| {
            let error = witness("test-ha", "test-writer", 7, digests).unwrap_err();
            assert!(
                error.starts_with("secret_projection_digests_invalid"),
                "{error}"
            );
            for digest in digests.values().filter_map(Value::as_str) {
                assert!(digest.is_empty() || !error.contains(digest), "{error}");
            }
            error
        };
        // Exactly the six names: each one missing, or the five alone.
        for name in digests.keys() {
            let mut fewer = digests.clone();
            fewer.remove(name);
            refused(&fewer);
        }
        refused(&serde_json::Map::new());
        // No extra name, even a kubelet internal or another role's file.
        for extra in ["signing-key", "reader.json", "..data", "Trust.json", ""] {
            let mut more = digests.clone();
            more.insert(extra.to_owned(), digests["trust.json"].clone());
            refused(&more);
        }
        // One canonical lowercase SHA-256 string for each.
        let good = digests["trust.json"].as_str().unwrap().to_owned();
        assert!(good.bytes().any(|byte| byte.is_ascii_lowercase()));
        for value in [
            json!(good.to_uppercase()),
            json!(&good[1..]),
            json!(format!("{good}0")),
            json!(format!("sha256:{good}")),
            json!(format!(" {}", &good[1..])),
            json!(format!("{}g", &good[1..])),
            json!(format!("{}\u{e9}", &good[2..])),
            json!(""),
            json!([good]),
            json!({ "sha256": good }),
            json!(null),
            json!(7),
        ] {
            let mut bad = digests.clone();
            bad.insert("trust.json".to_owned(), value.clone());
            let error = refused(&bad);
            assert!(error.contains("trust.json"), "{value}: {error}");
        }
    }
}
