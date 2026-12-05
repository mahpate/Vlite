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
//! Missing trusted readers or accepted evidence refuse `qualification_missing`.
#![allow(dead_code)]

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::server::{
    ApiError,
    cloud_backup::{Cond, ObjectStore, StoreError, is_sha256, sha_hex},
    image_quarantine::MeasurementProfile,
    tenant_provisioning::no_reader_sources::{C4Stage, VerifiedCampaignC4},
    writer_authority::image::capacity::CapacityFile,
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
/// Finalized by G; lane I supplies the production readers.
/// Each reader reports what it observes now, and an error or
/// anything unreadable refuses.
pub(in crate::server) trait LiveBindings {
    /// The running writer's image digest, freshly hashed executable and
    /// observed platform, never record-selected or cached qualification.
    fn runtime(&self) -> Result<Runtime, ApiError>;
    /// The successor's admitted capacity file, exactly (S2's evidence).
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError>;
    /// `artifact`'s exact retained bytes, from the protected evidence store,
    /// after authenticating its current native retention revision and publisher.
    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError>;
    /// The trusted clock, in Unix milliseconds.
    fn now_unix_ms(&self) -> Result<u64, ApiError>;
    /// Resolve deployment/seed/operation context, never candidate-selected context.
    fn trusted_binding(&self) -> Result<CampaignBinding, ApiError>;
    /// The protected operations store and root resolved from trusted context.
    fn operations_store(&self) -> Result<(&dyn ObjectStore, &str), ApiError>;
    /// Verify current protected create-only publisher/retention provenance for
    /// these exact acceptance bytes and native revision, including revocation.
    fn acceptance_provenance(
        &self,
        binding: &CampaignBinding,
        name: &str,
        bytes: &[u8],
        revision: &str,
    ) -> Result<(), ApiError>;
    /// Check the independently committed policy, actual authenticated identity,
    /// exact verb/campaign authorization, current campaign status and revocation.
    fn authorize(
        &self,
        candidate: &D9Candidate,
        acceptor: &AuthenticatedAcceptor,
    ) -> Result<(), ApiError>;
    /// Re-resolve the existing archive target semantic digest from retained
    /// target bytes. Qualification must not invent a target digest algorithm.
    fn verify_target(&self, candidate: &D9Candidate) -> Result<(), ApiError>;
    /// Resolve an accepted typed S2 C, S3 B2 or CR-S4-1 capability, including
    /// deployed build/platform/profile/branch and protected approval provenance.
    fn verify_prerequisite(
        &self,
        binding: &CampaignBinding,
        prerequisite: &Prerequisite,
    ) -> Result<(), ApiError>;
    /// Check the accepted measurement, approved record/envelope/arithmetic and
    /// fresh real-volume capacity sample, not merely a syntactically valid file.
    fn verify_capacity(
        &self,
        candidate: &D9Candidate,
        capacity: &CapacityFile,
    ) -> Result<(), ApiError>;
    /// Verify actual CI run/job/attempt/workflow provenance, complete required
    /// process/isolation case membership and exact deployed artifact. A fixture,
    /// authored report, log phrase or counts alone cannot satisfy this reader.
    fn verify_s7(&self, binding: &CampaignBinding, s7: &S7Evidence) -> Result<(), ApiError>;
    /// Invoke WP-B1's existing verifier on its authentic seed-origin chain;
    /// verify its original semantic approval digest, not a new raw-byte binder.
    fn verify_wp_b1(&self, candidate: &D9Candidate) -> Result<(), ApiError>;
}

/// G's verified qualification for one invocation. Opaque: no public field,
/// no serde, no `Clone` and no `Default`; only [`verify`] makes one.
#[derive(Debug)]
pub(in crate::server) struct VerifiedSuffixQualification {
    measurement: MeasurementProfile,
}

impl VerifiedSuffixQualification {
    /// The successor's `measurement_profile_id`, from the capacity file G
    /// verified. Lane I binds it into E5's `IdentityContext`.
    pub(in crate::server) fn measurement_profile(&self) -> &str {
        &self.measurement.measurement_profile_id
    }

    /// The measurement of the capacity file G verified
    /// (`CapacityFile::measurement`): its `measurement_profile_id` and its
    /// raw SHA-256 as `capacity_profile_digest`, exactly what an attempt
    /// registers under. Lane I's expected startup context carries it
    /// (`dd009-e7-scope.md`, section 16).
    pub(in crate::server) fn measurement(&self) -> &MeasurementProfile {
        &self.measurement
    }

    /// Test-only (CR-I8-3): a qualification for lane I's composition tests,
    /// as `VerifiedCampaignC4::for_test` is B's. Production constructs one
    /// only through [`verify`].
    #[cfg(test)]
    pub(in crate::server) fn for_test(measurement: MeasurementProfile) -> Self {
        Self { measurement }
    }
}

fn missing(what: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 packet G: D9 {what}; qualification refused before suffix effects"),
    )
}

