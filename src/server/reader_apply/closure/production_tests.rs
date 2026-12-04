use super::*;
use crate::server::reader_apply::enrollment::{self, Expect};
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, TaggedDigest,
    },
    tenant_provisioning::{
        no_reader_sources::{C4Stage, SuffixLiveStage, VerifiedCampaignC4},
        no_readers_seam::{NoReadersAuthorizer, VerifiedNoReaders},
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
}

// Test-only closed inventory and route sources, not a WP-B1/C4 producer.
pub(super) struct Sources {
    state: Arc<Mutex<State>>,
    data: Arc<Memory>,
    authorization: Vec<u8>,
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

impl Sources {
    pub(super) fn plan(&self, binding: &Binding) -> Result<Plan> {
        let plan = self.state.lock().unwrap().plan.clone()?;
        if &plan.binding != binding {
            return Err(ClosureError::Changed("source binding"));
        }
        validate_plan(&plan)?;
        if !matches!(binding.authority, Authority::NoReadersAuthorization(_))
            || !plan.inventory.writer_roots.is_empty()
        {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        kind(binding, &plan.inventory, &[])?;
        Ok(plan)
    }

    pub(super) fn route(&self) -> Result<Route> {
        self.state.lock().unwrap().route.clone()
    }

    pub(super) fn closure(&self, sets: &cloud::Sets, head: &HeadRef) -> Result<ReferenceClosure> {
        let plan = self.state.lock().unwrap().plan.clone()?;
        let reference = plan
            .inventory
            .current
            .iter()
            .chain(&plan.inventory.replacement)
            .find(|reference| &reference.head == head)
            .ok_or(ClosureError::Unavailable("archive member"))?;
        let actual = archive_reference(sets, &self.data, head)?;
        if &actual != reference {
            return Err(ClosureError::Changed("archive object references"));
        }
        Ok(actual)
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
            .get(&name, u64::MAX)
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
            current: vec![base, head.clone()],
            replacement: vec![head],
            inflight: vec![],
            restores: vec![],
            writer_roots: vec![],
        },
        route: Route {
            generation: 8,
            sha256: "e".repeat(64),
            readers: vec![],
            binding_generation: target.memory_binding_generation,
        },
    };
    let sources = Sources {
        state: Arc::new(Mutex::new(State {
            route: Ok(plan.route.clone()),
            plan: Ok(plan),
            authorized: true,
        })),
        data: env.data.clone(),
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
    let mut backend = Backend::verified(sets, verified, &binding)
        .unwrap()
        .with_no_readers(FakeAuthorizer::new(sources));
    backend.sources = Some(sources);
    backend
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
    for released in 0..=2 {
        let (env, verified, sources) = fixture();
        let a = backend(&env.sets, &verified, &sources);
        let receipt = drained(&a);
        assert_eq!(receipt.old_holds.len(), 2);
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
        assert_eq!(b.read().unwrap().unwrap().0.holds.len(), 3);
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
    assert_eq!(before.holds.len(), 3);
    assert!(before.holds.values().all(|hold| !hold.released));
    assert!(before.entries.is_empty());
    assert!(matches!(
        resumed(&a, &owner(1)).unwrap(),
        Resumed::NotStarted
    ));
    let held = begin(&a, &a, &env.sets, &verified, &a.binding, &owner(1)).unwrap();
    assert_eq!(before.holds, a.read().unwrap().unwrap().0.holds);
    assert_eq!(held.receipt.old_holds.len(), 2);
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

    let (mut ledger, etag) = a.read().unwrap().unwrap();
    ledger.holds.remove(&receipt.old_holds[1].id);
    a.commit(&ledger, Some(&etag)).unwrap();
    assert!(matches!(
        resumed(&a, &owner(1)),
        Err(ClosureError::Changed("unexplained old hold"))
    ));
    assert!(a.held(&receipt.old_holds[0].id).unwrap().is_some());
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
    assert!(matches!(a.plan(), Err(ClosureError::Unavailable(_))));
    assert!(a.drain().is_err());
    assert!(a.serving("reader").is_err());

    let a = backend(&env.sets, &verified, &sources);
    let mut state = sources.state.lock().unwrap();
    let plan = state.plan.as_mut().unwrap();
    plan.inventory.writer_roots.push(Root {
        volume: "C:".into(),
        ancestors: vec!["C:\\reader".into()],
    });
    drop(state);
    assert!(
        a.plan().is_err(),
        "a pathname is not a handle-resolved root"
    );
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
    let mut state = sources.state.lock().unwrap();
    let plan = state.plan.as_mut().unwrap();
    plan.route.generation += 1;
    plan.route.sha256 = "f".repeat(64);
    state.route = Ok(plan.route.clone());
    drop(state);
    let held = held.supersede(&a, &a, &env.sets, &verified).unwrap();
    assert!(held.superseded().is_some());
    assert_eq!(a.read().unwrap().unwrap().0.holds, before);
    let resolved = held.finish(&a, &a, &env.sets, &verified).unwrap();
    assert_eq!(resolved.route().generation, 9);
    assert_eq!(a.binding.authority, authority);
}
