use super::*;
use crate::server::reader_apply::enrollment::{self, Expect};
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, TaggedDigest,
    },
    tenant_provisioning::{
        no_reader_sources::{C4Stage, SuffixLiveStage, VerifiedCampaignC4},
        no_readers_seam::{NoReadersAuthorizer, VerifiedNoReaders},
        trusted_invocation::AbsentRoster,
    },
};
use cloud::fake::{Fault, Memory, Op};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

struct State {
    plan: Result<Plan>,
    route: Result<Route>,
    authorized: bool,
    generation: Result<u64>,
    target: Result<control_state::Route>,
}

// Fake amendment-3 inputs, not a WP-B1/C4 producer.
#[derive(Clone)]
pub(in crate::server) struct Sources {
    state: Arc<Mutex<State>>,
    authorization: Vec<u8>,
}

fn startup(verified: &VerifiedEnrollment) -> StartupBinding {
    use crate::server::failover::operations::phase_two::lifecycle::suffix::contract::ReceiptRef;
    let b = verified.binding();
    let reference = |o: &enrollment::ObjectBinding| ReceiptRef {
        locator: o.name.clone(),
        digest: o.sha256.clone(),
        revision: o.etag.clone(),
    };
    StartupBinding {
        claim: reference(&b.claim),
        epoch: b.epoch,
        writer: b.writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        first_head: Some(reference(&b.first_head)),
    }
}

fn target_route(startup: &StartupBinding) -> control_state::Route {
    let mut route = control_state::Route::dedicated_for_test(&"c".repeat(32), startup.epoch);
    route.writer = format!("https://{}.internal", startup.writer);
    route.reader = None;
    route
}

impl AbsentPlanInputs for Sources {
    fn roster(&self) -> Result<AbsentRoster> {
        let state = self.state.lock().unwrap();
        let plan = state.plan.as_ref().map_err(Clone::clone)?;
        AbsentRoster::new(
            plan.inventory.configuration_sha256.clone(),
            plan.inventory.revision.clone(),
        )
    }

    fn target_route(&self, startup: &StartupBinding) -> Result<control_state::Route> {
        let target = self.state.lock().unwrap().target.clone()?;
        assert_eq!(target.writer, target_route(startup).writer);
        Ok(target)
    }

    fn control_generation(&self) -> Result<u64> {
        self.state.lock().unwrap().generation.clone()
    }

    fn live_route(&self) -> Result<Route> {
        self.state.lock().unwrap().route.clone()
    }
}

struct FakeAuthorizer {
    state: Arc<Mutex<State>>,
    authorization: Vec<u8>,
    responses: Mutex<VecDeque<Result<(ObjectRef, String)>>>,
    calls: AtomicUsize,
}

impl FakeAuthorizer {
    fn new(sources: &Sources) -> Arc<Self> {
        Arc::new(Self {
            state: sources.state.clone(),
            authorization: sources.authorization.clone(),
            responses: Mutex::new(VecDeque::new()),
            calls: AtomicUsize::new(0),
        })
    }

    fn respond(&self, response: Result<(ObjectRef, String)>) {
        self.responses.lock().unwrap().push_back(response);
    }
}

impl NoReadersAuthorizer for FakeAuthorizer {
    fn authorize(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<VerifiedNoReaders> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(verified.binding().epoch, plan.binding.epoch);
        let state = self.state.lock().unwrap();
        if !state.authorized || bytes != self.authorization {
            return Err(ClosureError::Unavailable(AUTHORIZATION));
        }
        let approved = state.plan.as_ref().map_err(Clone::clone)?;
        if approved != plan {
            return Err(ClosureError::Changed("authorized empty roster"));
        }
        let Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
            panic!("non-ABSENT authority reached the authorizer");
        };
        let (authorization, configuration) = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| {
                Ok((
                    expected.clone(),
                    approved.inventory.configuration_sha256.clone(),
                ))
            })?;
        let artifact = ArtifactRef {
            name: authorization.name.clone(),
            raw_sha256: authorization.sha256.clone(),
            byte_length: bytes.len() as u64,
            media_type: "application/json".into(),
            retention_revision: authorization.etag.clone(),
        };
        let digest = TaggedDigest {
            algorithm: "sha256".into(),
            domain: "test-only-c4".into(),
            value: "d".repeat(64),
        };
        let c4 = VerifiedCampaignC4::for_test(
            digest.clone(),
            digest.clone(),
            digest,
            artifact.clone(),
            C4Stage::SuffixLive(Box::new(SuffixLiveStage {
                operation_id: plan.binding.operation.clone(),
                attempt_id: "test-attempt".into(),
                fence: 1,
                reservation: artifact.clone(),
                custody_before: artifact.clone(),
                custody_after: artifact.clone(),
                route_history: artifact,
            })),
        );
        Ok(VerifiedNoReaders::for_test(
            authorization,
            configuration,
            c4,
        ))
    }
}

fn archive_reference(
    sets: &cloud::Sets,
    data: &Memory,
    head: &HeadRef,
) -> Result<ReferenceClosure> {
    let archive = sets
        .open_archive_ha_at(head)
        .map_err(|_| ClosureError::Unavailable("archive metadata"))?;
    let (_, prefix) = sets.coordination();
    let root = format!("{prefix}sets/{}/", head.set_id);
    let object = |name: String, digest: &str| -> Result<ObjectRef> {
        let blob = data
            .get(&name, 64 << 20)
            .map_err(|_| ClosureError::Unavailable("archive object"))?;
        if cloud::sha_hex(&blob.bytes) != digest {
            return Err(ClosureError::Changed("archive object digest"));
        }
        Ok(ObjectRef {
            name,
            sha256: digest.into(),
            etag: blob.etag,
        })
    };
    let mut digests = archive
        .manifest
        .manifest
        .objects
        .iter()
        .map(|entry| entry.sha256.clone())
        .collect::<BTreeSet<_>>();
    for checkpoint in archive.checkpoints() {
        digests.insert(checkpoint.checkpoint.segment_sha256.clone());
        digests.insert(checkpoint.checkpoint.bundle_sha256.clone());
    }
    let reference = ReferenceClosure {
        head: head.clone(),
        manifest: object(format!("{root}manifest.json"), &head.manifest_sha256)?,
        segments: digests
            .iter()
            .map(|digest| object(format!("{root}objects/{digest}"), digest))
            .collect::<Result<_>>()?,
        index: head
            .index_sha256
            .as_ref()
            .map(|digest| object(format!("{root}objects/{digest}"), digest))
            .transpose()?,
    };
    validate_closure(&reference)?;
    Ok(reference)
}

