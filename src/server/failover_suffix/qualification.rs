//! DD-009 E7, packet G: D9's typed qualification (decision 34, ruling 5;
//! decision 35(f)).
//!
//! - **The wire is frozen** (decision 35(f)): report `879c99a7` section 6.1,
//!   [`D9Candidate`] (`vlite.dd009-d9-candidate/1`) and [`D9Acceptance`]
//!   (`vlite.dd009-d9-acceptance/1`), over its section 4.1 common types.
//!   - Ruling 5(b)'s bindings are the floor.
//!   - Every object denies unknown and duplicate keys. Every literal is a
//!     one-value type, so another domain, profile, branch, repository,
//!     conclusion, protocol or schema does not parse (5(d)).
//!   - Nothing has a `Default`.
//!   - The report gives some section 4.1 types in prose only. Item 0
//!     concretizes them, and each is marked "concretized" below. G and the
//!     record's producer (the CI child's drv step) may correct their field
//!     names by change request to I, but only before any record exists.
//! - **The record is evidence, never a grant.**
//!   - [`publish_acceptance`] writes it create-only, under the key
//!     [`acceptance_key`] derives, in the order of section 6.2. It is the
//!     body of I's product admin CLI verb, which runs in an admitted
//!     drv-step job, authenticated by drv's Entra identity and authorized
//!     by the committed policy. The verb works before any writer claim.
//!   - [`read_acceptance`] reads it back exactly.
//!   - Only [`verify`] makes a [`VerifiedSuffixQualification`], for one
//!     invocation, after section 6.3's every-invocation checks.
//!   - It takes B's [`VerifiedCampaignC4`] for that invocation's stage:
//!     B's per-call verification of the C4 packets (decision 35(e)).
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): every function refuses
//! `qualification_missing` until packet G implements it.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

use crate::server::{
    ApiError, cloud_backup::ObjectStore, tenant_provisioning::no_reader_sources::VerifiedCampaignC4,
};

/// A closed literal: a one-value type that parses only from `$value`.
macro_rules! literal {
    ($(#[$doc:meta])* $name:ident = $value:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub(in crate::server) enum $name {
            #[serde(rename = $value)]
            Only,
        }
    };
}

literal!(
    /// `vlite.dd009-d9-candidate/1`.
    CandidateSchema = "vlite.dd009-d9-candidate/1"
);
literal!(
    /// `vlite.dd009-d9-acceptance/1`.
    AcceptanceSchema = "vlite.dd009-d9-acceptance/1"
);
literal!(
    /// The only domain this delivery qualifies (5(d)).
    S8Campaign = "s8-campaign"
);
literal!(
    /// The only writer profile.
    DisposableV1 = "disposable-v1"
);
literal!(
    /// The only K3 authority branch: decision 32(b)'s seeded ABSENT.
    SeededAbsent = "seeded-absent"
);
literal!(
    /// The S7 evidence's repository.
    Repository = "mahpate/Vlite"
);
literal!(
    /// The S7 job's only acceptable conclusion.
    Success = "success"
);
literal!(
    /// The verifier protocol an acceptance names.
    VerifierProtocol = "vlite.dd009-d9-verifier/1"
);
literal!(
    /// The only store-scope resolver: the product's own, over a validated
    /// `cloud_backup::Target` it connected with ([`TrustedStoreScope`]).
    TrustedStoreResolver = "vlite.trusted-store/1"
);
literal!(
    /// The archive-target digest's only protocol ([`ArchiveTargetDigest`]).
    ArchiveTargetSha256 = "vlite.archive-target-sha256/1"
);

/// A retained artifact (section 4.1): `name` is `objects/` plus the raw
/// SHA-256 of its exact retained bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ArtifactRef {
    pub name: String,
    pub raw_sha256: String,
    pub byte_length: u64,
    pub media_type: String,
    pub retention_revision: String,
}

/// An Entra principal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Principal {
    pub directory_id: String,
    pub object_id: String,
}

/// A workload identity of the run: w0, drv or gw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct WorkloadPrincipal {
    pub principal: Principal,
    pub client_id: String,
    pub resource_id: String,
    pub incarnation: ArtifactRef,
}

