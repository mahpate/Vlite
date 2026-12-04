use super::*;
use crate::server::reader_apply::enrollment::{self, Expect};
use std::{cell::RefCell, collections::BTreeMap};

type PinObjects = BTreeMap<String, Result<(Vec<u8>, String)>>;

pub(super) struct Fake {
    pub(super) owner: RefCell<Owner>,
    pub(super) entries: RefCell<Vec<Entry>>,
    fail_append: RefCell<bool>,
    lose_append_ack: RefCell<bool>,
    fail_release_after: RefCell<Option<usize>>,
    lose_release_ack: RefCell<bool>,
    fail_held_once: RefCell<bool>,
    pub(super) plan: RefCell<Plan>,
    enrollment: RefCell<Vec<u8>>,
    pub(super) pins: RefCell<PinObjects>,
    closures: RefCell<Vec<ReferenceClosure>>,
    pub(super) held: RefCell<BTreeMap<String, HeldReference>>,
    serving: RefCell<Vec<Serving>>,
    pub(super) route: RefCell<Route>,
    pub(super) drain: RefCell<DrainProof>,
    pub(super) journal: RefCell<BTreeMap<String, Vec<u8>>>,
    pub(super) events: RefCell<Vec<String>>,
    fail_route: RefCell<bool>,
    fail_drain: RefCell<bool>,
}

impl ClosurePort for Fake {
    fn plan(&self) -> Result<Plan> {
        Ok(self.plan.borrow().clone())
    }
    fn enrollment(&self, _: &str) -> Result<(Vec<u8>, String)> {
        Ok((self.enrollment.borrow().clone(), "enrollment-etag".into()))
    }
    fn pin_names(&self) -> Result<Vec<String>> {
        Ok(self.pins.borrow().keys().cloned().collect())
    }
    fn pin_object(&self, name: &str) -> Result<(Vec<u8>, String)> {
        self.pins.borrow()[name].clone()
    }
    fn closure(&self, head: &HeadRef) -> Result<ReferenceClosure> {
        self.closures
            .borrow()
            .iter()
            .find(|c| &c.head == head)
            .cloned()
            .ok_or(ClosureError::Unavailable("archive"))
    }
    fn hold(&self, id: &str, closure: &ReferenceClosure, reason: &str) -> Result<HeldReference> {
        let held = HeldReference {
            id: id.into(),
            reason: reason.into(),
            closure: closure.clone(),
        };
        if let Some(prior) = self.held.borrow().get(id) {
            return if prior == &held {
                Ok(prior.clone())
            } else {
                Err(ClosureError::Changed("hold content"))
            };
        }
        self.events.borrow_mut().push(format!("pin:{}", held.id));
        self.held.borrow_mut().insert(held.id.clone(), held.clone());
        Ok(held)
    }
    fn held(&self, id: &str) -> Result<Option<HeldReference>> {
        if self.fail_held_once.replace(false) {
            return Err(ClosureError::Unavailable("hold readback"));
        }
        Ok(self.held.borrow().get(id).cloned())
    }
    fn release(&self, reference: &HeldReference, binding: &Binding, owner: &Owner) -> Result<()> {
        if self.owner(binding)? != *owner {
            return Err(ClosureError::Changed("stale release fence"));
        }
        let releases = self
            .events
            .borrow()
            .iter()
            .filter(|e| e.starts_with("release:"))
            .count();
        if self
            .fail_release_after
            .borrow()
            .is_some_and(|n| releases >= n)
        {
            return Err(ClosureError::Unavailable("release"));
        }
        let events = self.events.borrow();
        assert!(events.iter().any(|e| e == "route-readback"));
        assert!(events.iter().any(|e| e == "drained"));
        drop(events);
        assert_eq!(
            self.held.borrow_mut().remove(&reference.id),
            Some(reference.clone())
        );
        self.events
            .borrow_mut()
            .push(format!("release:{}", reference.id));
        if *self.lose_release_ack.borrow() && releases == 2 {
            *self.fail_held_once.borrow_mut() = true;
            return Err(ClosureError::Unavailable("release acknowledgement"));
        }
        Ok(())
    }
    fn serving(&self, reader: &str) -> Result<Serving> {
        self.events.borrow_mut().push(format!("serving:{reader}"));
        self.serving
            .borrow()
            .iter()
            .find(|s| s.reader == reader)
            .cloned()
            .ok_or(ClosureError::Unavailable("reader"))
    }
    fn route(&self) -> Result<Route> {
        if *self.fail_route.borrow() {
            return Err(ClosureError::Unavailable("route"));
        }
        self.events.borrow_mut().push("route-readback".into());
        Ok(self.route.borrow().clone())
    }
    fn drain(&self) -> Result<DrainProof> {
        if *self.fail_drain.borrow() {
            return Err(ClosureError::Unavailable("drain"));
        }
        assert!(self.events.borrow().iter().any(|e| e == "route-readback"));
        if matches!(
            self.plan.borrow().binding.authority,
            Authority::ReaderEnrollment(_)
        ) {
            assert!(
                self.held
                    .borrow()
                    .values()
                    .any(|h| h.closure.head.epoch == 1)
            );
        } else {
            assert!(self.held.borrow().is_empty());
        }
        self.events.borrow_mut().push("drained".into());
        self.read_drain()
    }
    fn read_drain(&self) -> Result<DrainProof> {
        Ok(self.drain.borrow().clone())
    }
    fn journal(&self, digest: &str, bytes: &[u8]) -> Result<()> {
        let mut journal = self.journal.borrow_mut();
        if let Some(prior) = journal.get(digest) {
            assert_eq!(prior, bytes);
        }
        journal.insert(digest.into(), bytes.to_vec());
        Ok(())
    }
    fn read_journal(&self, digest: &str) -> Result<Vec<u8>> {
        self.journal
            .borrow()
            .get(digest)
            .cloned()
            .ok_or(ClosureError::Unavailable("journal"))
    }
}