fn fixture() -> (
    crate::server::cloud_recovery::tests::Env,
    VerifiedEnrollment,
    Sources,
) {
    let (env, _, bytes) = enrollment::tests::fixture();
    let verified = enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
    let target = verified.target();
    let authorization = b"test-only post-authorization seam, not WP-B1".to_vec();
    let name = "seed/no-readers-authorization.json";
    let etag = env.meta.put(name, &authorization, Cond::Create).unwrap();
    let binding = Binding {
        operation: "operation".into(),
        lifecycle_generation: 7,
        epoch: target.epoch,
        writer: target.writer_id.clone(),
        nonce: target.startup_attempt_nonce.clone(),
        binding_generation: target.memory_binding_generation,
        authority: Authority::NoReadersAuthorization(ObjectRef {
            name: name.into(),
            sha256: cloud::sha_hex(&authorization),
            etag,
        }),
    };
    let record = env.sets.read_authority().unwrap().unwrap().record;
    let base = archive_reference(&env.sets, &env.data, record.base.as_ref().unwrap()).unwrap();
    let head = archive_reference(&env.sets, &env.data, record.head.as_ref().unwrap()).unwrap();
    let plan = Plan {
        binding,
        inventory: Inventory {
            revision: "b".repeat(64),
            configuration_sha256: "c".repeat(64),
            desired: 0,
            old: vec![],
            successors: vec![],
            current: vec![base],
            replacement: vec![head],
            inflight: vec![],
            restores: vec![],
            writer_roots: vec![],
        },
        route: Route {
            generation: 8,
            sha256: control_state::route_digest(&target_route(&startup(&verified))),
            readers: vec![],
            binding_generation: target.memory_binding_generation,
        },
    };
    let sources = Sources {
        state: Arc::new(Mutex::new(State {
            route: Ok(plan.route.clone()),
            plan: Ok(plan),
            authorized: true,
            generation: Ok(7),
            target: Ok(target_route(&startup(&verified))),
        })),
        authorization,
    };
    (env, verified, sources)
}

fn backend<'a>(
    sets: &cloud::Sets,
    verified: &'a VerifiedEnrollment,
    sources: &'a Sources,
) -> Backend<'a> {
    let binding = sources
        .state
        .lock()
        .unwrap()
        .plan
        .as_ref()
        .unwrap()
        .binding
        .clone();
    Backend::verified(sets, verified, &binding)
        .unwrap()
        .with_no_readers(FakeAuthorizer::new(sources))
        .with_absent(Arc::new(sources.clone()))
        .with_startup(startup(verified))
}

pub(in crate::server) fn adapter_fixture() -> (
    crate::server::cloud_recovery::tests::Env,
    VerifiedEnrollment,
    Binding,
    Sources,
    Arc<dyn NoReadersAuthorizer>,
    StartupBinding,
) {
    let (env, verified, sources) = fixture();
    let binding = sources.state.lock().unwrap().plan.clone().unwrap().binding;
    let authorizer = FakeAuthorizer::new(&sources);
    let startup = startup(&verified);
    (env, verified, binding, sources, authorizer, startup)
}

impl Sources {
    pub(in crate::server) fn advance_route(&self) {
        let mut state = self.state.lock().unwrap();
        let plan = state.plan.as_mut().unwrap();
        plan.route.generation += 1;
        let generation = plan.route.generation;
        state.route = Ok(plan.route.clone());
        state.generation = Ok(generation - 1);
    }
}

fn owner(fence: u64) -> Owner {
    Owner {
        owner_digest: format!("{fence:064x}"),
        fence,
    }
}

fn start(backend: &Backend<'_>) -> ParentHeld {
    backend.take_over(&owner(1)).unwrap();
    begin(
        backend,
        backend,
        &backend.sets,
        backend.verified,
        &backend.binding,
        &owner(1),
    )
    .unwrap()
}

fn resumed(backend: &Backend<'_>, owner: &Owner) -> Result<Resumed> {
    resume(
        backend,
        backend,
        &backend.sets,
        backend.verified,
        &backend.binding,
        owner,
    )
}

fn drained(backend: &Backend<'_>) -> ReaderReferenceClosureReceipt {
    let mut receipt = *start(backend).receipt;
    receipt.phase = Phase::Drained;
    receipt.drain = backend.drain().unwrap();
    let entries = backend.entries(&backend.binding).unwrap();
    journal::checkpoint(backend, backend, &owner(1), &entries, &receipt).unwrap();
    receipt
}

fn intent(backend: &Backend<'_>, reference: &HeldReference) {
    let history = journal::load(backend, backend, &backend.binding, &owner(1)).unwrap();
    journal::append(
        backend,
        &backend.binding,
        &owner(1),
        &history.entries,
        Event::ReleaseIntent {
            hold: reference.id.clone(),
            drained: history.digest.unwrap(),
        },
    )
    .unwrap();
}

#[test]
fn no_readers_seam_requires_authorizer_even_with_zero_desired_and_test_sources() {
    let (env, verified, sources) = fixture();
    let mut a = backend(&env.sets, &verified, &sources);
    a.no_readers = None;
    let plan = a.plan().unwrap();
    assert_eq!(plan.inventory.desired, 0);
    assert_eq!(
        a.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Unavailable(AUTHORIZATION))
    );
    assert!(a.drain().is_err(), "desired zero must not authorize drain");
}