/// A trusted store scope (item 0 amendment 2): where one store role lives,
/// with no SAS, query, auth mode or client ID. The product alone resolves
/// it (`resolver_id`), from a `cloud_backup::Target` it validated and
/// connected with (`tenant_provisioning::campaign_binding`):
/// - `endpoint`: decision 23(a)'s canonical blob endpoint, exactly as
///   `failover_lifecycle::store_id` derives it (lower-case scheme and
///   host, no default port, no trailing slash;
///   `https://{account}.blob.core.windows.net` when the target names
///   none, which managed identity requires);
/// - `account`: the target's storage account name, as validated. A
///   storage ARM ID is not a product fact: the S8 C4 producer derives it
///   as `{resource_group_id}/providers/Microsoft.Storage/storageAccounts/{account}`;
/// - `container`: the role's container (the authority's and the
///   operations' coordination container, the archive's data container);
/// - `prefix`: the role's byte-exact root, ending in `/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct TrustedStoreScope {
    pub resolver_id: TrustedStoreResolver,
    pub endpoint: String,
    pub account: String,
    pub container: String,
    pub prefix: String,
}

/// The installation, scope, tenant and stores one campaign binds. There is
/// no incarnation: every seed genesis mints a new lineage, so `lineage`
/// already distinguishes a re-seeded scope (item 0 amendment 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Scope {
    pub installation_id: String,
    pub scope_id: String,
    pub tenant_id: String,
    pub lineage: String,
    pub authority: TrustedStoreScope,
    pub operations: TrustedStoreScope,
}

/// The archive target's digest in its existing protocol (item 0
/// amendment 2): `value` is the SHA-256 of the exact bytes of the archive
/// target file the seed publication and the transfer verbs connect with.
/// It is the value WP-B1's chain retains as `archive_target_sha256` and K1
/// binds as `EnrollmentTarget::archive_target_sha256`. It is not K1's
/// claim-scoped `EnrollmentBinding::target_sha256`, and not the digest of
/// a provisioning `vlite.archive-target-binding/1` record. The bytes are
/// the identity: the product never re-serializes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ArchiveTargetDigest {
    pub protocol: ArchiveTargetSha256,
    pub value: String,
}

/// A digest in its existing protocol, such as the archive target's
/// semantic digest: never redefined as a file hash. Concretized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SemanticDigest {
    pub protocol: String,
    pub value: String,
}

/// A labelled, domain-separated digest (`H(domain, C(x))`, section 4.3).
/// Never substituted for a raw SHA-256. Concretized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct TaggedDigest {
    pub algorithm: String,
    pub domain: String,
    pub value: String,
}

/// The product platform: OS, architecture and measured filesystem (OCI
/// `linux/amd64` maps explicitly to `linux`, `x86_64`). Concretized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Platform {
    pub os: String,
    pub architecture: String,
    pub filesystem: String,
}

/// A retained artifact and, where it has one, its original typed semantic
/// digest (omitted otherwise, never null). Concretized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct EvidenceRef {
    pub artifact: ArtifactRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_digest: Option<SemanticDigest>,
}

/// The run's protocol participants (decision 35(b)): three workload
/// identities and the authenticated run actor. There is no w1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct CampaignPrincipals {
    pub drv: WorkloadPrincipal,
    pub gw: WorkloadPrincipal,
    pub run: Principal,
    pub w0: WorkloadPrincipal,
}

/// One campaign's exact binding (section 4.1), shared by D9 and C4. Its
/// product half (`scope`, `archive`, `archive_target_digest`) is what I's
/// `tenant-deployment campaign-binding` verb prints; the harness copies it
/// verbatim (item 0 amendment 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct CampaignBinding {
    pub domain: S8Campaign,
    pub resource_group_id: String,
    pub directory_id: String,
    pub subscription_id: String,
    pub run_id: String,
    pub scope: Scope,
    pub archive: TrustedStoreScope,
    pub archive_target_digest: ArchiveTargetDigest,
    pub candidate_commit: String,
    pub harness_commit: String,
    pub tool_sha256: String,
    pub image_digest: String,
    pub binary_sha256: String,
    pub platform: Platform,
    pub phase1_plan: ArtifactRef,
    pub phase2_plan: ArtifactRef,
    pub principals: CampaignPrincipals,
}