fn object(name: &str, digest: &str) -> ObjectRef {
    ObjectRef {
        name: name.into(),
        sha256: digest.into(),
        etag: format!("etag-{name}"),
    }
}

fn root(name: &str) -> Root {
    Root {
        volume: "volume-lifetime".into(),
        ancestors: vec!["root".into(), name.into()],
    }
}

fn closure(head: HeadRef) -> ReferenceClosure {
    ReferenceClosure {
        manifest: object(
            &format!("sets/{}/manifest", head.set_id),
            &head.manifest_sha256,
        ),
        segments: vec![
            object(&format!("sets/{}/database", head.set_id), &"d".repeat(64)),
            object(&format!("sets/{}/segment", head.set_id), &"a".repeat(64)),
        ],
        index: head.index_sha256.as_ref().map(|d| object("index", d)),
        head,
    }
}

pub(super) fn fixture() -> (
    crate::server::cloud_recovery::tests::Env,
    VerifiedEnrollment,
    Fake,
) {
    let (env, _, bytes) = enrollment::tests::fixture();
    let verified = enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
    let target = verified.target();
    let head = env
        .sets
        .read_authority()
        .unwrap()
        .unwrap()
        .record
        .head
        .unwrap();
    let anchor = HeadRef {
        epoch: target.selected_head.epoch,
        set_id: target.selected_head.set_id.clone(),
        manifest_sha256: target.selected_head.manifest_sha256.clone(),
        index_sha256: target.selected_head.index_sha256.clone(),
        sequence: target.selected_head.sequence,
        chain_sha256: target.selected_head.chain_sha256.clone(),
    };
    let old = env
        .sets
        .read_authority()
        .unwrap()
        .unwrap()
        .record
        .base
        .unwrap();
    let pin_name = format!("vlite/prod/reader-pins/{}/pin-old.json", old.set_id);
    let current = vec![closure(old.clone())];
    let mut replacement = vec![closure(anchor)];
    if replacement[0].head != head {
        replacement.push(closure(head.clone()));
    }
    let binding_json = serde_json::to_value(verified.binding()).unwrap();
    let mut record = binding_json.as_object().unwrap().clone();
    record.insert("schema".into(), "vlite.reader-enrollment-binding/1".into());
    record.insert("operation_id".into(), "reader-materialization".into());
    let record = serde_json::to_vec(&record).unwrap();
    let binding = Binding {
        operation: "lifecycle-operation".into(),
        lifecycle_generation: 7,
        epoch: target.epoch,
        writer: target.writer_id.clone(),
        nonce: target.startup_attempt_nonce.clone(),
        binding_generation: target.memory_binding_generation,
        authority: Authority::ReaderEnrollment(object(
            "ops/reader-materializations/tenant/app/g8/enrollment.json",
            &cloud::sha_hex(&record),
        )),
    };
    let mut binding = binding;
    let Authority::ReaderEnrollment(object) = &mut binding.authority else {
        unreachable!()
    };
    object.etag = "enrollment-etag".into();
    let route = Route {
        generation: 8,
        sha256: "e".repeat(64),
        readers: vec!["new".into()],
        binding_generation: binding.binding_generation,
    };
    let serving = Serving {
        reader: "new".into(),
        epoch: binding.epoch,
        writer: binding.writer.clone(),
        nonce: binding.nonce.clone(),
        binding_generation: binding.binding_generation,
        head: head.clone(),
    };
    let inventory = Inventory {
        revision: "closed-inventory-9".into(),
        configuration_sha256: "f".repeat(64),
        desired: 1,
        old: vec![Reader {
            id: "old".into(),
            slot: root("old-slot"),
            head: old.clone(),
        }],
        successors: vec![Reader {
            id: "new".into(),
            slot: root("new-slot"),
            head,
        }],
        current,
        replacement,
        inflight: vec![
            Work {
                id: "response-1".into(),
                reader: "old".into(),
                head: old.clone(),
            },
            Work {
                id: "selection-2".into(),
                reader: "old".into(),
                head: old,
            },
        ],
        restores: vec![],
        writer_roots: vec![root("writer-image")],
    };
    let closures = inventory
        .current
        .iter()
        .chain(&inventory.replacement)
        .cloned()
        .collect();
    let pin = serde_json::to_vec(&cloud::Pin {
        id: "pin-old".into(),
        reason: "reader:old".into(),
        created_unix_ms: 10,
        kind: cloud::PinKind::Operation,
    })
    .unwrap();
    let drain = DrainProof {
        inventory_revision: inventory.revision.clone(),
        settled: inventory.inflight.iter().map(|w| w.id.clone()).collect(),
        outstanding: vec![],
    };
    let fake = Fake {
        owner: RefCell::new(Owner {
            owner_digest: "a".repeat(64),
            fence: 1,
        }),
        entries: RefCell::new(vec![]),
        fail_append: RefCell::new(false),
        lose_append_ack: RefCell::new(false),
        fail_release_after: RefCell::new(None),
        lose_release_ack: RefCell::new(false),
        fail_held_once: RefCell::new(false),
        plan: RefCell::new(Plan {
            binding,
            inventory,
            route: route.clone(),
        }),
        enrollment: RefCell::new(record),
        pins: RefCell::new(BTreeMap::from([(pin_name, Ok((pin, "pin-etag".into())))])),
        closures: RefCell::new(closures),
        held: RefCell::new(BTreeMap::new()),
        serving: RefCell::new(vec![serving]),
        route: RefCell::new(route),
        drain: RefCell::new(drain),
        journal: RefCell::new(BTreeMap::new()),
        events: RefCell::new(vec![]),
        fail_route: RefCell::new(false),
        fail_drain: RefCell::new(false),
    };
    (env, verified, fake)
}