#[test]
fn no_readers_seam_rejects_enrollment_before_calling_authorizer() {
    let (env, verified, sources) = fixture();
    let fake = FakeAuthorizer::new(&sources);
    let mut plan = sources.state.lock().unwrap().plan.clone().unwrap();
    let Authority::NoReadersAuthorization(object) = plan.binding.authority else {
        unreachable!()
    };
    plan.binding.authority = Authority::ReaderEnrollment(object);
    let a = Backend::verified(&env.sets, &verified, &plan.binding)
        .unwrap()
        .with_no_readers(fake.clone());
    assert!(matches!(
        a.verify_no_readers_authorization(&sources.authorization, &verified, &plan),
        Err(ClosureError::Invalid(_))
    ));
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn no_readers_seam_projects_k1_target_and_proof_configuration_not_seed_or_plan() {
    let (env, verified, sources) = fixture();
    let plan = sources.state.lock().unwrap().plan.clone().unwrap();
    let Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
        unreachable!()
    };
    let fake = FakeAuthorizer::new(&sources);
    let configuration = "9".repeat(64);
    fake.respond(Ok((expected.clone(), configuration.clone())));
    let a = Backend::verified(&env.sets, &verified, &plan.binding)
        .unwrap()
        .with_no_readers(fake.clone());
    let proof = a
        .verify_no_readers_authorization(&sources.authorization, &verified, &plan)
        .expect("the frozen B-to-K seam must project an authorized proof");
    assert_ne!(verified.binding().target_sha256, expected.sha256);
    assert_ne!(verified.binding().target_sha256, configuration);
    assert_ne!(configuration, plan.inventory.configuration_sha256);
    assert_eq!(proof.target_sha256, verified.binding().target_sha256);
    assert_eq!(proof.configuration_sha256, configuration);
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn no_readers_seam_rechecks_name_sha256_and_etag_on_every_proof() {
    for field in ["name", "sha256", "etag"] {
        let (env, verified, sources) = fixture();
        let plan = sources.state.lock().unwrap().plan.clone().unwrap();
        let Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
            unreachable!()
        };
        let fake = FakeAuthorizer::new(&sources);
        let mut changed = expected.clone();
        match field {
            "name" => changed.name.push_str("-changed"),
            "sha256" => changed.sha256 = "f".repeat(64),
            "etag" => changed.etag.push_str("-changed"),
            _ => unreachable!(),
        }
        fake.respond(Ok((
            expected.clone(),
            plan.inventory.configuration_sha256.clone(),
        )));
        fake.respond(Ok((changed, plan.inventory.configuration_sha256.clone())));
        let a = Backend::verified(&env.sets, &verified, &plan.binding)
            .unwrap()
            .with_no_readers(fake.clone());
        assert!(
            a.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
                .is_ok(),
            "first {field} proof"
        );
        assert!(
            matches!(
                a.verify_no_readers_authorization(&sources.authorization, &verified, &plan),
                Err(ClosureError::Changed(_))
            ),
            "second {field} proof must be checked, never cached"
        );
        assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn no_readers_seam_passes_each_authorizer_error_through_unchanged() {
    for error in [
        ClosureError::Unavailable("C4 pending"),
        ClosureError::Changed("seed changed"),
        ClosureError::Invalid("C4 refused"),
    ] {
        let (env, verified, sources) = fixture();
        let plan = sources.state.lock().unwrap().plan.clone().unwrap();
        let fake = FakeAuthorizer::new(&sources);
        fake.respond(Err(error.clone()));
        let a = Backend::verified(&env.sets, &verified, &plan.binding)
            .unwrap()
            .with_no_readers(fake.clone());
        assert_eq!(
            a.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
                .err(),
            Some(error)
        );
        assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn no_readers_seam_absent_finishes_through_authorizer_without_reader_records() {
    let (env, verified, sources) = fixture();
    let fake = FakeAuthorizer::new(&sources);
    let a = backend(&env.sets, &verified, &sources).with_no_readers(fake.clone());
    let held = start(&a);
    let resolved = held.finish(&a, &a, &env.sets, &verified).unwrap();
    assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    assert!(fake.calls.load(Ordering::SeqCst) > 1);
    let ledger = a.read().unwrap().unwrap().0;
    for digest in ledger.journals {
        let receipt: ReaderReferenceClosureReceipt =
            decode(&a.read_journal(&digest).unwrap()).unwrap();
        assert!(receipt.plan.inventory.old.is_empty());
        assert!(receipt.plan.inventory.successors.is_empty());
        assert!(receipt.serving.is_empty());
        assert!(receipt.drain.settled.is_empty());
        assert!(receipt.drain.outstanding.is_empty());
    }
}

#[test]
fn verified_backend_installs_and_reads_back_resource_owner() {
    let (env, _, bytes) = enrollment::tests::fixture();
    let verified = enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
    let binding = Binding {
        operation: "operation".into(),
        lifecycle_generation: 1,
        epoch: verified.target().epoch,
        writer: verified.target().writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        binding_generation: verified.target().memory_binding_generation,
        authority: Authority::ReaderEnrollment(ObjectRef {
            name: "enrollment.json".into(),
            sha256: "0".repeat(64),
            etag: "etag".into(),
        }),
    };
    let backend = Backend::verified(&env.sets, &verified, &binding)
        .unwrap_or_else(|error| panic!("verified backend must construct: {error:?}"));
    let owner = Owner {
        owner_digest: "a".repeat(64),
        fence: 1,
    };
    backend.take_over(&owner).expect("install resource owner");
    assert_eq!(backend.owner(&binding).unwrap(), owner);
    assert!(backend.entries(&binding).unwrap().is_empty());
    assert!(matches!(backend.plan(), Err(ClosureError::Unavailable(_))));
}

#[test]
fn prepared_restart_keeps_fixed_ids_and_never_adopts_an_unindexed_checkpoint() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let held = start(&a);
    let before = a.read().unwrap().unwrap().0;
    let orphan = encode(held.receipt.as_ref()).unwrap();
    let digest = cloud::sha_hex(&orphan);
    let b = backend(&env.sets, &verified, &sources);
    b.take_over(&owner(2)).unwrap();
    assert!(matches!(
        resumed(&b, &owner(2)).unwrap(),
        Resumed::Prepared(_)
    ));
    let after = b.read().unwrap().unwrap().0;
    assert_eq!(before.holds, after.holds);
    assert_eq!(before.entries, after.entries);
    assert_eq!(before.journals, after.journals);
    assert_eq!(b.read_journal(&digest).unwrap(), orphan);

    let (env, verified, sources) = fixture();
    let c = backend(&env.sets, &verified, &sources);
    c.take_over(&owner(1)).unwrap();
    env.meta
        .put(&c.payload_key(&digest).unwrap(), &orphan, Cond::Create)
        .unwrap();
    assert!(matches!(
        resumed(&c, &owner(1)).unwrap(),
        Resumed::NotStarted
    ));
    assert_eq!(
        c.read_journal(&digest),
        Err(ClosureError::Changed("unadmitted checkpoint"))
    );
}

#[test]
fn drained_and_every_partial_release_resume_with_exact_retained_history() {
    for released in 0..=1 {
        let (env, verified, sources) = fixture();
        let a = backend(&env.sets, &verified, &sources);
        let receipt = drained(&a);
        assert_eq!(receipt.old_holds.len(), 1);
        let drained_digest = journal::load(&a, &a, &a.binding, &owner(1))
            .unwrap()
            .digest
            .unwrap();
        for reference in receipt.old_holds.iter().take(released) {
            intent(&a, reference);
            a.release(reference, &a.binding, &owner(1)).unwrap();
            let entries = a.entries(&a.binding).unwrap();
            journal::append(
                &a,
                &a.binding,
                &owner(1),
                &entries,
                Event::ReleaseSettled {
                    hold: reference.id.clone(),
                    drained: drained_digest.clone(),
                },
            )
            .unwrap();
        }
        let b = backend(&env.sets, &verified, &sources);
        b.take_over(&owner(2)).unwrap();
        let Resumed::Drained(resolved) = resumed(&b, &owner(2)).unwrap() else {
            panic!("must recover Drained");
        };
        assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
        assert!(matches!(
            resumed(&b, &owner(2)).unwrap(),
            Resumed::Closed(_)
        ));
        for reference in &receipt.old_holds {
            assert!(b.held(&reference.id).unwrap().is_none());
        }
        for reference in &receipt.replacement_holds {
            assert_eq!(b.held(&reference.id).unwrap().as_ref(), Some(reference));
        }
        assert_eq!(b.read().unwrap().unwrap().0.holds.len(), 2);
    }
}

#[test]
fn ambiguous_hold_checkpoint_and_release_keep_protections_and_settle_exactly() {
    for fault in [Fault::Before, Fault::After] {
        let (env, verified, sources) = fixture();
        let a = backend(&env.sets, &verified, &sources);
        a.take_over(&owner(1)).unwrap();
        let plan = a.plan().unwrap();
        let reference = &plan.inventory.current[0];
        let reason = format!("lifecycle:{}", a.binding.operation);
        let id = hold_id(&a.binding, "old", reference, &reason).unwrap();
        env.meta.fault(Op::Put, "head.json", fault, 0, 1);
        let outcome = a.hold(&id, reference, &reason);
        if fault == Fault::Before {
            assert!(outcome.is_err());
            assert!(a.held(&id).unwrap().is_none());
        } else {
            assert!(outcome.is_ok());
            assert!(a.held(&id).unwrap().is_some());
        }
        a.hold(&id, reference, &reason).unwrap();
        env.meta.fault(Op::Put, "checkpoints/", fault, 0, 1);
        let outcome = begin(&a, &a, &env.sets, &verified, &a.binding, &owner(1));
        if fault == Fault::Before {
            assert!(outcome.is_err());
            assert!(
                a.read()
                    .unwrap()
                    .unwrap()
                    .0
                    .holds
                    .values()
                    .all(|hold| !hold.released)
            );
        } else {
            assert!(outcome.is_ok());
        }
    }
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let receipt = drained(&a);
    let reference = &receipt.old_holds[0];
    intent(&a, reference);
    env.meta.fault(Op::Put, "head.json", Fault::After, 0, 1);
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, &a.head_key(), move || {
        meta.fault(Op::Get, "head.json", Fault::Before, 0, 1);
    });
    assert!(a.release(reference, &a.binding, &owner(1)).is_err());
    assert!(a.held(&reference.id).unwrap().is_none());
    let b = backend(&env.sets, &verified, &sources);
    b.take_over(&owner(2)).unwrap();
    assert!(matches!(
        resumed(&b, &owner(2)).unwrap(),
        Resumed::Drained(_)
    ));
    for replacement in receipt.replacement_holds {
        assert!(b.held(&replacement.id).unwrap().is_some());
    }
}

#[test]
fn lost_prepared_readback_retains_all_holds_and_retry_adopts_exact_payload() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    a.take_over(&owner(1)).unwrap();
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, "checkpoints/", move || {
        meta.fault(Op::Get, "checkpoints/", Fault::Before, 0, 1);
    });
    assert!(begin(&a, &a, &env.sets, &verified, &a.binding, &owner(1)).is_err());
    let before = a.read().unwrap().unwrap().0;
    assert_eq!(before.holds.len(), 2);
    assert!(before.holds.values().all(|hold| !hold.released));
    assert!(before.entries.is_empty());
    assert!(matches!(
        resumed(&a, &owner(1)).unwrap(),
        Resumed::NotStarted
    ));
    let held = begin(&a, &a, &env.sets, &verified, &a.binding, &owner(1)).unwrap();
    assert_eq!(before.holds, a.read().unwrap().unwrap().0.holds);
    assert_eq!(held.receipt.old_holds.len(), 1);
}