/// G's acceptance key (section 6.1, frozen by item 0; amendment 2 drops
/// the incarnation): the length-framed, domain-separated hash of the
/// campaign domain, the exact RG, the run, the installation, scope, tenant
/// and lineage, and the authority and operation roots. It excludes the
/// candidate, evidence and build hashes, so contradictory candidates
/// collide.
pub(in crate::server) fn acceptance_key(binding: &CampaignBinding) -> Result<String, ApiError> {
    check_binding(binding)?;
    let scope = &binding.scope;
    let authority = canonical(&scope.authority)?;
    let operations = canonical(&scope.operations)?;
    let fields = [
        b"vlite.dd009-d9-acceptance-key/1".as_slice(),
        b"s8-campaign",
        binding.resource_group_id.as_bytes(),
        binding.run_id.as_bytes(),
        scope.installation_id.as_bytes(),
        scope.scope_id.as_bytes(),
        scope.tenant_id.as_bytes(),
        scope.lineage.as_bytes(),
        &authority,
        &operations,
    ];
    Ok(format!(
        "dd009-d9/acceptances/{}.json",
        framed_hash(&fields)
    ))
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
pub(in crate::server) fn publish_acceptance(
    store: &dyn ObjectStore,
    operation_root: &str,
    candidate: &D9Candidate,
    acceptor: &AuthenticatedAcceptor,
    c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings,
) -> Result<D9Acceptance, ApiError> {
    check_root(operation_root, &candidate.binding)?;
    if !matches!(c4.stage(), C4Stage::SeedPreflight { .. }) {
        return Err(missing("publication requires seed-preflight C4"));
    }
    check_candidate(candidate, acceptor, c4, live)?;
    let key = store_key(operation_root, &acceptance_key(&candidate.binding)?);
    let accepted = match store.get(&key, MAX_RECORD_BYTES) {
        Ok(_) => read_acceptance(store, operation_root, &candidate.binding)?,
        Err(StoreError::NotFound) => {
            let now = live.now_unix_ms()?;
            let digest = candidate_digest(candidate)?;
            let receipt = PublicationVerification {
                schema: "vlite.dd009-d9-publication-verification/1".into(),
                candidate_digest: digest.clone(),
                acceptor: Acceptor {
                    principal: acceptor.principal.clone(),
                    authentication_kind: acceptor.authentication_kind.clone(),
                    authorization_policy: candidate.acceptor_policy.clone(),
                },
                checked_at_unix_ms: now,
                c4_live_digest: c4.live_digest().clone(),
                stage: c4.stage().clone(),
            };
            let receipt_bytes = canonical(&receipt)?;
            let publication_verification = retain_receipt(store, operation_root, &receipt_bytes)?;
            let proposed = D9Acceptance {
                schema: AcceptanceSchema::Only,
                candidate: candidate.clone(),
                candidate_digest: digest,
                acceptor: receipt.acceptor,
                accepted_at_unix_ms: now,
                verifier_protocol: VerifierProtocol::Only,
                publication_verification,
            };
            // Mutable guards are checked again after receipt persistence, before
            // the acceptance's conditional create and again before returning.
            check_candidate(candidate, acceptor, c4, live)?;
            match store.put(&key, &canonical(&proposed)?, Cond::Create) {
                Ok(_) | Err(StoreError::Conflict) | Err(StoreError::Unknown(_)) => {}
                Err(error) => return Err(store_error("acceptance create", error)),
            }
            read_acceptance(store, operation_root, &candidate.binding)?
        }
        Err(error) => return Err(store_error("acceptance lookup", error)),
    };
    if accepted.candidate != *candidate
        || accepted.acceptor.principal != acceptor.principal
        || accepted.acceptor.authentication_kind != acceptor.authentication_kind
    {
        return Err(missing(
            "acceptance conflicts with the original candidate or acceptor",
        ));
    }
    verify(
        &accepted,
        &Invocation {
            binding: &live.trusted_binding()?,
        },
        c4,
        live,
    )?;
    Ok(accepted)
}

/// G's exact read-back (frozen by item 0): the acceptance stored under
/// `binding`'s key in `operation_root`, verified byte for byte, with its
/// publication receipt. The trusted live reader additionally authenticates
/// publisher/retention provenance before this record can qualify an invocation.
pub(in crate::server) fn read_acceptance(
    store: &dyn ObjectStore,
    operation_root: &str,
    binding: &CampaignBinding,
) -> Result<D9Acceptance, ApiError> {
    check_root(operation_root, binding)?;
    let key = store_key(operation_root, &acceptance_key(binding)?);
    let blob = store
        .get(&key, MAX_RECORD_BYTES)
        .map_err(|error| store_error("acceptance read-back", error))?;
    if blob.etag.is_empty() {
        return Err(missing("acceptance has no native revision"));
    }
    let accepted: D9Acceptance = decode(&blob.bytes)?;
    if accepted.candidate.binding != *binding
        || accepted.candidate_digest != candidate_digest(&accepted.candidate)?
        || accepted.acceptor.authorization_policy != accepted.candidate.acceptor_policy
    {
        return Err(missing("acceptance binding or candidate digest changed"));
    }
    let reference = &accepted.publication_verification;
    check_artifact_ref(reference)?;
    let receipt_blob = store
        .get(
            &store_key(operation_root, &format!("dd009-d9/{}", reference.name)),
            MAX_RECORD_BYTES,
        )
        .map_err(|error| store_error("publication receipt read-back", error))?;
    check_artifact_bytes(reference, &receipt_blob.bytes)?;
    if receipt_blob.etag != reference.retention_revision {
        return Err(missing("publication receipt revision changed"));
    }
    let receipt: PublicationVerification = decode(&receipt_blob.bytes)?;
    if receipt.schema != "vlite.dd009-d9-publication-verification/1"
        || receipt.candidate_digest != accepted.candidate_digest
        || receipt.acceptor != accepted.acceptor
        || receipt.checked_at_unix_ms != accepted.accepted_at_unix_ms
        || !matches!(receipt.stage, C4Stage::SeedPreflight { .. })
    {
        return Err(missing("publication receipt does not match acceptance"));
    }
    check_tagged(&receipt.c4_live_digest, "vlite.s8-c4-live/1")?;
    Ok(accepted)
}

/// The stored object of a verified acceptance: its name in the operations
/// store, native revision, raw SHA-256 and length. d9-accept's success line
/// names them (amendment 2 of the section 1.8 addendum).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct AcceptanceObject {
    pub name: String,
    pub etag: String,
    pub raw_sha256: String,
    pub byte_length: u64,
}

