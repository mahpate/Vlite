//! DD-009 E7 item 8 (S2, exclusive): the offline world that lane I's
//! `production::run` end-to-end tests run over.
//!
//! [`World::new`] composes every source the production suffix reads over
//! in-memory stores, each made by its own product path:
//! - the tenant seeded ABSENT at E (`b1::approved_publish`), and E's attempt
//!   membership linking the predecessor that served E, with its volume;
//! - T landed at E+1 (`transfer::{reserve, bind, work, record}`);
//! - the started successor at E+1: registered in E+1's membership under
//!   the world's context, with its claim request; claimed; T's base
//!   republished as its first set; S2's claim receipt; and S3's own fence
//!   (CR-S3-1) confirming its first head, which publishes its admission
//!   record;
//! - the C4 v1 vectors' evidence store, with a foundation bound to this
//!   world's binding and seed authorization, and one live packet for each
//!   claimed attempt (`C4Expected::SuffixLive`).
//!
//! [`World::unstarted`] is the same world with the successor registered at
//! E+1 but never claimed: no claim request, claim, first head or admission.
//! [`World::rewritten`] (FU-D3-1) starts the successor over E+1's record as
//! rewritten after T with another revision, so the successor's strict
//! enrollment is not at T's record.
//!
//! The world appends no suffix event: E5's driver appends LandedBound
//! first, and B's custody names a claimed attempt only once it has. It
//! publishes no capacity record (decision 41, P2a): G's qualification is
//! built from [`MEASUREMENT_PROFILE`] and [`World::capacity_profile_digest`].

use super::super::{
    DecimalU64, Intent, Objects, Operations, Payload, Snapshot, TransferAcknowledgement,
    TransferLanded,
    admin::Deployments,
    guard,
    no_reader_sources::{C4_FOUNDATION_SCHEMA, C4Stage, SuffixLiveStage},
    seed::{self, no_readers_authorization as b1},
    transfer,
    trusted_invocation::{C4Refs, ClaimedInvocation, StorePair, TrustedInvocation},
};
use super::ROUTE_BINDING_GENERATION;
use crate::server::{
    authority::{AuthorityStore, HeadRef},
    cloud_backup::{self as cloud, Cond, ObjectStore, StoreError, fake::Memory},
    control_state, credentials,
    failover::operations::phase_two::{
        lifecycle::suffix::qualification::{
            ArtifactRef, CampaignBinding, TaggedDigest, TrustedStoreScope,
        },
        reservation_context::resolve_suffix_reservation,
    },
    image_quarantine::{Context, MeasurementProfile},
    tenants,
    writer_authority::image::{
        self,
        history::{self, Process, Provenance},
        membership::{ClaimRequest, Expected, MemberDraft, Membership},
    },
    writer_fence::{
        State, WriterFence,
        admission::{Budget, SnapshotReceipt},
        attempt::{AttemptIdentity, AttemptNonce, ClaimLinkage},
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

/// The measurement profile of the successor's registered context.
pub(super) const MEASUREMENT_PROFILE: &str = "suffix-world.1";

const VECTOR_BINDING: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/binding.json"
);
const VECTOR_FOUNDATION: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/foundation.json"
);
const VECTOR_LIVE: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/live.json"
);
const VECTOR_OBJECTS: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/objects.json"
);

/// Every clock reading: inside the C4 v1 vectors' live window.
const NOW: u64 = 1_796_083_500_000;
/// The attempt that served E, linked in E's membership.
const PREDECESSOR: [u8; 16] = [0x5e; 16];
/// The successor attempt at E+1.
const SUCCESSOR: [u8; 16] = [0x5a; 16];
/// A disposable writer binds no memory, so its claim binds generation 0
/// (decision 27). Smoke test 2 checks the suffix's route generation is
/// this value.
const MEMORY_BINDING_GENERATION: u64 = 0;
/// The target's container app: the first label of the route's writer host.
const APP: &str = "writer";
const CONTROL_STATE: &str = "control/state.json";
/// The evidence pair's prefix.
const RETAINED: &str = "retained/";
const BINDING_DOMAIN: &str = "vlite.s8-c4-binding/1";

/// T at E+1 over a seeded ABSENT tenant, with its successor (see the module
/// documentation). Every invocation [`World::claimed`] binds reads the same
/// stores, so a fault or hook on [`World::authority`], [`World::control`],
/// [`World::archive`] or [`World::evidence`] reaches it.
pub(super) struct World {
    authority: Arc<Memory>,
    control: Arc<Memory>,
    archive: Arc<Memory>,
    evidence: Arc<Memory>,
    evidence_pair: StorePair,
    ops: Operations,
    sets: cloud::Sets,
    binding: CampaignBinding,
    target_bytes: Vec<u8>,
    intent: Intent,
    context: Context,
    reservation_id: String,
    reservation_generation: u64,
    reservation: ArtifactRef,
    foundation: ArtifactRef,
    live: Value,
    _fence: Option<WriterFence>,
}

/// How [`World::build`] starts the successor at E+1.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// Registered only.
    Unstarted,
    /// Registered, claimed and confirmed over T's landed record.
    Started,
    /// As `Started`, over E+1's record rewritten after T with another
    /// revision ([`World::rewritten`]).
    Rewritten,
}