#[test]
fn takeover_rejects_paused_append_hold_and_release_at_store_cas() {
    for effect in ["append", "hold", "release"] {
        let (env, verified, sources) = fixture();
        let a = backend(&env.sets, &verified, &sources);
        let reference = if effect == "hold" {
            a.take_over(&owner(1)).unwrap();
            None
        } else {
            Some(drained(&a).old_holds[0].clone())
        };
        if effect == "release" {
            intent(&a, reference.as_ref().unwrap());
        }
        let plan = a.plan().unwrap();
        let extra = &plan.inventory.replacement[0];
        let reason = format!("lifecycle:{}", a.binding.operation);
        let id = hold_id(&a.binding, "replacement", extra, &reason).unwrap();
        let entries = a.entries(&a.binding).unwrap();
        let entry = Entry {
            schema: INDEX_SCHEMA.into(),
            binding: a.binding.clone(),
            owner: owner(1),
            previous: entries
                .last()
                .map(|entry| cloud::sha_hex(&encode(entry).unwrap())),
            event: Event::ReleaseIntent {
                hold: reference
                    .as_ref()
                    .map(|reference| reference.id.clone())
                    .unwrap_or_default(),
                drained: journal::load(&a, &a, &a.binding, &owner(1))
                    .unwrap()
                    .digest
                    .unwrap_or_default(),
            },
        };
        let before = a.read().unwrap().unwrap().0;
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        // Memory::put invokes this after Backend's final check, before its
        // conditional write. B really replaces the same persisted head.
        env.meta.hook(Op::Put, &a.head_key(), move || {
            ready_tx.send(()).unwrap();
            go_rx.recv_timeout(Duration::from_secs(30)).unwrap();
        });
        std::thread::scope(|scope| {
            let a = &a;
            let reference = &reference;
            let entry = &entry;
            let id = &id;
            let reason = &reason;
            let worker = scope.spawn(move || match effect {
                "append" => a.append(entry),
                "hold" => a.hold(id, extra, reason).map(|_| ()),
                "release" => a.release(reference.as_ref().unwrap(), &a.binding, &owner(1)),
                _ => unreachable!(),
            });
            ready_rx.recv_timeout(Duration::from_secs(30)).unwrap();
            let b = backend(&env.sets, &verified, &sources);
            b.take_over(&owner(2)).unwrap();
            assert_eq!(b.owner(&b.binding).unwrap(), owner(2));
            go_tx.send(()).unwrap();
            assert!(worker.join().unwrap().is_err(), "stale {effect} committed");
            let after = b.read().unwrap().unwrap().0;
            assert_eq!(before.entries, after.entries, "{effect}");
            assert_eq!(before.holds, after.holds, "{effect}");
            assert_eq!(before.journals, after.journals, "{effect}");
            assert!(a.append(entry).is_err(), "later stale effect");
        });
    }
}