fn fixture_with_old_closures(
    count: u64,
) -> (
    crate::server::cloud_recovery::tests::Env,
    VerifiedEnrollment,
    Fake,
) {
    let (env, verified, fake) = fixture();
    assert!(count >= 1);
    for n in 1..count {
        let mut closure = fake.plan.borrow().inventory.current[0].clone();
        closure.head.sequence += n;
        closure.head.chain_sha256 = format!("{n:064x}");
        fake.plan
            .borrow_mut()
            .inventory
            .current
            .push(closure.clone());
        fake.closures.borrow_mut().push(closure);
    }
    (env, verified, fake)
}

impl ClosureIndex for Fake {
    fn owner(&self, binding: &Binding) -> Result<Owner> {
        if binding != &self.plan.borrow().binding {
            return Err(ClosureError::Changed("index binding"));
        }
        Ok(self.owner.borrow().clone())
    }

    fn entries(&self, binding: &Binding) -> Result<Vec<Entry>> {
        self.owner(binding)?;
        Ok(self.entries.borrow().clone())
    }

    fn append(&self, entry: &Entry) -> Result<()> {
        if entry.owner != self.owner(&entry.binding)? {
            return Err(ClosureError::Changed("stale fence"));
        }
        let previous = self
            .entries
            .borrow()
            .last()
            .map(|e| cloud::sha_hex(&encode(e).unwrap()));
        if previous != entry.previous {
            return Err(ClosureError::Changed("index CAS"));
        }
        if *self.fail_append.borrow() {
            return Err(ClosureError::Unavailable("index append"));
        }
        self.entries.borrow_mut().push(entry.clone());
        if *self.lose_append_ack.borrow() {
            return Err(ClosureError::Unavailable("index acknowledgement"));
        }
        Ok(())
    }
}