impl World {
    /// The world with its successor started at E+1.
    pub(super) fn new() -> Self {
        Self::build(Start::Started)
    }

    /// The world with its successor registered at E+1 but not claimed: no
    /// claim request, claim, first head or admission.
    pub(super) fn unstarted() -> Self {
        Self::build(Start::Unstarted)
    }

    /// FU-D3-1: the world with its successor started over E+1's record as
    /// rewritten after T, with T's epoch, writer state and base but another
    /// revision. The successor registers, claims and confirms its first
    /// head over that revision, so its claim receipt's attempt names it:
    /// its strict enrollment verifies unbound, but not at T's record.
    /// Nothing else differs from [`World::new`].
    pub(super) fn rewritten() -> Self {
        Self::build(Start::Rewritten)
    }

    fn build(start: Start) -> Self {
        let (evidence, revisions) = vector_objects();
        let mut binding: CampaignBinding = serde_json::from_slice(VECTOR_BINDING).unwrap();
        let evidence_pair = StorePair::for_test(
            Arc::new(RetainedStore {
                memory: evidence.clone(),
                revisions,
            }),
            TrustedStoreScope {
                container: "s8-evidence".into(),
                prefix: RETAINED.into(),
                ..binding.archive.clone()
            },
        );
        let prefix = binding.scope.authority.prefix.clone();
        let tenant = binding.scope.tenant_id.clone();
        let target_bytes = serde_json::to_vec(&json!({
            "account": binding.archive.account,
            "container": binding.archive.container,
            "coordination_container": binding.scope.authority.container,
            "prefix": prefix,
        }))
        .unwrap();
        let archive_target: cloud::Target = serde_json::from_slice(&target_bytes).unwrap();

        // The tenant seeded ABSENT at E.
        let coordination = Arc::new(Memory::default());
        let archive = Arc::new(Memory::default());
        let sets = cloud::Sets::new(coordination.clone(), archive.clone(), false, prefix.clone());
        let authority = AuthorityStore::new(coordination.clone(), prefix.clone());
        let staging = tempfile::tempdir().unwrap();
        b1::approved_publish(
            &seed::bootstrap::Publish {
                authority: &authority,
                sets: &sets,
                guards: &guard::Guards::new(coordination.clone(), &prefix),
                policy: &cloud::fake::policy_capture(),
                installation: &binding.scope.installation_id,
                scope: &binding.scope.scope_id,
                staging: staging.path(),
                seed_id: &"a".repeat(32),
                config: &seed::SeedConfig::new(3, seed::Encryption::None, br#"{"mode":"empty"}"#)
                    .unwrap(),
            },
            &b1::AbsentSeedApproval::new(tenant.clone(), "absent-v1").unwrap(),
            &target_bytes,
        )
        .unwrap();
        drop(staging);
        let seeded = authority.read().unwrap();
        let seeded_head = seeded
            .record
            .head
            .clone()
            .expect("the seed serves a head at E");
        binding.scope.lineage = seeded.record.lineage.clone();
        binding.archive_target_digest.value = cloud::sha_hex(&target_bytes);
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: seeded.record.installation_id.clone(),
            scope: seeded.record.scope_id.clone(),
            lineage: seeded.record.lineage.clone(),
            store_prefix: prefix.clone(),
            measurement: Some(MeasurementProfile {
                measurement_profile_id: MEASUREMENT_PROFILE.into(),
                capacity_profile_digest: cloud::sha_hex(b"vlite suffix world capacity profile"),
            }),
        };
        Membership::open(coordination.as_ref(), &prefix, seeded.record.epoch)
            .unwrap()
            .register(draft(
                PREDECESSOR,
                &context,
                "predecessor-volume",
                Expected {
                    revision: seeded.record.revision.clone(),
                    etag: seeded.etag.clone(),
                    base: base_ref(&seeded_head),
                },
            ))
            .unwrap();

        // The control state, and T at E+1.
        let control = Arc::new(Memory::default());
        let ops = Operations::new(
            control.clone(),
            binding.scope.operations.prefix.trim_end_matches('/'),
        );
        let objects = Objects::new(control.clone(), CONTROL_STATE);
        let (issued, _) = credentials::tests::issued(&[], 0x77);
        objects
            .create(
                Snapshot::import(
                    &issued,
                    Some(&tenants::Store::for_test(vec![tenants::Tenant::for_test(
                        &tenant, None,
                    )])),
                )
                .unwrap(),
                NOW,
            )
            .unwrap();
        let transfer_authority = transfer::Authority::new(
            coordination.clone(),
            &prefix,
            &format!(
                "{}/{}",
                binding.scope.authority.endpoint, binding.scope.authority.container
            ),
        );
        let report = transfer::report(&objects, &transfer_authority, &tenant).unwrap();
        let mut target = report["target"].clone();
        target["target_id"] = "dedicated".into();
        target["app_resource_id"] = format!(
            "{}/providers/Microsoft.App/containerApps/{APP}",
            binding.resource_group_id
        )
        .into();
        target["environment_resource_id"] = format!(
            "{}/providers/Microsoft.App/managedEnvironments/env",
            binding.resource_group_id
        )
        .into();
        target["route_receipt_digest"] = "a".repeat(64).into();
        let payload = Payload::Transfer {
            tenant_id: tenant.clone(),
            target: serde_json::from_value(target).unwrap(),
            acknowledgement: TransferAcknowledgement {
                report_id: report["report"]["report_id"].as_str().unwrap().into(),
                expected_epoch: DecimalU64::from(report["report"]["epoch"].as_u64().unwrap()),
                expected_revision: report["report"]["revision"].as_str().unwrap().into(),
            },
        };
        let intent = ops
            .accept("admin", "transfer", &payload, &[], NOW)
            .unwrap()
            .intent;
        let Payload::Transfer { target, .. } = &intent.payload else {
            unreachable!()
        };
        let checked = transfer::check(&transfer_authority, &tenant, target).unwrap();
        transfer::reserve(&ops, &objects, &intent, &checked, NOW).unwrap();
        transfer::bind(&ops, &objects, &transfer_authority, &intent).unwrap();
        let deployments = Deployments::new(control.clone(), CONTROL_STATE, &ops.prefix);
        let transferred = transfer::work(
            deployments.slots(),
            &ops,
            &transfer_authority,
            &intent,
            "prefix",
        )
        .unwrap();
        transfer::record(&ops, &intent, &transferred).unwrap();
        let landed = transfer::landed(&ops, &intent).unwrap().expect("T landed");
        let reservation = resolve_suffix_reservation(
            transfer::journal(&ops),
            landed.phase_two_id(),
            target,
            landed.receipt(),
        )
        .unwrap();

        // The successor at E+1: registered before its work, then (started)
        // its claim request, its one claim CAS, its first set, its claim
        // receipt and S3's fence over them.
        let t = authority.read().unwrap();
        assert_eq!(&t.record, landed.record(), "T's landed record is live");
        let t = if start == Start::Rewritten {
            let mut record = t.record.clone();
            record.revision = "f".repeat(32);
            coordination
                .put(
                    &format!("{prefix}authority.json"),
                    &serde_json::to_vec(&record).unwrap(),
                    Cond::Match(&t.etag),
                )
                .unwrap();
            let rewritten = authority.read().unwrap();
            assert_ne!(rewritten.record.revision, landed.record().revision);
            rewritten
        } else {
            t
        };
        let base = t.record.base.clone().expect("T froze E's head");
        assert_eq!(base, seeded_head, "T's base is E's head");
        let successor = AttemptNonce::new(SUCCESSOR);
        let membership = Membership::open(coordination.as_ref(), &prefix, landed.epoch()).unwrap();
        membership
            .register(draft(
                SUCCESSOR,
                &context,
                "successor-volume",
                Expected {
                    revision: t.record.revision.clone(),
                    etag: t.etag.clone(),
                    base: base_ref(&base),
                },
            ))
            .unwrap();
        let fence = (start != Start::Unstarted).then(|| {
            membership
                .request_claim(&ClaimRequest {
                    schema: history::CLAIM_REQUEST_SCHEMA.into(),
                    operation_id: format!("start-{}", successor.hex()),
                    nonce: successor.hex(),
                    epoch: t.record.epoch,
                    revision: t.record.revision.clone(),
                    etag: t.etag.clone(),
                    requested_unix_ms: NOW,
                })
                .unwrap();
            let (claim, _) = authority.claim(&t, NOW).unwrap();
            let mut ha = sets.open_archive_ha_at(&base).unwrap().manifest;
            let uploads: Vec<_> = ha
                .manifest
                .objects
                .iter()
                .map(|entry| {
                    cloud::Upload::bytes(
                        if entry.role == cloud::ROLE_DATABASE {
                            cloud::ROLE_DATABASE
                        } else {
                            cloud::ROLE_BUNDLE
                        },
                        archive
                            .raw(&format!(
                                "{prefix}sets/{}/objects/{}",
                                ha.manifest.set_id, entry.sha256
                            ))
                            .unwrap(),
                    )
                })
                .collect();
            ha.manifest.set_id = cloud::new_set_id(NOW).unwrap();
            ha.authority.epoch = claim.epoch;
            ha.authority.writer_id = claim.writer_id.clone();
            sets.publish_ha(&authority, &claim, &ha, &uploads, NOW, &cloud::fake::open)
                .unwrap();
            let receipt = serde_json::to_vec(&image::Receipt {
                schema: "vlite.writer-image-receipt/1".into(),
                attempt: image::AttemptRecord {
                    installation_id: t.record.installation_id.clone(),
                    scope_id: t.record.scope_id.clone(),
                    lineage: t.record.lineage.clone(),
                    target: archive_target.clone(),
                    epoch: t.record.epoch,
                    nonce: successor.hex(),
                    revision: t.record.revision.clone(),
                    etag: t.etag.clone(),
                    base: base_ref(&base),
                },
                writer_id: claim.writer_id.clone(),
                claim_epoch: claim.epoch,
                claim_revision: claim.revision.clone(),
                claimed_unix_ms: NOW,
            })
            .unwrap();
            image::decode_claim_receipt(&receipt).unwrap();
            coordination
                .put(
                    &image::coordination_name(&prefix, claim.epoch, image::CLAIM_FILE),
                    &receipt,
                    Cond::Create,
                )
                .unwrap();
            let fence = WriterFence::disposable(
                AuthorityStore::new(coordination.clone(), prefix.clone()),
                claim.clone(),
                AttemptIdentity {
                    installation_id: t.record.installation_id.clone(),
                    scope_id: t.record.scope_id.clone(),
                    lineage: t.record.lineage.clone(),
                    target: archive_target.clone(),
                    epoch: claim.epoch,
                    writer_id: claim.writer_id.clone(),
                    attempt: successor,
                },
                ClaimLinkage {
                    claim_receipt_sha256: cloud::sha_hex(&receipt),
                    memory_binding_generation: MEMORY_BINDING_GENERATION,
                },
                Budget {
                    commits: 10,
                    bytes: 1 << 20,
                },
            )
            .unwrap();
            fence.transition(State::Recovering).unwrap();
            fence.transition(State::Serving).unwrap();
            let observed = authority.read().unwrap();
            let head = observed
                .record
                .head
                .clone()
                .expect("the successor's first set");
            fence.begin_ledger(head.sequence).unwrap();
            let cut = fence.cut_snapshot(head.sequence).unwrap();
            fence
                .confirm_snapshot(
                    &cut,
                    &SnapshotReceipt {
                        observed,
                        set_id: head.set_id.clone(),
                        database_sha256: head.chain_sha256.clone(),
                    },
                )
                .unwrap();
            fence
        });

        // C4: the foundation binds this world's binding and seed
        // authorization; each claimed attempt gets its own live packet.
        let proof = b1::load_no_readers_authorization(&b1::ResolvedSeedOrigin::from_transfer(
            &sets,
            &tenant,
            &binding.scope.installation_id,
            &binding.scope.scope_id,
            &binding.scope.lineage,
            &target_bytes,
        ))
        .unwrap();
        let store = evidence_pair.store().clone();
        let mut foundation: Value = serde_json::from_slice(VECTOR_FOUNDATION).unwrap();
        foundation["binding"] = value(&binding);
        foundation["binding_digest"] = value(&tagged(BINDING_DOMAIN, &value(&binding)));
        foundation["seed_authorization"] = value(&retain(
            store.as_ref(),
            &coordination.raw(&proof.reference().name).unwrap(),
        ));
        let foundation_ref = retain(store.as_ref(), &canonical(&foundation));
        let mut live: Value = serde_json::from_slice(VECTOR_LIVE).unwrap();
        live["foundation"] = value(&foundation_ref);
        live["foundation_digest"] = value(&tagged(C4_FOUNDATION_SCHEMA, &foundation));
        live["binding_digest"] = foundation["binding_digest"].clone();
        let reservation_ref = retain(
            store.as_ref(),
            &control.raw(reservation.reservation_id()).unwrap(),
        );
        Self {
            authority: coordination,
            control,
            archive,
            evidence,
            evidence_pair,
            ops,
            sets,
            binding,
            target_bytes,
            reservation_id: reservation.reservation_id().into(),
            reservation_generation: reservation.generation(),
            intent,
            context,
            reservation: reservation_ref,
            foundation: foundation_ref,
            live,
            _fence: fence,
        }
    }