#[test]
fn missing_old_hold_or_changed_release_content_never_releases_another_protection() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let receipt = drained(&a);
    let before = a.read().unwrap().unwrap().0;
    let mut forged = receipt.old_holds[0].clone();
    forged.reason.push_str("-forged");
    intent(&a, &receipt.old_holds[0]);
    assert!(a.release(&forged, &a.binding, &owner(1)).is_err());
    assert!(
        a.release(&receipt.replacement_holds[0], &a.binding, &owner(1))
            .is_err()
    );
    assert_eq!(a.read().unwrap().unwrap().0.holds, before.holds);

    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let receipt = drained(&a);
    let (mut ledger, etag) = a.read().unwrap().unwrap();
    ledger.holds.remove(&receipt.old_holds[0].id);
    a.commit(&ledger, Some(&etag)).unwrap();
    assert!(matches!(
        resumed(&a, &owner(1)),
        Err(ClosureError::Changed("unexplained old hold"))
    ));
    assert!(a.held(&receipt.replacement_holds[0].id).unwrap().is_some());
}

#[test]
fn live_authority_roster_route_drain_and_archive_changes_stop_replay() {
    for source in [
        "roster",
        "route",
        "authority",
        "manifest",
        "segment",
        "authorization",
    ] {
        let (env, verified, sources) = fixture();
        let a = backend(&env.sets, &verified, &sources);
        let held = start(&a);
        let before = a.read().unwrap().unwrap().0.holds;
        match source {
            "roster" => {
                sources.state.lock().unwrap().plan = Err(ClosureError::Unavailable("roster"))
            }
            "route" => sources.state.lock().unwrap().route = Err(ClosureError::Unavailable("E4")),
            "authorization" => sources.state.lock().unwrap().authorized = false,
            "authority" => env.meta.delete("vlite/prod/authority.json").unwrap(),
            "manifest" => env
                .data
                .delete(&held.receipt.plan.inventory.current[0].manifest.name)
                .unwrap(),
            "segment" => env
                .data
                .delete(&held.receipt.plan.inventory.replacement[0].segments[0].name)
                .unwrap(),
            _ => unreachable!(),
        }
        assert!(
            held.finish(&a, &a, &env.sets, &verified).is_err(),
            "{source}"
        );
        if source != "authority" {
            assert_eq!(a.read().unwrap().unwrap().0.holds, before, "{source}");
        }
    }
}

#[test]
fn absent_verification_is_unavailable_without_authorizer_and_reader_sources_refuse() {
    let (env, verified, sources) = fixture();
    let plan = sources.state.lock().unwrap().plan.clone().unwrap();
    let a = Backend::verified(&env.sets, &verified, &plan.binding).unwrap();
    assert_eq!(
        a.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Unavailable(AUTHORIZATION))
    );
    assert!(matches!(a.plan(), Err(ClosureError::Changed(_))));
    assert!(a.drain().is_err());
    assert!(a.serving("reader").is_err());

    let a = backend(&env.sets, &verified, &sources);
    sources.state.lock().unwrap().plan = Err(ClosureError::Unavailable("roster"));
    assert!(a.plan().is_err(), "an unavailable roster must refuse");
    let (_, _, enrolled) = super::super::tests::fixture();
    let mut plan = enrolled.plan.borrow().clone();
    plan.inventory.old[0].slot = Root {
        volume: "C:\\reader".into(),
        ancestors: vec![],
    };
    assert!(
        validate_plan(&plan).is_err(),
        "a pathname without resolved directory identities is not a reader root"
    );
}

#[test]
fn raw_pins_are_read_completely_and_unrelated_pins_are_never_deleted() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let held = start(&a);
    let name = "vlite/prod/reader-pins/unrelated/raw.json";
    env.meta.put(name, b"malformed pin", Cond::Create).unwrap();
    let original = env.meta.get(name, MAX_BYTES as u64).unwrap().bytes;
    assert_eq!(a.pin_names().unwrap(), vec![name]);
    assert!(raw_pins(&a, &env.sets).is_err());
    env.meta.fault(Op::Get, name, Fault::Before, 0, 1);
    assert!(raw_pins(&a, &env.sets).is_err());
    env.meta
        .fault(Op::List, "reader-pins/", Fault::Before, 0, 1);
    assert!(a.pin_names().is_err());
    assert!(held.finish(&a, &a, &env.sets, &verified).is_err());
    assert_eq!(
        env.meta.get(name, MAX_BYTES as u64).unwrap().bytes,
        original
    );
    let meta = env.meta.clone();
    env.meta.hook(Op::Get, name, move || {
        meta.delete(name).unwrap();
    });
    assert!(raw_pins(&a, &env.sets).is_err(), "listed pin disappeared");
    for n in 0..257 {
        let pin = cloud::Pin {
            id: format!("pin-{n:04}"),
            reason: "reader:unrelated".into(),
            created_unix_ms: 10,
            kind: cloud::PinKind::Operation,
        };
        let name = format!("vlite/prod/reader-pins/unrelated/{}.json", pin.id);
        env.meta
            .put(&name, &encode(&pin).unwrap(), Cond::Create)
            .unwrap();
    }
    assert_eq!(raw_pins(&a, &env.sets).unwrap().len(), 257);
    env.meta
        .fault(Op::List, "reader-pins/", Fault::Before, 1, 1);
    assert!(a.pin_names().is_err(), "a second-page error is not empty");
    assert_eq!(a.pin_names().unwrap().len(), 257);
}

