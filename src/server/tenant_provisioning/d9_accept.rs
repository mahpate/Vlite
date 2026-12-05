//! DD-009 decision 41 P5: `vlite-server tenant-deployment d9-accept`, the
//! drv step `d9` (the section 1.8 addendum, `dd009-d9-v1-values.md`).
//! [`accept`] is the verb's flow over a [`D9Connection`], and [`cli`] its
//! command line, with amendment 2's stdout and exit contract (the
//! addendum's section I).

use std::{ffi::OsString, path::PathBuf};

use axum::http::StatusCode;
use serde::Serialize;
use serde_json::Value;

use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, azure::ManagedIdentityClaims},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        AcceptanceObject, ArtifactRef, CampaignBinding, D9Acceptance, LiveBindings, TaggedDigest,
        acceptance_key, acceptance_object, decode_candidate, publish_acceptance,
    },
    tenant_provisioning::{
        d9_readers::authorize::acceptor_from_claims,
        drv_request::{self, D9Values, Expected},
        no_reader_sources::VerifiedCampaignC4,
    },
};

/// What d9-accept needs from its connection, before the invocation is
/// assembled. Production: `trusted_invocation::D9Connected`, the stores
/// `connect` connects from the projected target files, and the token the
/// process acquired.
pub(in crate::server) trait D9Connection {
    /// The evidence pair: its store and scope prefix (P4's single container).
    fn evidence(&self) -> (&dyn ObjectStore, &str);
    /// The claims of the managed-identity token this process acquired for
    /// its operations-store connection (decision 41 section 1.5, item 1).
    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError>;
    /// `connect`'s assembly and checks for `binding` and this C4 pair, at
    /// G's publication call point over the candidate's retained `capacity`
    /// file (`TrustedInvocation::at_publication`). Reads only.
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        capacity: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError>;
}

/// One assembled d9-accept invocation.
pub(in crate::server) trait D9Invocation {
    /// G's live bindings over this invocation.
    fn live(&self) -> &dyn LiveBindings;
    /// B's `C4Expected::SeedPreflight` verification of this invocation's
    /// C4 pair. It writes B's consumption record.
    fn verify_seed_preflight(&self) -> Result<VerifiedCampaignC4, ApiError>;
}

pub(in crate::server) struct D9Args<'a> {
    /// `--tenant`, fixed in the job template.
    pub tenant: &'a str,
    /// `--request <n>`, fixed in the job template.
    pub n: u64,
}

/// What d9-accept published or adopted, and its stored object, read back
/// once more after G verified it.
#[derive(Debug)]
pub(in crate::server) struct Accepted {
    pub acceptance: D9Acceptance,
    pub object: AcceptanceObject,
}

/// `tenant-deployment d9-accept` (decision 41 section 1.8; addendum
/// sections C-E for `d9`).
pub(in crate::server) fn accept(
    args: &D9Args<'_>,
    connection: &dyn D9Connection,
) -> Result<Accepted, ApiError> {
    let (evidence, prefix) = connection.evidence();
    let request = drv_request::read::<D9Values>(
        evidence,
        prefix,
        &Expected {
            run_id: None,
            tenant_id: args.tenant,
            binding_digest: None,
            step: "d9",
            n: args.n,
        },
    )?;
    let values = &request.values;
    let bytes = drv_request::read_artifact(
        evidence,
        prefix,
        "candidate",
        &values.candidate,
        1024 * 1024,
    )?;
    let (candidate, digest) = decode_candidate(&bytes)?;
    if candidate.binding.scope.tenant_id != args.tenant {
        return Err(mismatch(args, "tenant_id"));
    }
    if request.run_id != candidate.binding.run_id {
        return Err(mismatch(args, "run_id"));
    }
    if request.binding_digest != candidate.c4.binding_digest {
        return Err(mismatch(args, "binding_digest"));
    }
    if values.expected_candidate_digest != digest {
        return Err(mismatch(args, "expected_candidate_digest"));
    }
    if acceptance_key(&candidate.binding)?
        != format!("dd009-d9/acceptances/{}.json", values.idempotency_key)
    {
        return Err(mismatch(args, "idempotency_key"));
    }
    let acceptor = acceptor_from_claims(&connection.claims()?, &candidate.binding)?;
    let invocation = connection.assemble(
        &candidate.binding,
        &candidate.c4.foundation,
        &values.c4_packet,
        &candidate.capacity.file,
    )?;
    let (store, root) = invocation.live().operations_store()?;
    drv_request::consume(store, root, &request)?;
    let c4 = invocation.verify_seed_preflight()?;
    if c4.binding_digest() != &request.binding_digest {
        return Err(mismatch(args, "binding_digest"));
    }
    let acceptance =
        publish_acceptance(store, root, &candidate, &acceptor, &c4, invocation.live())?;
    let object = acceptance_object(store, root, &acceptance)?;
    Ok(Accepted { acceptance, object })
}