    /// The operation records: the same store `Arc` as every invocation's
    /// operations pair.
    pub(super) fn ops(&self) -> &Operations {
        &self.ops
    }

    /// Claims the suffix grant under `attempt` (a C4 resource name: ASCII
    /// letters, digits, `-`, `.` or `_`) at the journal's next fence, then
    /// binds a fresh trusted invocation over the world's stores to it, with
    /// a live C4 packet for exactly that attempt and fence. Each call takes
    /// over from the previous holder. It appends no suffix event.
    pub(super) fn claimed(&self, attempt: &str) -> ClaimedInvocation {
        let objects = Objects::new(self.control.clone(), CONTROL_STATE);
        let landed = self.landed();
        let predecessor = self
            .ops
            .suffix_predecessor(&self.intent.operation_id)
            .unwrap();
        let fence = predecessor.fence() + 1;
        let mut live = self.live.clone();
        // B consumes each invocation ID once, so each claim gets its own.
        live["invocation_id"] =
            Value::from(&cloud::sha_hex(format!("{attempt}/{fence}").as_bytes())[..32]);
        live["stage"] = value(&C4Stage::SuffixLive(Box::new(SuffixLiveStage {
            operation_id: self.intent.operation_id.clone(),
            attempt_id: attempt.into(),
            fence,
            reservation: self.reservation.clone(),
        })));
        let live = retain(self.evidence_pair.store().as_ref(), &canonical(&live));
        let owned = self
            .ops
            .claim_suffix(&objects, &self.intent, attempt, &landed, &predecessor)
            .unwrap();
        assert_eq!(owned.fence_generation(), fence);
        TrustedInvocation::for_test(
            &self.ops,
            NOW,
            self.binding.clone(),
            self.target_bytes.clone(),
            self.sets.clone(),
            StorePair::for_test(self.authority.clone(), self.binding.scope.authority.clone()),
            StorePair::for_test(
                self.ops.store.clone(),
                self.binding.scope.operations.clone(),
            ),
            StorePair::for_test(self.archive.clone(), self.binding.archive.clone()),
            self.evidence_pair.clone(),
            C4Refs::for_test(self.foundation.clone(), live),
        )
        .unwrap()
        .claimed(objects, self.intent.clone(), landed, owned)
        .unwrap()
    }