#[test]
fn route_generation_supersession_preserves_authority_closures_and_hold_ids() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let held = start(&a);
    let before = a.read().unwrap().unwrap().0.holds;
    let authority = a.binding.authority.clone();
    assert!(matches!(
        backend(&env.sets, &verified, &sources).superseding().plan(),
        Err(ClosureError::Changed("superseding route generation"))
    ));
    let mut state = sources.state.lock().unwrap();
    let plan = state.plan.as_mut().unwrap();
    plan.route.generation += 1;
    state.route = Ok(plan.route.clone());
    state.generation = Ok(8);
    drop(state);
    let superseding = backend(&env.sets, &verified, &sources).superseding();
    superseding.take_over(&owner(1)).unwrap();
    let held = held
        .supersede(&superseding, &superseding, &env.sets, &verified)
        .unwrap();
    assert!(held.superseded().is_some());
    assert_eq!(a.read().unwrap().unwrap().0.holds, before);
    let resolved = held.finish(&a, &a, &env.sets, &verified).unwrap();
    assert_eq!(resolved.route().generation, 9);
    assert_eq!(a.binding.authority, authority);
}

#[test]
fn absent_plan_uses_checkpoint_a_and_fresh_roster_target_and_live_route() {
    {
        let (env, verified, sources) = fixture();
        let grant = GrantAuthorizer::new(&sources, &verified, env.meta.clone());
        let a = backend(&env.sets, &verified, &sources).with_no_readers(grant);
        let held = start(&a);
        check_sources(&a, &env.sets, &verified, &held.receipt).unwrap();
        a.drain().unwrap();
        held.finish(&a, &a, &env.sets, &verified).unwrap();
    }
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let expected = sources.state.lock().unwrap().plan.clone().unwrap();
    assert_eq!(a.plan().unwrap(), expected);
    let held = start(&a);
    sources.state.lock().unwrap().generation = Ok(99);
    assert_eq!(a.plan().unwrap(), expected, "checkpoint A is immutable");
    check_sources(&a, &env.sets, &verified, &held.receipt).unwrap();
    let b = backend(&env.sets, &verified, &sources);
    b.take_over(&owner(1)).unwrap();
    assert!(matches!(resumed(&b, &owner(1)), Ok(Resumed::Prepared(_))));
    let mut state = sources.state.lock().unwrap();
    state.plan.as_mut().unwrap().inventory.revision = "1".repeat(64);
    state.plan.as_mut().unwrap().inventory.configuration_sha256 = "2".repeat(64);
    state.target.as_mut().unwrap().audience.push_str("-new");
    state.route.as_mut().unwrap().sha256 = "3".repeat(64);
    drop(state);
    let changed = a.plan().unwrap();
    assert_eq!(changed.inventory.revision, "1".repeat(64));
    assert_eq!(changed.inventory.configuration_sha256, "2".repeat(64));
    assert_ne!(changed.route.sha256, expected.route.sha256);
    assert_ne!(changed.route.sha256, a.route().unwrap().sha256);
    assert_eq!(a.route().unwrap().sha256, "3".repeat(64));
    assert_eq!(
        changed.route.binding_generation,
        a.binding.binding_generation
    );
    assert_ne!(changed.route.binding_generation, changed.route.generation);
    assert_ne!(
        changed.route.binding_generation,
        a.binding.lifecycle_generation
    );
    assert_eq!(changed.inventory.current.len(), 1);
    assert_eq!(changed.inventory.replacement.len(), 1);
    assert_eq!(
        changed.inventory.current[0].head,
        expected.inventory.current[0].head
    );
    assert_eq!(
        changed.inventory.replacement[0].head,
        expected.inventory.replacement[0].head
    );
}

#[test]
fn absent_inputs_fail_closed_without_startup_and_pass_each_error_through() {
    for error in [
        ClosureError::Unavailable("input unreadable"),
        ClosureError::Changed("input changed"),
        ClosureError::Invalid("input invalid"),
    ] {
        for input in ["roster", "target", "generation", "live"] {
            let (env, verified, sources) = fixture();
            let mut a = backend(&env.sets, &verified, &sources);
            a.startup = None;
            assert!(matches!(a.plan(), Err(ClosureError::Changed(_))));
            a.startup = Some(startup(&verified));
            let mut state = sources.state.lock().unwrap();
            match input {
                "roster" => state.plan = Err(error.clone()),
                "target" => state.target = Err(error.clone()),
                "generation" => state.generation = Err(error.clone()),
                "live" => state.route = Err(error.clone()),
                _ => unreachable!(),
            }
            drop(state);
            assert_eq!(
                if input == "live" {
                    a.route().err()
                } else {
                    a.plan().err()
                },
                Some(error.clone()),
                "{input}"
            );
        }
    }
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    sources.state.lock().unwrap().generation = Ok(u64::MAX);
    assert!(a.plan().is_err(), "A must not wrap");
}

#[test]
fn reader_enrollment_never_uses_absent_inputs_closures_or_ledger_holds() {
    let (env, verified, sources) = fixture();
    let mut a = backend(&env.sets, &verified, &sources);
    let plan = sources.state.lock().unwrap().plan.clone().unwrap();
    let Authority::NoReadersAuthorization(object) = a.binding.authority else {
        unreachable!()
    };
    a.binding.authority = Authority::ReaderEnrollment(object);
    sources.state.lock().unwrap().plan = Err(ClosureError::Invalid("must not read"));
    assert_eq!(a.plan().err(), Some(ClosureError::Unavailable(SOURCES)));
    assert_eq!(
        a.closure(&plan.inventory.replacement[0].head).err(),
        Some(ClosureError::Unavailable(
            "complete archive object references"
        ))
    );
    assert!(matches!(a.route(), Err(ClosureError::Unavailable(_))));
    assert_eq!(
        a.hold("id", &plan.inventory.current[0], "reason").err(),
        Some(ClosureError::Unavailable(SOURCES))
    );
}

struct Pages {
    inner: Arc<Memory>,
    calls: AtomicUsize,
    mode: &'static str,
    reads: Mutex<Vec<(String, u64)>>,
}

impl ObjectStore for Pages {
    fn get(&self, name: &str, max: u64) -> std::result::Result<cloud::Blob, StoreError> {
        self.reads.lock().unwrap().push((name.into(), max));
        self.inner.get(name, max)
    }
    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> std::result::Result<u64, StoreError> {
        self.inner.download(name, out, max)
    }
    fn put(
        &self,
        name: &str,
        bytes: &[u8],
        cond: Cond<'_>,
    ) -> std::result::Result<String, StoreError> {
        self.inner.put(name, bytes, cond)
    }
    fn put_file(
        &self,
        name: &str,
        path: &std::path::Path,
        cond: Cond<'_>,
    ) -> std::result::Result<String, StoreError> {
        self.inner.put_file(name, path, cond)
    }
    fn delete(&self, name: &str) -> std::result::Result<(), StoreError> {
        self.inner.delete(name)
    }
    fn list(&self, prefix: &str) -> std::result::Result<Vec<String>, StoreError> {
        self.inner.list(prefix)
    }
    fn list_page(
        &self,
        prefix: &str,
        marker: Option<&str>,
        _count: usize,
    ) -> std::result::Result<cloud::ObjectPage, StoreError> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(match self.mode {
            "empty" if n == 0 => cloud::ObjectPage {
                names: vec![],
                next_marker: Some("opaque".into()),
            },
            "empty" => {
                assert_eq!(marker, Some("opaque"));
                cloud::ObjectPage {
                    names: vec![format!("{prefix}set/pin.json")],
                    next_marker: None,
                }
            }
            "cycle" => cloud::ObjectPage {
                names: vec![],
                next_marker: Some(format!("marker-{}", n % 2)),
            },
            "budget" => {
                assert!(n < 1025, "unbounded page enumeration");
                cloud::ObjectPage {
                    names: vec![],
                    next_marker: Some(format!("marker-{n}")),
                }
            }
            _ => unreachable!(),
        })
    }
}