#[path = "closure/replay_tests.rs"]
mod replay_tests;

fn close(fake: &Fake, sets: &cloud::Sets, verified: &VerifiedEnrollment) -> ResolvedClosure {
    let expected = fake.plan.borrow().binding.clone();
    begin(fake, sets, verified, &expected)
        .unwrap()
        .finish(fake, fake, sets, verified)
        .unwrap()
}

fn begin(
    fake: &Fake,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
) -> Result<ParentHeld> {
    super::begin(fake, fake, sets, verified, expected, &fake.owner.borrow())
}

fn reresolve(
    fake: &Fake,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
    digest: &str,
) -> Result<ResolvedClosure> {
    super::reresolve(
        fake,
        fake,
        sets,
        verified,
        expected,
        &fake.owner.borrow(),
        digest,
    )
}

#[test]
fn closure_receipt_binds_enrollment_rosters_closures_and_route() {
    let (env, verified, fake) = fixture();
    let proof = close(&fake, &env.sets, &verified);
    let bytes = fake.read_journal(&proof.digest).unwrap();
    let receipt = ReaderReferenceClosureReceipt::decode(&bytes).unwrap();
    assert_eq!(receipt.plan, *fake.plan.borrow());
    assert_eq!(receipt.pins.len(), 1);
    assert_eq!(receipt.drain.settled.len(), 2);
    assert!(matches!(proof.kind(), ClosureKind::Handoff));
    assert_eq!(proof.digest(), cloud::sha_hex(&bytes));
    let expected = fake.plan.borrow().binding.clone();
    reresolve(&fake, &env.sets, &verified, &expected, &proof.digest).unwrap();
    for field in [
        "enrollment",
        "roster",
        "closure",
        "route",
        "pin",
        "drain",
        "held",
    ] {
        let (env, verified, fake) = fixture();
        let proof = close(&fake, &env.sets, &verified);
        let expected = fake.plan.borrow().binding.clone();
        match field {
            "enrollment" => fake.enrollment.borrow_mut().push(b' '),
            "roster" => fake.plan.borrow_mut().inventory.old[0].id.push('x'),
            "closure" => fake.closures.borrow_mut()[0].segments.clear(),
            "route" => fake.route.borrow_mut().sha256 = "a".repeat(64),
            "pin" => fake.pins.borrow_mut().clear(),
            "drain" => fake
                .drain
                .borrow_mut()
                .outstanding
                .push("response-1".into()),
            "held" => fake.held.borrow_mut().clear(),
            _ => unreachable!(),
        }
        assert!(
            reresolve(&fake, &env.sets, &verified, &expected, &proof.digest).is_err(),
            "{field}"
        );
    }
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    json["unexpected"] = true.into();
    assert!(ReaderReferenceClosureReceipt::decode(&serde_json::to_vec(&json).unwrap()).is_err());
    assert!(ReaderReferenceClosureReceipt::decode(&bytes[..bytes.len() - 1]).is_err());
    for field in ["enrollment", "generation", "phase", "nested", "duplicate"] {
        let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        match field {
            "enrollment" => {
                json["plan"]["binding"]["enrollment"]
                    .as_object_mut()
                    .unwrap()
                    .remove("sha256");
            }
            "generation" => json["plan"]["binding"]["lifecycle_generation"] = 0.into(),
            "phase" => json["phase"] = "Prepared".into(),
            "nested" => json["plan"]["inventory"]["old"][0]["unexpected"] = true.into(),
            "duplicate" => json["plan"]["inventory"]["old"][0]["id"] = "new".into(),
            _ => unreachable!(),
        }
        assert!(
            ReaderReferenceClosureReceipt::decode(&serde_json::to_vec(&json).unwrap()).is_err(),
            "{field}"
        );
    }
}