/// The measured capacity's retained bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct CapacityEvidence {
    pub file: ArtifactRef,
    pub measurement: ArtifactRef,
    pub approved_record: ArtifactRef,
}

/// The S7-positive process evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct S7Evidence {
    pub repository: Repository,
    pub implementation_commit: String,
    pub workflow_commit: String,
    pub ci_run_id: u64,
    pub run_attempt: u64,
    pub job_id: u64,
    pub job_name: String,
    pub conclusion: Success,
    pub counts: S7Counts,
    pub required_cases_sha256: String,
    pub retained_result: ArtifactRef,
}

/// The S7 job's counts: G requires expected > 0, expected = passed and
/// failed = ignored = 0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct S7Counts {
    pub expected: u64,
    pub passed: u64,
    pub failed: u64,
    pub ignored: u64,
}

/// A prerequisite's kind. G requires exactly these three, once each, in
/// this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::server) enum PrerequisiteKind {
    #[serde(rename = "s2-c")]
    S2C,
    #[serde(rename = "s3-b2")]
    S3B2,
    #[serde(rename = "cr-s4-1")]
    CrS41,
}

/// An accepted prerequisite capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Prerequisite {
    pub kind: PrerequisiteKind,
    pub implementation_commit: String,
    pub protocol: String,
    pub evidence: EvidenceRef,
}

/// The C4 foundation a candidate binds (decision 35(e)). Each invocation's
/// live packet is verified by B against it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct C4Reference {
    pub foundation: ArtifactRef,
    pub foundation_digest: TaggedDigest,
    pub binding_digest: TaggedDigest,
    pub producer_policy_approval: ArtifactRef,
}

/// The D9 candidate (section 6.1): the producer's evidence, never a grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct D9Candidate {
    pub schema: CandidateSchema,
    pub binding: CampaignBinding,
    pub writer_profile: DisposableV1,
    pub authority_branch: SeededAbsent,
    pub archive_target: ArtifactRef,
    pub archive_target_digest: ArchiveTargetDigest,
    pub capacity: CapacityEvidence,
    pub s7: S7Evidence,
    pub prerequisites: [Prerequisite; 3],
    pub wp_b1: EvidenceRef,
    pub c4: C4Reference,
    pub acceptor_policy: ArtifactRef,
    pub valid_from_unix_ms: u64,
    pub expires_unix_ms: u64,
}

/// Who accepted: the principal that actually authenticated, never one the
/// request names (decision 35(f)).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Acceptor {
    pub principal: Principal,
    pub authentication_kind: String,
    pub authorization_policy: ArtifactRef,
}

/// The D9 acceptance (section 6.1): server-owned bytes, written once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct D9Acceptance {
    pub schema: AcceptanceSchema,
    pub candidate: D9Candidate,
    pub candidate_digest: TaggedDigest,
    pub acceptor: Acceptor,
    pub accepted_at_unix_ms: u64,
    pub verifier_protocol: VerifierProtocol,
    pub publication_verification: ArtifactRef,
}

/// The principal I's CLI verb authenticated as (drv's Entra identity in
/// S8), from the authentication itself. It is not deserializable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct AuthenticatedAcceptor {
    pub principal: Principal,
    pub authentication_kind: String,
}

/// What one invocation resolves from trusted deployment, seed and
/// operation context, never from a request or the record.
pub(in crate::server) struct Invocation<'a> {
    pub binding: &'a CampaignBinding,
}

/// The running writer's image, binary and platform, as observed now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Runtime {
    pub image_digest: String,
    pub binary_sha256: String,
    pub platform: Platform,
}