/// `acceptance`'s object, read back once more from `store` under
/// `operation_root` after [`publish_acceptance`] verified it. Its bytes must
/// be `acceptance`'s canonical encoding, and its revision non-empty. On
/// adoption, these are the original object's values.
pub(in crate::server) fn acceptance_object(
    store: &dyn ObjectStore,
    operation_root: &str,
    acceptance: &D9Acceptance,
) -> Result<AcceptanceObject, ApiError> {
    let binding = &acceptance.candidate.binding;
    check_root(operation_root, binding)?;
    let name = store_key(operation_root, &acceptance_key(binding)?);
    let blob = store
        .get(&name, MAX_RECORD_BYTES)
        .map_err(|error| store_error("acceptance object read-back", error))?;
    if blob.etag.is_empty() {
        return Err(missing("acceptance has no native revision"));
    }
    if blob.bytes != canonical(acceptance)? {
        return Err(missing("acceptance changed during read-back"));
    }
    Ok(AcceptanceObject {
        name,
        etag: blob.etag,
        raw_sha256: sha_hex(&blob.bytes),
        byte_length: blob.bytes.len() as u64,
    })
}

/// G's verifier (frozen by item 0). It runs section 6.3's checks on every
/// invocation, before any claim:
/// - `acceptance` against `invocation`'s trusted binding;
/// - `c4`, B's verification for this invocation's stage, against the
///   candidate's C4 foundation and binding digests;
/// - everything `live` observes now: runtime, capacity, artifacts and
///   expiry.
///
pub(in crate::server) fn verify(
    acceptance: &D9Acceptance,
    invocation: &Invocation<'_>,
    c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings,
) -> Result<VerifiedSuffixQualification, ApiError> {
    if acceptance.candidate.binding != *invocation.binding
        || live.trusted_binding()? != *invocation.binding
    {
        return Err(missing(
            "invocation differs from trusted scope, target or build",
        ));
    }
    let (store, root) = live.operations_store()?;
    let stored = read_acceptance(store, root, invocation.binding)?;
    if stored != *acceptance {
        return Err(missing(
            "acceptance was not read back from the trusted operations store",
        ));
    }
    let key = store_key(root, &acceptance_key(invocation.binding)?);
    let blob = store
        .get(&key, MAX_RECORD_BYTES)
        .map_err(|error| store_error("acceptance provenance read-back", error))?;
    if blob.bytes != canonical(acceptance)? || blob.etag.is_empty() {
        return Err(missing("acceptance changed during read-back"));
    }
    live.acceptance_provenance(invocation.binding, &key, &blob.bytes, &blob.etag)?;
    let acceptor = AuthenticatedAcceptor {
        principal: acceptance.acceptor.principal.clone(),
        authentication_kind: acceptance.acceptor.authentication_kind.clone(),
    };
    let capacity = check_candidate(&acceptance.candidate, &acceptor, c4, live)?;
    let candidate = &acceptance.candidate;
    if acceptance.accepted_at_unix_ms < candidate.valid_from_unix_ms
        || acceptance.accepted_at_unix_ms >= candidate.expires_unix_ms
        || acceptance.accepted_at_unix_ms > live.now_unix_ms()?
    {
        return Err(missing(
            "acceptance timestamp is outside its validity interval",
        ));
    }
    Ok(VerifiedSuffixQualification {
        measurement: capacity.measurement(),
    })
}