    /// The successor's route. It passes CR-I8-2 (`check_route`) for this T:
    /// unrouted at reservation, so no predecessor; the binding's tenant and
    /// lineage; E+1; binding generation 0; and a writer host whose first
    /// label is the target app's name.
    pub(super) fn route(&self) -> control_state::Route {
        control_state::Route {
            tenant: self.binding.scope.tenant_id.clone(),
            kind: control_state::Kind::Dedicated,
            writer: format!("https://{APP}.wonderfulsea-0123abcd.eastus.azurecontainerapps.io"),
            reader: None,
            audience: "vlite-successor".into(),
            lineage: u64::from_str_radix(&self.binding.scope.lineage, 16).unwrap(),
            epoch: Some(self.landed().epoch()),
            authority_mode: None,
            binding_generation: ROUTE_BINDING_GENERATION,
            read_routing: control_state::ReadRouting::WriterOnly,
        }
    }

    /// The capacity profile digest of the successor's registered context,
    /// beside [`MEASUREMENT_PROFILE`].
    pub(super) fn capacity_profile_digest(&self) -> &str {
        &self
            .context
            .measurement
            .as_ref()
            .expect("the world's context is measured")
            .capacity_profile_digest
    }

    /// The authority's coordination store: the authority record, the seed
    /// origin, claim receipts, first heads, admission and memberships.
    pub(super) fn authority(&self) -> &Arc<Memory> {
        &self.authority
    }