/// What G reads live on every invocation (section 6.3), besides B's C4.
/// Provisional: G finalizes it, and lane I supplies the production
/// readers. Each reader reports what it observes now, and an error or
/// anything unreadable refuses.
pub(in crate::server) trait LiveBindings {
    /// The running writer's image digest, binary SHA-256 and platform.
    fn runtime(&self) -> Result<Runtime, ApiError>;
    /// The successor's admitted capacity file, exactly (S2's evidence).
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError>;
    /// `artifact`'s exact retained bytes, from the protected evidence store.
    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError>;
    /// The trusted clock, in Unix milliseconds.
    fn now_unix_ms(&self) -> Result<u64, ApiError>;
}

/// G's verified qualification for one invocation. Opaque: no public field,
/// no serde, no `Clone` and no `Default`; only [`verify`] makes one.
#[derive(Debug)]
pub(in crate::server) struct VerifiedSuffixQualification {
    measurement_profile: String,
}

impl VerifiedSuffixQualification {
    /// The successor's `measurement_profile_id`, from the capacity file G
    /// verified. Lane I binds it into E5's `IdentityContext`.
    pub(in crate::server) fn measurement_profile(&self) -> &str {
        &self.measurement_profile
    }
}

fn missing(what: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!(
            "DD-009 E7 packet G: the D9 {what} is not implemented yet, so the steps after T do not run"
        ),
    )
}

/// G's acceptance key (section 6.1, frozen by item 0; amendment 2 drops
/// the incarnation): the length-framed, domain-separated hash of the
/// campaign domain, the exact RG, the run, the installation, scope, tenant
/// and lineage, and the authority and operation roots. It excludes the
/// candidate, evidence and build hashes, so contradictory candidates
/// collide. Refuses until G implements it.
pub(in crate::server) fn acceptance_key(binding: &CampaignBinding) -> Result<String, ApiError> {
    let _ = binding;
    Err(missing("acceptance key"))
}

/// G's create-only publication (section 6.2, frozen by item 0), the body
/// of I's CLI verb.
/// - It verifies `candidate` against `acceptor`'s authorization under the
///   committed policy, `c4` (B's seed-preflight verification) and what
///   `live` observes.
/// - It persists the publication-verification receipt first.
/// - It creates the acceptance at `acceptance_key` under `operation_root`
///   in `store`, then reads it back exactly.
/// - An existing acceptance is adopted only for the same candidate and
///   acceptor, after the fresh checks, with its original bytes.
///
/// Refuses until G implements it.
pub(in crate::server) fn publish_acceptance(
    store: &dyn ObjectStore,
    operation_root: &str,
    candidate: &D9Candidate,
    acceptor: &AuthenticatedAcceptor,
    c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings,
) -> Result<D9Acceptance, ApiError> {
    let _ = (store, operation_root, candidate, acceptor, c4, live);
    Err(missing("acceptance publication"))
}

/// G's exact read-back (frozen by item 0): the acceptance stored under
/// `binding`'s key in `operation_root`, verified byte for byte, with its
/// publisher and retention provenance. Refuses until G implements it.
pub(in crate::server) fn read_acceptance(
    store: &dyn ObjectStore,
    operation_root: &str,
    binding: &CampaignBinding,
) -> Result<D9Acceptance, ApiError> {
    let _ = (store, operation_root, binding);
    Err(missing("acceptance read-back"))
}

/// G's verifier (frozen by item 0). It runs section 6.3's checks on every
/// invocation, before any claim:
/// - `acceptance` against `invocation`'s trusted binding;
/// - `c4`, B's verification for this invocation's stage, against the
///   candidate's C4 foundation and binding digests;
/// - everything `live` observes now: runtime, capacity, artifacts and
///   expiry.
///
/// Refuses `qualification_missing` until G implements it.
pub(in crate::server) fn verify(
    acceptance: &D9Acceptance,
    invocation: &Invocation<'_>,
    c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings,
) -> Result<VerifiedSuffixQualification, ApiError> {
    let _ = (acceptance, invocation, c4, live);
    Err(missing("qualification verifier"))
}

#[cfg(test)]
#[path = "qualification_tests.rs"]
pub(in crate::server) mod tests;