#[test]
fn malformed_or_unreadable_pin_object_blocks_closure() {
    for unreadable in [false, true] {
        let (env, verified, fake) = fixture();
        close(&fake, &env.sets, &verified);
        fake.pins.borrow_mut().insert(
            "vlite/prod/reader-pins/old-set/bad.json".into(),
            if unreadable {
                Err(ClosureError::Unavailable("raw pin"))
            } else {
                Ok((b"{}".to_vec(), "bad-etag".into()))
            },
        );
        let expected = fake.plan.borrow().binding.clone();
        assert!(begin(&fake, &env.sets, &verified, &expected).is_err());
    }
}

#[test]
fn predecessor_pins_and_inflight_responses_survive_until_readback_and_drain() {
    for failure in ["none", "route", "drain"] {
        let (env, verified, fake) = fixture();
        let expected = fake.plan.borrow().binding.clone();
        let held = begin(&fake, &env.sets, &verified, &expected).unwrap();
        assert!(
            fake.held
                .borrow()
                .values()
                .any(|h| h.closure.head.epoch == 1)
        );
        assert!(
            fake.events
                .borrow()
                .iter()
                .all(|e| !e.starts_with("release:"))
        );
        *fake.fail_route.borrow_mut() = failure == "route";
        *fake.fail_drain.borrow_mut() = failure == "drain";
        let result = held.finish(&fake, &fake, &env.sets, &verified);
        if failure != "none" {
            assert!(result.is_err());
            assert!(
                fake.held
                    .borrow()
                    .values()
                    .any(|h| h.closure.head.epoch == 1)
            );
        } else {
            result.unwrap();
            assert!(
                fake.held
                    .borrow()
                    .values()
                    .all(|h| h.reason == "lifecycle:lifecycle-operation")
            );
            assert!(
                fake.held
                    .borrow()
                    .values()
                    .all(|h| h.closure.head.epoch == 2)
            );
            assert_eq!(fake.pins.borrow().len(), 1);
        }
    }
}

#[test]
fn zero_desired_readers_is_not_a_no_reader_proof_with_old_reader_or_restore_pending() {
    let (env, verified, fake) = fixture();
    close(&fake, &env.sets, &verified);
    for pending in ["old", "restore", "inflight", "pin", "none"] {
        let (env, verified, fake) = fixture();
        {
            let mut plan = fake.plan.borrow_mut();
            plan.inventory.desired = 0;
            plan.inventory.successors.clear();
            plan.route.readers.clear();
            if pending != "old" {
                plan.inventory.old.clear();
            }
            if pending != "inflight" {
                plan.inventory.inflight.clear();
            }
            if pending == "restore" {
                plan.inventory.restores.push("restore-1".into());
            }
        }
        if pending != "pin" {
            fake.pins.borrow_mut().clear();
        }
        *fake.route.borrow_mut() = fake.plan.borrow().route.clone();
        fake.drain.borrow_mut().settled = fake
            .plan
            .borrow()
            .inventory
            .inflight
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let expected = fake.plan.borrow().binding.clone();
        let result = begin(&fake, &env.sets, &verified, &expected);
        if pending == "none" {
            let proof = result
                .unwrap()
                .finish(&fake, &fake, &env.sets, &verified)
                .unwrap();
            assert!(matches!(proof.kind, ClosureKind::NoReadersRequired(_)));
        } else {
            assert!(result.is_err(), "{pending}");
        }
    }
}