fn mismatch(args: &D9Args<'_>, field: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "drv_request_mismatch",
        format!(
            "DD-009 W6 request d9/{}: {field} differs from trusted input",
            args.n
        ),
    )
}

/// The files d9-accept's fixed args name (the addendum's section A).
pub(in crate::server) struct D9Files {
    /// `--target-file`: the control target, whose coordination store holds
    /// the operation records.
    pub control_target: PathBuf,
    /// `--shared-key-file`: its explicit key (an emulator's only).
    pub control_key: Option<PathBuf>,
    /// `--object`: the run's control-state object, beside the operation
    /// records.
    pub object: String,
    /// `--authority-target-file`: drv's archive target file.
    pub authority_target: PathBuf,
    /// `--authority-shared-key-file`.
    pub authority_key: Option<PathBuf>,
    /// `--evidence-target-file`: the run's evidence store, which holds the
    /// request.
    pub evidence_target: PathBuf,
    /// `--evidence-shared-key-file`.
    pub evidence_key: Option<PathBuf>,
}

/// d9-accept's flags: the addendum's common fixed args, `--tenant` and
/// `--request`. It takes no other flag.
const FLAGS: [&str; 10] = [
    "--target-file",
    "--object",
    "--shared-key-file",
    "--admin-dir",
    "--authority-target-file",
    "--authority-shared-key-file",
    "--evidence-target-file",
    "--evidence-shared-key-file",
    "--tenant",
    "--request",
];

/// The success line's marker (amendment 2), which is also its JSON's
/// `schema`.
pub(in crate::server) const ACCEPTED_MARKER: &str = "vlite.dd009-d9-accepted/1";
/// The refusal line's marker (amendment 2), which is also its JSON's
/// `schema`.
pub(in crate::server) const REFUSED_MARKER: &str = "vlite.dd009-d9-refused/1";

/// The success line's JSON: the acceptance object in the operations store,
/// as G read it back, and what it accepted.
#[derive(Serialize)]
struct AcceptedLine<'a> {
    accepted_at_unix_ms: u64,
    byte_length: u64,
    candidate_digest: &'a TaggedDigest,
    etag: &'a str,
    name: &'a str,
    raw_sha256: &'a str,
    schema: &'static str,
    tenant_id: &'a str,
}

/// The refusal line's JSON.
#[derive(Serialize)]
struct RefusedLine<'a> {
    code: &'a str,
    schema: &'static str,
    status: u16,
}