const MAX_RECORD_BYTES: u64 = 1024 * 1024;
const MAX_SAFE_UINT: u64 = 9_007_199_254_740_991;
const S8_RG: &str =
    "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicationVerification {
    schema: String,
    candidate_digest: TaggedDigest,
    acceptor: Acceptor,
    checked_at_unix_ms: u64,
    c4_live_digest: TaggedDigest,
    stage: C4Stage,
}

fn framed_hash(fields: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for field in fields {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field);
    }
    format!("{:x}", hash.finalize())
}

fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>, ApiError> {
    // This profile permits only printable ASCII strings and safe unsigned
    // integers. Sorted serde_json maps therefore have JCS key/number ordering.
    fn restricted(value: &serde_json::Value) -> bool {
        use serde_json::Value;
        match value {
            Value::String(s) => s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b)),
            Value::Number(n) => n.as_u64().is_some_and(|n| n <= MAX_SAFE_UINT),
            Value::Array(values) => values.iter().all(restricted),
            Value::Object(values) => values.iter().all(|(k, v)| k.is_ascii() && restricted(v)),
            _ => false,
        }
    }
    let value = serde_json::to_value(value).map_err(|_| missing("record encoding failed"))?;
    if !restricted(&value) {
        return Err(missing(
            "record is outside the restricted canonical profile",
        ));
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| missing("record encoding failed"))?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(missing("record exceeds the bounded size"));
    }
    Ok(bytes)
}

fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T, ApiError> {
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(missing("record exceeds the bounded size"));
    }
    let value: T = serde_json::from_slice(bytes).map_err(|_| missing("record is malformed"))?;
    if canonical(&value)? != bytes {
        return Err(missing("record is not canonical"));
    }
    Ok(value)
}