#[test]
fn pin_paging_accepts_empty_continuations_but_bounds_cycles_and_page_count() {
    for mode in ["empty", "cycle", "budget"] {
        let (env, verified, sources) = fixture();
        let mut a = backend(&env.sets, &verified, &sources);
        let pages = Arc::new(Pages {
            inner: env.meta.clone(),
            calls: AtomicUsize::new(0),
            mode,
            reads: Mutex::new(vec![]),
        });
        a.store = pages.clone();
        let result = a.pin_names();
        match mode {
            "empty" => {
                assert_eq!(result.unwrap(), vec!["vlite/prod/reader-pins/set/pin.json"]);
                assert_eq!(pages.calls.load(Ordering::SeqCst), 2);
            }
            "cycle" => {
                assert_eq!(
                    result.err(),
                    Some(ClosureError::Invalid("raw pin continuation"))
                );
                assert_eq!(pages.calls.load(Ordering::SeqCst), 3);
            }
            "budget" => {
                assert_eq!(
                    result.err(),
                    Some(ClosureError::Unavailable("raw pin page budget"))
                );
                assert_eq!(pages.calls.load(Ordering::SeqCst), 1024);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn enumerated_archive_objects_restore_completely_and_retain_conservative_earlier_bundles() {
    let (env, authority, claim) = crate::server::cloud_recovery::tests::setup_ha();
    crate::server::cloud_recovery::tests::checkpoint_ha(&env, &authority, &claim, 5..=6);
    crate::server::cloud_recovery::tests::checkpoint_ha(&env, &authority, &claim, 7..=8);
    let head = authority.read().unwrap().record.head.unwrap();
    let objects = env.sets.ha_head_objects(&head).unwrap();
    let expected = archive_reference(&env.sets, &env.data, &head).unwrap();
    let mut names = expected
        .segments
        .iter()
        .map(|o| o.name.clone())
        .collect::<BTreeSet<_>>();
    names.insert(expected.manifest.name);
    names.insert(expected.index.unwrap().name);
    assert_eq!(
        objects
            .iter()
            .map(|o| o.name.clone())
            .collect::<BTreeSet<_>>(),
        names
    );
    assert!(objects.windows(2).all(|pair| pair[0].name < pair[1].name));
    let archive = env.sets.open_archive_ha_at(&head).unwrap();
    for checkpoint in archive.checkpoints() {
        assert!(
            objects
                .iter()
                .any(|o| o.sha256 == checkpoint.checkpoint.bundle_sha256)
        );
    }
    let pin = env
        .sets
        .pin(
            &head.set_id,
            "closure-completeness",
            cloud::PinKind::Operation,
            10,
        )
        .unwrap();
    let restore = |omitted: Option<&str>| {
        let data = Arc::new(Memory::default());
        for object in &objects {
            if omitted != Some(object.name.as_str()) {
                data.set_raw(&object.name, &env.data.raw(&object.name).unwrap());
            }
        }
        let sets = cloud::fake::reader_view(&env.meta, &data, "vlite/prod/");
        sets.open_archive_ha_at(&head)?;
        let dir = tempfile::tempdir().unwrap();
        let fetched = sets.fetch(&head.set_id, &pin.id, dir.path())?;
        let replayed = sets.restore_ha_head(&fetched, dir.path(), &head)?.unwrap();
        assert_eq!(replayed.checkpoint.sequence, head.sequence);
        assert_eq!(
            std::fs::read(&fetched.database).unwrap(),
            std::fs::read(env.dir.path().join("source.vlite")).unwrap(),
            "restore must reproduce the source database exactly",
        );
        Ok::<(), crate::server::ApiError>(())
    };
    restore(None).unwrap();
    let mut unneeded = BTreeSet::new();
    for object in &objects {
        if restore(Some(&object.name)).is_ok() {
            unneeded.insert(object.sha256.clone());
        }
        let original = env.data.raw(&object.name).unwrap();
        env.data.remove(&object.name);
        assert!(
            env.sets.ha_head_objects(&head).is_err(),
            "closure must retain {}",
            object.name
        );
        env.data.set_raw(&object.name, &original);
    }
    assert_eq!(
        unneeded,
        archive.checkpoints()[..archive.checkpoints().len() - 1]
            .iter()
            .map(|checkpoint| checkpoint.checkpoint.bundle_sha256.clone())
            .collect(),
        "only non-final checkpoint bundles are conservative extras for restore at H",
    );
}

#[test]
fn archive_object_digests_and_etag_read_bound_are_enforced() {
    let (env, verified, sources) = fixture();
    let a = backend(&env.sets, &verified, &sources);
    let head = &a.plan().unwrap().inventory.replacement[0].head;
    let objects = env.sets.ha_head_objects(head).unwrap();
    for object in &objects {
        let original = env.data.raw(&object.name).unwrap();
        env.data.set_raw(&object.name, b"wrong bytes");
        assert!(env.sets.ha_head_objects(head).is_err(), "{}", object.name);
        assert!(a.closure(head).is_err(), "{}", object.name);
        env.data.set_raw(&object.name, &original);
    }
    let database = &a.plan().unwrap().inventory.replacement[0].segments[0].name;
    env.data.set_raw(database, &vec![0; (64 << 20) + 1]);
    let error = env.sets.ha_head_objects(head).err().unwrap();
    assert_eq!(
        error.code, "ha_head_objects_unavailable",
        "oversize must refuse at the read bound, before digest validation"
    );
    assert!(matches!(a.closure(head), Err(ClosureError::Unavailable(_))));
}

#[test]
fn absent_run_reads_each_archive_payload_37_times_and_every_get_is_bounded() {
    let (env, verified, sources) = fixture();
    let data = Arc::new(Pages {
        inner: env.data.clone(),
        calls: AtomicUsize::new(0),
        mode: "reads",
        reads: Mutex::new(vec![]),
    });
    let sets = cloud::Sets::new(env.meta.clone(), data.clone(), false, "vlite/prod/".into());
    let a = backend(&sets, &verified, &sources);
    data.reads.lock().unwrap().clear();
    let held = start(&a);
    held.finish(&a, &a, &sets, &verified).unwrap();
    let plan = sources.state.lock().unwrap().plan.clone().unwrap();
    let reads = data.reads.lock().unwrap();
    for closure in plan
        .inventory
        .current
        .iter()
        .chain(&plan.inventory.replacement)
    {
        for object in &closure.segments {
            assert_eq!(
                reads
                    .iter()
                    .filter(|(name, _)| name == &object.name)
                    .count(),
                37,
                "each object is read once per closure() call for its head"
            );
        }
    }
    assert!(reads.iter().all(|(_, max)| *max > 0 && *max <= 64 << 20));
    assert!(reads.iter().any(|(_, max)| *max == 64 << 20));
    let total: usize = reads
        .iter()
        .map(|(name, _)| env.data.raw(name).unwrap().len())
        .sum();
    eprintln!(
        "ABSENT begin+finish: {} data GETs, {total} data bytes (including K1 metadata)",
        reads.len()
    );
}

struct GrantAuthorizer {
    inner: Arc<FakeAuthorizer>,
    store: Arc<Memory>,
    invocation: Mutex<(String, Vec<u8>)>,
    packet_stage: Vec<u8>,
    now_ms: std::sync::atomic::AtomicU64,
}

impl GrantAuthorizer {
    fn new(sources: &Sources, verified: &VerifiedEnrollment, store: Arc<Memory>) -> Arc<Self> {
        let inner = FakeAuthorizer::new(sources);
        let plan = sources.state.lock().unwrap().plan.clone().unwrap();
        let proof = inner
            .authorize(&sources.authorization, verified, &plan)
            .unwrap();
        let stage = serde_json::to_vec(proof.c4().stage()).unwrap();
        Arc::new(Self {
            inner,
            store,
            invocation: Mutex::new(("invocation-1".into(), stage.clone())),
            packet_stage: stage,
            now_ms: std::sync::atomic::AtomicU64::new(1_000_000),
        })
    }
}

impl NoReadersAuthorizer for GrantAuthorizer {
    fn authorize(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<VerifiedNoReaders> {
        const OBSERVED_MS: u64 = 1_000_000;
        const MAX_AGE_MS: u64 = 300_000;
        const SKEW_MS: u64 = 30_000;
        let now = self.now_ms.load(Ordering::SeqCst);
        if now.saturating_add(SKEW_MS) < OBSERVED_MS || now > OBSERVED_MS + MAX_AGE_MS + SKEW_MS {
            return Err(ClosureError::Changed("C4 freshness"));
        }
        let invocation = self.invocation.lock().unwrap();
        if invocation.1 != self.packet_stage {
            return Err(ClosureError::Invalid("C4 stage"));
        }
        let record = serde_json::to_vec(&*invocation).unwrap();
        let name = "test-c4/single-packet-use.json";
        match self.store.put(name, &record, Cond::Create) {
            Ok(_) | Err(StoreError::Conflict) => {}
            Err(_) => return Err(ClosureError::Unavailable("C4 use journal")),
        }
        let readback = self
            .store
            .get(name, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("C4 use readback"))?;
        if readback.bytes != record {
            return Err(ClosureError::Invalid("C4 single use"));
        }
        self.inner.authorize(bytes, verified, plan)
    }
}

#[test]
fn one_grant_adopts_repeated_authorizations_and_restart_but_never_another_grant_or_stale_packet() {
    let (env, verified, sources) = fixture();
    let grant = GrantAuthorizer::new(&sources, &verified, env.meta.clone());
    let a = backend(&env.sets, &verified, &sources).with_no_readers(grant.clone());
    let held = start(&a);
    check_sources(&a, &env.sets, &verified, &held.receipt).unwrap();
    a.drain().unwrap();
    let journal = env.meta.raw("test-c4/single-packet-use.json").unwrap();
    drop(held);
    let restarted = GrantAuthorizer::new(&sources, &verified, env.meta.clone());
    let b = backend(&env.sets, &verified, &sources).with_no_readers(restarted.clone());
    b.take_over(&owner(1)).unwrap();
    let Resumed::Prepared(held) = resumed(&b, &owner(1)).unwrap() else {
        panic!("Prepared restart")
    };
    let resolved = held.finish(&b, &b, &env.sets, &verified).unwrap();
    assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    assert_eq!(
        env.meta.raw("test-c4/single-packet-use.json").unwrap(),
        journal
    );
    let plan = b.plan().unwrap();
    restarted.now_ms.store(1_330_001, Ordering::SeqCst);
    assert_eq!(
        b.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Changed("C4 freshness"))
    );
    restarted.now_ms.store(969_999, Ordering::SeqCst);
    assert_eq!(
        b.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Changed("C4 freshness"))
    );
    restarted.now_ms.store(1_000_000, Ordering::SeqCst);
    restarted.invocation.lock().unwrap().0 = "invocation-2".into();
    assert_eq!(
        b.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Invalid("C4 single use"))
    );
    {
        let mut invocation = restarted.invocation.lock().unwrap();
        let mut stage: C4Stage = serde_json::from_slice(&invocation.1).unwrap();
        let C4Stage::SuffixLive(ref mut live) = stage else {
            unreachable!()
        };
        live.attempt_id = "second-grant".into();
        live.fence += 1;
        invocation.1 = serde_json::to_vec(&stage).unwrap();
    }
    assert_eq!(
        b.verify_no_readers_authorization(&sources.authorization, &verified, &plan)
            .err(),
        Some(ClosureError::Invalid("C4 stage"))
    );
    assert_eq!(
        env.meta.raw("test-c4/single-packet-use.json").unwrap(),
        journal
    );
    let c = backend(&env.sets, &verified, &sources).with_no_readers(restarted);
    c.take_over(&owner(2)).unwrap();
    let holds = c.read().unwrap().unwrap().0.holds;
    assert!(matches!(
        resumed(&c, &owner(2)),
        Err(ClosureError::Invalid("C4 stage"))
    ));
    assert_eq!(c.read().unwrap().unwrap().0.holds, holds);
}