    /// The control store: the control state and the operation records.
    pub(super) fn control(&self) -> &Arc<Memory> {
        &self.control
    }

    /// The C4 evidence objects, under `retained/`. The invocation's evidence
    /// store reads them through the vectors' retention revisions.
    pub(super) fn evidence(&self) -> &Arc<Memory> {
        &self.evidence
    }

    /// The archive's data store: the sets.
    pub(super) fn archive(&self) -> &Arc<Memory> {
        &self.archive
    }

    fn landed(&self) -> TransferLanded {
        transfer::landed(&self.ops, &self.intent)
            .unwrap()
            .expect("T landed")
    }
}

fn draft(nonce: [u8; 16], context: &Context, volume: &str, expected: Expected) -> MemberDraft {
    MemberDraft {
        nonce: AttemptNonce::new(nonce).hex(),
        context: context.clone(),
        volume: volume.into(),
        provenance: Provenance {
            process: Process::Unavailable,
            replica: None,
            binary_sha256: "d".repeat(64),
        },
        expected,
        registered_unix_ms: NOW,
    }
}

fn base_ref(head: &HeadRef) -> image::BaseRef {
    image::BaseRef {
        set_id: head.set_id.clone(),
        epoch: head.epoch,
        sequence: head.sequence,
        manifest_sha256: head.manifest_sha256.clone(),
    }
}