fn candidate_digest(candidate: &D9Candidate) -> Result<TaggedDigest, ApiError> {
    Ok(TaggedDigest {
        algorithm: "sha256".into(),
        domain: "vlite.dd009-d9-candidate/1".into(),
        value: framed_hash(&[b"vlite.dd009-d9-candidate/1", &canonical(candidate)?]),
    })
}

/// D9's candidate, decoded strictly and canonically, and its tagged digest
/// (`vlite.dd009-d9-candidate/1`), for I's d9-accept verb (decision 41 P5,
/// addendum section C). G's own decode and digest; no new derivation.
pub(in crate::server) fn decode_candidate(
    bytes: &[u8],
) -> Result<(D9Candidate, TaggedDigest), ApiError> {
    let candidate: D9Candidate = decode(bytes)?;
    let digest = candidate_digest(&candidate)?;
    Ok((candidate, digest))
}

fn check_binding(binding: &CampaignBinding) -> Result<(), ApiError> {
    canonical(binding)?;
    let scope = &binding.scope;
    if binding.resource_group_id != S8_RG
        || binding.subscription_id != "82506e98-9fdb-41f5-ab67-031005041a26"
        || !hex(&binding.run_id, 12)
        || !hex(&scope.tenant_id, 32)
        || !hex(&scope.lineage, 16)
        || !uuid(&binding.directory_id)
        || [
            scope.installation_id.as_str(),
            &scope.scope_id,
            &scope.tenant_id,
            &scope.lineage,
            &binding.directory_id,
        ]
        .iter()
        .any(|s| s.is_empty())
    {
        return Err(missing(
            "unsupported domain, resource group or incomplete campaign scope",
        ));
    }
    let principals = &binding.principals;
    for principal in [
        &principals.drv.principal,
        &principals.gw.principal,
        &principals.w0.principal,
        &principals.run,
    ] {
        if principal.directory_id != binding.directory_id || !uuid(&principal.object_id) {
            return Err(missing("principal is outside the campaign directory"));
        }
    }
    for workload in [&principals.drv, &principals.gw, &principals.w0] {
        if !uuid(&workload.client_id)
            || !arm_child(
                &workload.resource_id,
                "microsoft.managedidentity/userassignedidentities",
            )
        {
            return Err(missing("invalid workload identity binding"));
        }
    }
    for store in [&scope.authority, &scope.operations, &binding.archive] {
        if !trusted_store(store) {
            return Err(missing("invalid trusted store scope"));
        }
    }
    Ok(())
}

/// Amendment 2's resolved form for this domain (`campaign_binding::scope_of`
/// over a managed-identity target): a storage account name, its default
/// public endpoint (a managed-identity target names no other), a container
/// name and a byte-exact root ending in `/`.
fn trusted_store(store: &TrustedStoreScope) -> bool {
    let account = store.account.as_str();
    let container = store.container.as_str();
    (3..=24).contains(&account.len())
        && account
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && store.endpoint == format!("https://{account}.blob.core.windows.net")
        && (3..=63).contains(&container.len())
        && container
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !container.starts_with('-')
        && store.prefix.ends_with('/')
        && !store.prefix.starts_with('/')
        && !store.prefix.contains('\\')
        && !store
            .prefix
            .split('/')
            .any(|part| matches!(part, "." | ".."))
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

fn arm_child(value: &str, provider_and_type: &str) -> bool {
    let prefix = format!("{S8_RG}/providers/{provider_and_type}/");
    value.strip_prefix(&prefix).is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    })
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_tagged(digest: &TaggedDigest, domain: &str) -> Result<(), ApiError> {
    if digest.algorithm != "sha256" || digest.domain != domain || !is_sha256(&digest.value) {
        return Err(missing("invalid labelled evidence digest"));
    }
    Ok(())
}

fn check_artifact_ref(reference: &ArtifactRef) -> Result<(), ApiError> {
    if !is_sha256(&reference.raw_sha256)
        || reference.name != format!("objects/{}", reference.raw_sha256)
        || reference.byte_length == 0
        || reference.byte_length > MAX_RECORD_BYTES
        || reference.retention_revision.is_empty()
        || reference.media_type.is_empty()
    {
        return Err(missing("invalid protected artifact reference"));
    }
    Ok(())
}