/// `vlite-server tenant-deployment d9-accept` (amendment 2 of the section
/// 1.8 addendum, its section I): [`accept`] for `--tenant` and
/// `--request <n>`, over the connection `connect` makes for the files the
/// args name, under `--admin-dir`'s control-state lock. `usage` is the
/// tenant-deployment usage text.
///
/// Its first stdout line, with nothing before it, is `<marker> <JSON>`
/// (campaign-binding's grammar): one line of printable ASCII, at most
/// 16 KiB, with the JSON in JCS form and the marker equal to its `schema`.
/// - On success, [`ACCEPTED_MARKER`]'s line names the acceptance object,
///   read back after publication or adoption, and the verb returns its
///   report (exit 0). If the line cannot be written, the verb fails
///   `internal_error` (exit 1), so exit 0 means it was written.
/// - On every refusal, an argument's included, [`REFUSED_MARKER`]'s line
///   carries the code and status, and the verb fails with
///   `<code>: <message>` (exit 1), which `vlite-server` prints to stderr.
pub(in crate::server) fn cli<C: D9Connection>(
    args: &[OsString],
    usage: &str,
    out: &mut dyn std::io::Write,
    connect: impl FnOnce(&D9Files) -> Result<C, ApiError>,
) -> Result<Value, String> {
    let outcome = parse(args, usage).and_then(|(files, tenant, n, admin_dir)| {
        let _held = super::admin::hold_admin_dir(&admin_dir, usage)?;
        let connection = connect(&files)?;
        let Accepted { acceptance, object } = accept(&D9Args { tenant: &tenant, n }, &connection)?;
        let line = AcceptedLine {
            accepted_at_unix_ms: acceptance.accepted_at_unix_ms,
            byte_length: object.byte_length,
            candidate_digest: &acceptance.candidate_digest,
            etag: &object.etag,
            name: &object.name,
            raw_sha256: &object.raw_sha256,
            schema: ACCEPTED_MARKER,
            tenant_id: &acceptance.candidate.binding.scope.tenant_id,
        };
        let text = super::campaign_binding::line(ACCEPTED_MARKER, &line)?;
        out.write_all(format!("{text}\n").as_bytes())
            .and_then(|()| out.flush())
            .map_err(crate::server::internal)?;
        serde_json::to_value(&line).map_err(crate::server::internal)
    });
    outcome.map_err(|error| {
        let refused = RefusedLine {
            code: error.code,
            schema: REFUSED_MARKER,
            status: error.status.as_u16(),
        };
        if let Ok(text) = super::campaign_binding::line(REFUSED_MARKER, &refused) {
            let _ = out
                .write_all(format!("{text}\n").as_bytes())
                .and_then(|()| out.flush());
        }
        format!("{}: {}", error.code, error.message)
    })
}

/// d9-accept's args: its files, `--tenant` (32 lowercase hex), `--request`'s
/// `n` (one ASCII digit) and `--admin-dir`, each required but the key
/// files. Every refusal is 400 `invalid_arguments`, and none echoes a
/// value.
fn parse(args: &[OsString], usage: &str) -> Result<(D9Files, String, u64, PathBuf), ApiError> {
    use crate::server::{
        control_state,
        gateway_mode::{flags, utf8},
    };
    fn invalid(message: String) -> ApiError {
        let message = match message.strip_prefix("invalid_arguments: ") {
            Some(detail) => detail.to_owned(),
            None => message,
        };
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_arguments", message)
    }
    let usage_error = |detail: &str| invalid(format!("{detail}; usage: {usage}"));
    let mut values = flags(args, &FLAGS, usage).map_err(invalid)?;
    let mut required = |name: &'static str| {
        values
            .remove(name)
            .ok_or_else(|| usage_error(&format!("{name} is required")))
    };
    let text = |name: &str, value: OsString| utf8(name, value).map_err(invalid);
    let control_target = PathBuf::from(required("--target-file")?);
    let object = text("--object", required("--object")?)?;
    let admin_dir = PathBuf::from(required("--admin-dir")?);
    let authority_target = PathBuf::from(required("--authority-target-file")?);
    let evidence_target = PathBuf::from(required("--evidence-target-file")?);
    let tenant = text("--tenant", required("--tenant")?)?;
    let request = required("--request")?;
    if !super::is_hex(&tenant, 32) {
        return Err(usage_error("--tenant must be 32 lowercase hex"));
    }
    let n = match request.to_str().map(str::as_bytes) {
        Some(&[digit]) if digit.is_ascii_digit() => u64::from(digit - b'0'),
        _ => return Err(usage_error("--request must be one ASCII digit")),
    };
    let control_key = values.remove("--shared-key-file").map(PathBuf::from);
    control_state::Source {
        target_file: control_target.clone(),
        object: object.clone(),
        shared_key_file: control_key.clone(),
    }
    .validate()
    .map_err(|error| invalid(error.to_owned()))?;
    let files = D9Files {
        control_target,
        control_key,
        object,
        authority_target,
        authority_key: values
            .remove("--authority-shared-key-file")
            .map(PathBuf::from),
        evidence_target,
        evidence_key: values
            .remove("--evidence-shared-key-file")
            .map(PathBuf::from),
    };
    Ok((files, tenant, n, admin_dir))
}

#[cfg(test)]
#[path = "d9_accept_tests.rs"]
mod tests;