fn value(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// C4's restricted canonical form: serde_json's sorted maps, compact.
fn canonical(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

/// C4's tagged digest: SHA-256 over the length-framed domain and bytes.
fn tagged(domain: &str, value: &Value) -> TaggedDigest {
    let bytes = canonical(value);
    let mut hash = Sha256::new();
    for frame in [domain.as_bytes(), bytes.as_slice()] {
        hash.update((frame.len() as u64).to_be_bytes());
        hash.update(frame);
    }
    TaggedDigest {
        algorithm: "sha256".into(),
        domain: domain.into(),
        value: format!("{:x}", hash.finalize()),
    }
}

/// Retains `bytes` in the evidence store by their digest, once.
fn retain(store: &dyn ObjectStore, bytes: &[u8]) -> ArtifactRef {
    let hash = cloud::sha_hex(bytes);
    let name = format!("objects/{hash}");
    let full = format!("{RETAINED}{name}");
    let revision = match store.get(&full, 16 * 1024 * 1024) {
        Ok(blob) => {
            assert_eq!(blob.bytes, bytes);
            blob.etag
        }
        Err(StoreError::NotFound) => store.put(&full, bytes, Cond::Create).unwrap(),
        Err(error) => panic!("retain {full}: {error:?}"),
    };
    ArtifactRef {
        name,
        raw_sha256: hash,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision: revision,
    }
}

/// The C4 v1 vectors' retained objects, and their retention revisions.
fn vector_objects() -> (Arc<Memory>, BTreeMap<String, String>) {
    use base64::Engine;
    #[derive(serde::Deserialize)]
    struct Object {
        bytes_base64: String,
        name: String,
        retention_revision: String,
    }
    let memory = Arc::new(Memory::default());
    let mut revisions = BTreeMap::new();
    for object in serde_json::from_slice::<Vec<Object>>(VECTOR_OBJECTS).unwrap() {
        let name = format!("{RETAINED}{}", object.name);
        memory.set_raw(
            &name,
            &base64::engine::general_purpose::STANDARD
                .decode(object.bytes_base64)
                .unwrap(),
        );
        revisions.insert(name, object.retention_revision);
    }
    (memory, revisions)
}

/// The evidence store: the world's evidence memory, which reports the
/// vectors' own retention revisions as their ETags.
struct RetainedStore {
    memory: Arc<Memory>,
    revisions: BTreeMap<String, String>,
}

impl ObjectStore for RetainedStore {
    fn get(&self, name: &str, max: u64) -> Result<cloud::Blob, StoreError> {
        let mut blob = self.memory.get(name, max)?;
        if let Some(revision) = self.revisions.get(name) {
            blob.etag = revision.clone();
        }
        Ok(blob)
    }
    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        self.memory.download(name, out, max)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.memory.put(name, bytes, cond)
    }
    fn put_file(
        &self,
        name: &str,
        path: &std::path::Path,
        cond: Cond<'_>,
    ) -> Result<String, StoreError> {
        self.memory.put_file(name, path, cond)
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.memory.delete(name)
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.memory.list(prefix)
    }
}

/// The world's acceptance: one smoke test per source the production suffix
/// reads, over [`World::new`] (and [`World::unstarted`] where it differs).
mod tests {
    use super::*;
    use crate::server::{
        failover::operations::phase_two::lifecycle::suffix::{
            ClaimHistory, MembershipClaimHistory, StartupAdapter, contract,
            driver::{AdmissionPort, IdentityContext, PortError, StartupPort},
        },
        reader_apply::{closure, enrollment},
        writer_fence::{admission_record, first_head},
    };

    /// A port's result, which has no `Debug`: Pending names its reason.
    fn ok<T>(result: Result<T, PortError>) -> T {
        match result {
            Ok(value) => value,
            Err(PortError::Pending(reason)) => {
                panic!("Pending {}: {}", reason.category, reason.subject)
            }
            Err(PortError::Unresolved(receipt)) => panic!("Unresolved {}", receipt.locator),
            Err(PortError::Refused(error)) => panic!("Refused {error:?}"),
        }
    }

    impl World {
        fn prefix(&self) -> &str {
            &self.binding.scope.authority.prefix
        }

        fn claim_name(&self) -> String {
            image::coordination_name(self.prefix(), self.landed().epoch(), image::CLAIM_FILE)
        }

        /// Packet S as lane I builds it: the trusted target, T's store ID and
        /// the world's context, over E+1's attempt membership.
        fn startup(&self) -> StartupAdapter {
            let Payload::Transfer { target, .. } = &self.intent.payload else {
                unreachable!()
            };
            let history: Arc<dyn ClaimHistory> = Arc::new(MembershipClaimHistory::new(
                self.sets.clone(),
                self.landed().epoch(),
            ));
            StartupAdapter::new(
                self.sets.clone(),
                serde_json::from_slice(&self.target_bytes).unwrap(),
                target.authority_store_id.clone(),
                self.context.clone(),
                history,
            )
        }

        fn verified(&self) -> enrollment::VerifiedEnrollment {
            enrollment::verify(
                &self.sets,
                self.prefix(),
                &self.target_bytes,
                enrollment::Expect {
                    lifecycle: Some(self.landed().record().clone()),
                    route_binding_generation: ROUTE_BINDING_GENERATION,
                },
            )
            .unwrap()
        }

        fn seed_authorization(&self) -> b1::VerifiedSeedAbsent {
            let scope = &self.binding.scope;
            b1::load_no_readers_authorization(&b1::ResolvedSeedOrigin::from_transfer(
                &self.sets,
                &scope.tenant_id,
                &scope.installation_id,
                &scope.scope_id,
                &scope.lineage,
                &self.target_bytes,
            ))
            .unwrap()
        }

        /// E5's driver's first step for a claimed attempt: LandedBound with
        /// its identity, which B's custody then names.
        fn bind_landed(&self, claimed: &ClaimedInvocation) {
            let (owned, landed) = (claimed.held().owned(), claimed.held().landed());
            let identity = owned
                .identity(
                    landed,
                    &IdentityContext {
                        reservation_id: self.reservation_id.clone(),
                        reservation_generation: self.reservation_generation,
                        context_digest: "d".repeat(64),
                        measurement_profile: MEASUREMENT_PROFILE.into(),
                    },
                )
                .unwrap();
            self.ops
                .append_suffix_event(
                    owned,
                    &contract::SuffixEvent::LandedBound {
                        identity,
                        receipt: contract::ReceiptRef {
                            locator: format!("operations/{}/transfer", landed.phase_two_id()),
                            digest: landed.receipt().into(),
                            revision: landed.phase_two_id().into(),
                        },
                    },
                )
                .unwrap();
        }

        /// K's seeded ABSENT plan for `claimed` over the successor's strict
        /// enrollment (operation, L, E+1's writer and nonce, generation 0
        /// and the seed reference), with the seed authorization's bytes.
        fn absent_plan(
            &self,
            claimed: &ClaimedInvocation,
            verified: &enrollment::VerifiedEnrollment,
        ) -> (Vec<u8>, closure::Plan) {
            let proof = self.seed_authorization();
            let t = verified.target();
            let plan = closure::Plan {
                binding: closure::Binding {
                    operation: self.intent.operation_id.clone(),
                    lifecycle_generation: claimed.held().owned().lifecycle_generation(),
                    epoch: t.epoch,
                    writer: t.writer_id.clone(),
                    nonce: t.startup_attempt_nonce.clone(),
                    binding_generation: t.memory_binding_generation,
                    authority: closure::Authority::NoReadersAuthorization(
                        proof.reference().clone(),
                    ),
                },
                inventory: closure::Inventory {
                    revision: "d".repeat(64),
                    configuration_sha256: proof.configuration_sha256().into(),
                    desired: 0,
                    old: vec![],
                    successors: vec![],
                    current: vec![],
                    replacement: vec![],
                    inflight: vec![],
                    restores: vec![],
                    writer_roots: vec![],
                },
                route: closure::Route {
                    generation: 1,
                    sha256: "e".repeat(64),
                    readers: vec![],
                    binding_generation: t.memory_binding_generation,
                },
            };
            (self.authority.raw(&proof.reference().name).unwrap(), plan)
        }
    }

    /// Smoke 1: packet S resolves the started successor's claim at E+1 from
    /// its exact receipt and E+1's membership; an unstarted one is Pending
    /// Missing on that receipt.
    #[test]
    fn startup_claims_the_successor_at_e_plus_1_and_an_unstarted_one_is_missing() {
        let w = World::new();
        let landed = w.landed();
        let startup = ok(w.startup().claim(&landed));
        let receipt = w.authority().get(&w.claim_name(), 64 * 1024).unwrap();
        assert_eq!(
            startup.claim,
            contract::ReceiptRef {
                locator: w.claim_name(),
                digest: cloud::sha_hex(&receipt.bytes),
                revision: receipt.etag,
            }
        );
        assert_eq!(startup.epoch, landed.epoch());
        assert_eq!(startup.nonce, AttemptNonce::new(SUCCESSOR).hex());
        let record = w.sets.read_authority().unwrap().unwrap().record;
        assert_eq!(record.writer_id, Some(startup.writer.clone()));
        assert!(startup.first_head.is_none());

        let u = World::unstarted();
        let Err(PortError::Pending(reason)) = u.startup().claim(&u.landed()) else {
            panic!("an unstarted successor's claim is Pending");
        };
        assert_eq!(
            (reason.category.as_str(), reason.subject.as_str()),
            ("Missing", u.claim_name().as_str())
        );
        // An unstarted world still claims the suffix grant.
        u.claimed("suffix");
    }

    /// Smoke 2: S3's own admission adapter finds the successor's first head
    /// and admission record, which S3's fence published, at the suffix's
    /// route generation.
    #[test]
    fn s3s_fence_published_the_successors_first_head_and_admission() {
        let w = World::new();
        let landed = w.landed();
        let startup = ok(w.startup().claim(&landed));
        let admission = admission_record::Adapter::new(
            w.sets.clone(),
            w.target_bytes.clone(),
            landed.record().clone(),
            ROUTE_BINDING_GENERATION,
        );
        let next = ok(admission.first_head(&landed, &startup));
        assert_eq!(
            next.first_head.as_ref().map(|head| head.locator.clone()),
            Some(first_head::first_head_name(w.prefix(), landed.epoch()))
        );
        let admitted = ok(admission.admitted(&next));
        assert_eq!(
            admitted.locator,
            admission_record::admission_name(w.prefix(), landed.epoch())
        );
    }

    /// Smoke 3: the successor enrolls strictly against T's landed record.
    #[test]
    fn the_successor_enrolls_strictly_against_t() {
        let w = World::new();
        let verified = w.verified();
        let target = verified.target();
        assert_eq!(target.epoch, w.landed().epoch());
        assert_eq!(
            target.startup_attempt_nonce,
            AttemptNonce::new(SUCCESSOR).hex()
        );
        assert_eq!(target.memory_binding_generation, MEMORY_BINDING_GENERATION);
    }

    /// FU-D3-1: over [`World::rewritten`], the successor's strict enrollment
    /// verifies unbound to a lifecycle, and refuses at T's landed record,
    /// whose revision its claim's attempt does not name. That is what K's
    /// replay port loses if it verifies with no lifecycle record (D3-M9).
    #[test]
    fn the_rewritten_successor_enrolls_only_unbound_to_t() {
        let w = World::rewritten();
        let verify = |lifecycle| {
            enrollment::verify(
                &w.sets,
                w.prefix(),
                &w.target_bytes,
                enrollment::Expect {
                    lifecycle,
                    route_binding_generation: ROUTE_BINDING_GENERATION,
                },
            )
        };
        match verify(None) {
            Ok(verified) => assert_eq!(verified.target().epoch, w.landed().epoch()),
            Err(error) => panic!("the rewritten successor's enrollment: {error:?}"),
        }
        let Err(error) = verify(Some(w.landed().record().clone())) else {
            panic!("the rewritten successor enrolled at T's record")
        };
        assert_eq!(error.code, "reader_enrollment_unproven");
        assert_eq!(
            error.message,
            "strict enrollment lifecycle or route differs"
        );
    }

    /// Smoke 4: T's seed origin loads the seed's no-readers authorization,
    /// and C4's foundation binds exactly its bytes.
    #[test]
    fn the_seed_authorization_loads_from_t_and_c4_binds_it() {
        let w = World::new();
        let proof = w.seed_authorization();
        let bytes = w.authority().raw(&proof.reference().name).unwrap();
        let foundation: Value = serde_json::from_slice(
            &w.evidence()
                .raw(&format!("{RETAINED}{}", w.foundation.name))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            foundation["seed_authorization"]["raw_sha256"],
            cloud::sha_hex(&bytes)
        );
    }

    /// Smoke 5: B authorizes the seeded ABSENT plan for a claimed attempt
    /// once it has bound T; a second claim takes over at the next fence and
    /// authorizes in turn, and the fenced attempt no longer does.
    #[test]
    fn each_claimed_attempt_authorizes_the_absent_plan_at_its_own_fence() {
        let w = World::new();
        let verified = w.verified();
        let first = w.claimed("suffix");
        w.bind_landed(&first);
        let (bytes, plan) = w.absent_plan(&first, &verified);
        w.ops()
            .no_readers_authorizer(first.no_readers_campaign())
            .authorize(&bytes, &verified, &plan)
            .unwrap();

        let second = w.claimed("suffix-2");
        assert_eq!(
            second.held().owned().fence_generation(),
            first.held().owned().fence_generation() + 1
        );
        w.bind_landed(&second);
        let (bytes, plan) = w.absent_plan(&second, &verified);
        w.ops()
            .no_readers_authorizer(second.no_readers_campaign())
            .authorize(&bytes, &verified, &plan)
            .unwrap();
        assert!(
            w.ops()
                .no_readers_authorizer(first.no_readers_campaign())
                .authorize(&bytes, &verified, &plan)
                .is_err(),
            "the fenced attempt no longer authorizes"
        );
    }

    /// Smoke 6: the route passes CR-I8-2 for this T.
    #[test]
    fn the_route_passes_cr_i8_2() {
        let w = World::new();
        let (snapshot, _) = Objects::new(w.control().clone(), CONTROL_STATE)
            .read()
            .unwrap();
        super::super::check_route(
            &w.route(),
            &snapshot,
            &w.intent,
            w.landed().epoch(),
            &w.binding,
        )
        .unwrap();
    }

    /// Smoke 7: E's membership links its predecessor with a volume; E+1's
    /// links the successor under the world's context, with its claim
    /// request only once started.
    #[test]
    fn e_links_its_predecessor_and_e_plus_1_its_successor() {
        let w = World::new();
        let epoch = w.landed().epoch();
        let (predecessor, _) = Membership::open(w.authority().as_ref(), w.prefix(), epoch - 1)
            .unwrap()
            .lookup(&AttemptNonce::new(PREDECESSOR).hex())
            .unwrap();
        assert!(!predecessor.volume.is_empty());
        let (successor, claim) = Membership::open(w.authority().as_ref(), w.prefix(), epoch)
            .unwrap()
            .lookup(&AttemptNonce::new(SUCCESSOR).hex())
            .unwrap();
        assert_eq!(successor.context, w.context);
        assert_eq!(
            successor.context.measurement,
            Some(MeasurementProfile {
                measurement_profile_id: MEASUREMENT_PROFILE.into(),
                capacity_profile_digest: w.capacity_profile_digest().into(),
            })
        );
        assert_eq!(
            claim.map(|request| request.operation_id),
            Some(successor.operation_id)
        );

        let u = World::unstarted();
        let (_, claim) = Membership::open(u.authority().as_ref(), u.prefix(), epoch)
            .unwrap()
            .lookup(&AttemptNonce::new(SUCCESSOR).hex())
            .unwrap();
        assert!(claim.is_none());
    }

    /// Smoke 8: the world's stores are every claimed invocation's own, so a
    /// fault or hook on them reaches it.
    #[test]
    fn the_world_stores_are_each_invocations_own() {
        let w = World::new();
        let claimed = w.claimed("suffix");
        let invocation = claimed.invocation();
        let same = |memory: &Arc<Memory>, pair: &StorePair| {
            let store: Arc<dyn ObjectStore> = memory.clone();
            Arc::ptr_eq(&store, pair.store())
        };
        assert!(same(w.authority(), invocation.authority()));
        assert!(same(w.control(), invocation.operations()));
        assert!(Arc::ptr_eq(&w.ops().store, invocation.operations().store()));
        assert!(same(w.archive(), invocation.archive()));
        let live = invocation.c4().live();
        let name = format!("{RETAINED}{}", live.name);
        assert!(w.evidence().raw(&name).is_some());
        assert_eq!(
            invocation
                .evidence()
                .store()
                .get(&name, 16 * 1024 * 1024)
                .unwrap()
                .etag,
            live.retention_revision
        );
    }
}