#[test]
fn replacement_closure_names_manifest_segments_and_index() {
    let (env, verified, fake) = fixture();
    close(&fake, &env.sets, &verified);
    for missing in [
        "replacement",
        "manifest",
        "segment",
        "partial-segments",
        "index",
        "old-head",
        "inflight-head",
    ] {
        let (env, verified, fake) = fixture();
        {
            let mut plan = fake.plan.borrow_mut();
            match missing {
                "replacement" => plan.inventory.replacement.clear(),
                "manifest" => plan.inventory.replacement[0].manifest.sha256 = "a".repeat(64),
                "segment" => plan.inventory.replacement[0].segments.clear(),
                "partial-segments" => {
                    plan.inventory.replacement[0].segments.pop();
                }
                "index" => {
                    plan.inventory.replacement[0].head.index_sha256 = Some("c".repeat(64));
                    plan.inventory.replacement[0].index = None;
                }
                "old-head" => plan.inventory.current.clear(),
                "inflight-head" => plan.inventory.inflight[0].head.chain_sha256 = "8".repeat(64),
                _ => unreachable!(),
            }
        }
        let expected = fake.plan.borrow().binding.clone();
        assert!(
            begin(&fake, &env.sets, &verified, &expected).is_err(),
            "{missing}"
        );
    }
}

#[test]
fn same_sequence_different_content_successor_cannot_close() {
    for mismatch in [
        "chain", "manifest", "index", "epoch", "nonce", "writer", "binding",
    ] {
        let (env, verified, fake) = fixture();
        let expected = fake.plan.borrow().binding.clone();
        let held = begin(&fake, &env.sets, &verified, &expected).unwrap();
        {
            let mut serving = fake.serving.borrow_mut();
            let serving = &mut serving[0];
            match mismatch {
                "chain" => serving.head.chain_sha256 = "9".repeat(64),
                "manifest" => serving.head.manifest_sha256 = "9".repeat(64),
                "index" => serving.head.index_sha256 = Some("9".repeat(64)),
                "epoch" => serving.epoch += 1,
                "nonce" => serving.nonce = "c".repeat(32),
                "writer" => serving.writer.push('x'),
                "binding" => serving.binding_generation += 1,
                _ => unreachable!(),
            }
        }
        assert!(
            held.finish(&fake, &fake, &env.sets, &verified).is_err(),
            "{mismatch}"
        );
        assert!(
            fake.events
                .borrow()
                .iter()
                .all(|e| !e.starts_with("release:"))
        );
    }
}

#[test]
fn reader_slot_cannot_alias_a_writer_image_root() {
    let (env, verified, fake) = fixture();
    close(&fake, &env.sets, &verified);
    for alias in ["equal", "child", "parent", "alias"] {
        let (env, verified, fake) = fixture();
        let mut writer = root("writer-image");
        match alias {
            "child" => writer.ancestors.push("child".into()),
            "parent" => {
                writer.ancestors.pop();
            }
            "alias" => writer.ancestors = vec!["other-spelling".into(), "writer-image".into()],
            _ => {}
        }
        fake.plan.borrow_mut().inventory.successors[0].slot = writer;
        let expected = fake.plan.borrow().binding.clone();
        assert!(
            begin(&fake, &env.sets, &verified, &expected).is_err(),
            "{alias}"
        );
    }
}

#[test]
fn closure_for_another_epoch_nonce_or_generation_fails_reresolve() {
    let (env, verified, fake) = fixture();
    let proof = close(&fake, &env.sets, &verified);
    for mismatch in ["epoch", "nonce", "generation", "operation", "binding"] {
        let mut expected = fake.plan.borrow().binding.clone();
        match mismatch {
            "epoch" => expected.epoch += 1,
            "nonce" => expected.nonce = "c".repeat(32),
            "generation" => expected.lifecycle_generation += 1,
            "operation" => expected.operation.push('x'),
            "binding" => expected.binding_generation += 1,
            _ => unreachable!(),
        }
        assert!(
            reresolve(&fake, &env.sets, &verified, &expected, &proof.digest).is_err(),
            "{mismatch}"
        );
    }
    let target = verified.target();
    env.meta
        .remove(&crate::server::writer_authority::image::coordination_name(
            "vlite/prod/",
            target.epoch,
            "claim.json",
        ));
    let expected = fake.plan.borrow().binding.clone();
    assert!(reresolve(&fake, &env.sets, &verified, &expected, &proof.digest).is_err());
}