fn check_artifact_bytes(reference: &ArtifactRef, bytes: &[u8]) -> Result<(), ApiError> {
    check_artifact_ref(reference)?;
    if bytes.len() as u64 != reference.byte_length || sha_hex(bytes) != reference.raw_sha256 {
        return Err(missing("retained artifact bytes or digest changed"));
    }
    Ok(())
}

fn check_candidate(
    candidate: &D9Candidate,
    acceptor: &AuthenticatedAcceptor,
    c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings,
) -> Result<CapacityFile, ApiError> {
    check_binding(&candidate.binding)?;
    canonical(candidate)?;
    let binding = &candidate.binding;
    let now = live.now_unix_ms()?;
    if live.trusted_binding()? != *binding
        || candidate.valid_from_unix_ms > now
        || now >= candidate.expires_unix_ms
        || candidate.valid_from_unix_ms >= candidate.expires_unix_ms
        || candidate.archive_target_digest != binding.archive_target_digest
        || !is_sha256(&candidate.archive_target_digest.value)
        || !hex(&binding.candidate_commit, 40)
        || !hex(&binding.harness_commit, 40)
        || !is_sha256(&binding.tool_sha256)
        || !is_sha256(&binding.binary_sha256)
        || !binding
            .image_digest
            .strip_prefix("sha256:")
            .is_some_and(is_sha256)
        || binding.platform.os.is_empty()
        || binding.platform.architecture.is_empty()
        || binding.platform.filesystem.is_empty()
        || acceptor.principal != binding.principals.drv.principal
        || acceptor.authentication_kind != "entra-managed-identity"
    {
        return Err(missing(
            "campaign, validity, target, build or acceptor mismatch",
        ));
    }
    live.authorize(candidate, acceptor)?;
    let runtime = live.runtime()?;
    if runtime.binary_sha256 != binding.binary_sha256
        || runtime.image_digest != binding.image_digest
        || runtime.platform != binding.platform
    {
        return Err(missing("running binary, image or platform changed"));
    }
    check_tagged(&candidate.c4.foundation_digest, "vlite.s8-c4-foundation/1")?;
    check_tagged(&candidate.c4.binding_digest, "vlite.s8-c4-binding/1")?;
    check_tagged(c4.live_digest(), "vlite.s8-c4-live/1")?;
    if c4.foundation_digest() != &candidate.c4.foundation_digest
        || c4.binding_digest() != &candidate.c4.binding_digest
        || c4.seed_authorization() != &candidate.wp_b1.artifact
    {
        return Err(missing("C4 foundation, campaign or WP-B1 binding mismatch"));
    }
    if candidate
        .wp_b1
        .semantic_digest
        .as_ref()
        .is_none_or(|d| d.protocol != "vlite.wp-b1-approval/1" || !is_sha256(&d.value))
    {
        return Err(missing("WP-B1 approval digest missing"));
    }
    let mut artifacts = vec![
        &binding.phase1_plan,
        &binding.phase2_plan,
        &binding.principals.drv.incarnation,
        &binding.principals.gw.incarnation,
        &binding.principals.w0.incarnation,
        &candidate.archive_target,
        &candidate.capacity.file,
        &candidate.capacity.measurement,
        &candidate.capacity.approved_record,
        &candidate.s7.retained_result,
        &candidate.wp_b1.artifact,
        &candidate.c4.foundation,
        &candidate.c4.producer_policy_approval,
        &candidate.acceptor_policy,
    ];
    for prerequisite in &candidate.prerequisites {
        artifacts.push(&prerequisite.evidence.artifact);
    }
    for artifact in artifacts {
        check_artifact_ref(artifact)?;
        check_artifact_bytes(artifact, &live.artifact(artifact)?)?;
    }
    live.verify_target(candidate)?;
    let capacity_bytes = live.capacity_file()?;
    check_artifact_bytes(&candidate.capacity.file, &capacity_bytes)?;
    let capacity = CapacityFile::parse(&capacity_bytes)
        .map_err(|reason| missing(&format!("capacity parse failed: {reason}")))?;
    if capacity.measurement_sha256 != candidate.capacity.measurement.raw_sha256
        || capacity.platform.binary_sha256 != runtime.binary_sha256
        || capacity.platform.os != runtime.platform.os
        || capacity.platform.architecture != runtime.platform.architecture
        || capacity.platform.filesystem != runtime.platform.filesystem
    {
        return Err(missing("capacity measurement, binary or platform mismatch"));
    }
    live.verify_capacity(candidate, &capacity)?;
    let s7 = &candidate.s7;
    if s7.counts.expected == 0
        || s7.counts.expected != s7.counts.passed
        || s7.counts.failed != 0
        || s7.counts.ignored != 0
        || s7.implementation_commit != binding.candidate_commit
        || !hex(&s7.workflow_commit, 40)
        || s7.ci_run_id == 0
        || s7.run_attempt == 0
        || s7.job_id == 0
        || s7.job_name.is_empty()
        || !is_sha256(&s7.required_cases_sha256)
    {
        return Err(missing(
            "S7 process evidence is incomplete or for another build",
        ));
    }
    live.verify_s7(binding, s7)?;
    for (prerequisite, kind) in candidate.prerequisites.iter().zip([
        PrerequisiteKind::S2C,
        PrerequisiteKind::S3B2,
        PrerequisiteKind::CrS41,
    ]) {
        if prerequisite.kind != kind
            || prerequisite.implementation_commit != binding.candidate_commit
            || prerequisite.protocol.is_empty()
            || prerequisite
                .evidence
                .semantic_digest
                .as_ref()
                .is_some_and(|d| d.protocol.is_empty() || !is_sha256(&d.value))
        {
            return Err(missing(
                "accepted prerequisite kind, implementation or digest mismatch",
            ));
        }
        live.verify_prerequisite(binding, prerequisite)?;
    }
    live.verify_wp_b1(candidate)?;
    // The source adapters must bracket their mutable inventories themselves.
    // Recheck common guards after collecting all dependencies as well.
    live.authorize(candidate, acceptor)?;
    if live.trusted_binding()? != *binding
        || live.runtime()? != runtime
        || live.now_unix_ms()? >= candidate.expires_unix_ms
        || live.capacity_file()? != capacity_bytes
    {
        return Err(missing("live bindings changed during qualification"));
    }
    Ok(capacity)
}

fn check_root(root: &str, binding: &CampaignBinding) -> Result<(), ApiError> {
    if root.is_empty() || root != binding.scope.operations.prefix {
        return Err(missing(
            "operations root differs from trusted campaign scope",
        ));
    }
    Ok(())
}

fn store_key(root: &str, key: &str) -> String {
    if root.ends_with('/') {
        format!("{root}{key}")
    } else {
        format!("{root}/{key}")
    }
}

fn store_error(action: &str, error: StoreError) -> ApiError {
    missing(&format!("{action} failed: {error:?}"))
}

fn create_exact(store: &dyn ObjectStore, key: &str, bytes: &[u8]) -> Result<String, ApiError> {
    match store.put(key, bytes, Cond::Create) {
        Ok(_) | Err(StoreError::Conflict) | Err(StoreError::Unknown(_)) => {}
        Err(error) => return Err(store_error("conditional create", error)),
    }
    let blob = store
        .get(key, MAX_RECORD_BYTES)
        .map_err(|error| store_error("conditional create read-back", error))?;
    if blob.bytes != bytes || blob.etag.is_empty() {
        return Err(missing(
            "conditional create conflicts or read-back is uncertain",
        ));
    }
    Ok(blob.etag)
}

fn retain_receipt(
    store: &dyn ObjectStore,
    root: &str,
    bytes: &[u8],
) -> Result<ArtifactRef, ApiError> {
    let digest = sha_hex(bytes);
    let name = format!("objects/{digest}");
    let revision = create_exact(store, &store_key(root, &format!("dd009-d9/{name}")), bytes)?;
    Ok(ArtifactRef {
        name,
        raw_sha256: digest,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision: revision,
    })
}

#[cfg(test)]
#[path = "qualification_tests.rs"]
pub(in crate::server) mod tests;
