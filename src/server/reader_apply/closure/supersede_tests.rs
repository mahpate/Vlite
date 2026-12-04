use super::*;
use std::cell::{Cell, RefCell};

struct Port {
    inner: tests::Fake,
    hold_calls: Cell<usize>,
    release_calls: Cell<usize>,
    held_reads: RefCell<Vec<(String, usize)>>,
    lose_on_append: RefCell<Option<String>>,
    absent: bool,
}

impl Port {
    fn new(inner: tests::Fake) -> Self {
        Self {
            inner,
            hold_calls: Cell::new(0),
            release_calls: Cell::new(0),
            held_reads: RefCell::new(vec![]),
            lose_on_append: RefCell::new(None),
            absent: false,
        }
    }

    fn start(&self, sets: &cloud::Sets, verified: &VerifiedEnrollment) -> ParentHeld {
        let binding = self.inner.plan.borrow().binding.clone();
        let owner = self.inner.owner.borrow().clone();
        begin(self, self, sets, verified, &binding, &owner).unwrap()
    }

    fn advance(&self) {
        let mut plan = self.inner.plan.borrow_mut();
        plan.route.generation += 1;
        plan.route.sha256 = format!("{:064x}", plan.route.generation);
        *self.inner.route.borrow_mut() = plan.route.clone();
    }
}

impl ClosureIndex for Port {
    fn owner(&self, _: &Binding) -> Result<Owner> {
        Ok(self.inner.owner.borrow().clone())
    }

    fn entries(&self, _: &Binding) -> Result<Vec<Entry>> {
        Ok(self.inner.entries.borrow().clone())
    }

    fn append(&self, entry: &Entry) -> Result<()> {
        self.inner.append(entry)?;
        if let Some(id) = self.lose_on_append.borrow_mut().take() {
            self.inner.held.borrow_mut().remove(&id);
        }
        Ok(())
    }
}

impl ClosurePort for Port {
    fn plan(&self) -> Result<Plan> {
        self.inner.plan()
    }
    fn enrollment(&self, name: &str) -> Result<(Vec<u8>, String)> {
        assert!(!self.absent, "absent authority must not use K2b");
        self.inner.enrollment(name)
    }
    fn no_readers_authorization(&self, _: &str) -> Result<(Vec<u8>, String)> {
        assert!(self.absent);
        Ok((
            b"retained seed ABSENT authorization".to_vec(),
            "seed-etag".into(),
        ))
    }
    fn verify_no_readers_authorization(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<AuthorizedAbsent> {
        assert!(self.absent);
        assert_eq!(bytes, b"retained seed ABSENT authorization");
        Ok(AuthorizedAbsent {
            target_sha256: verified.binding().target_sha256.clone(),
            configuration_sha256: plan.inventory.configuration_sha256.clone(),
        })
    }
    fn pin_names(&self) -> Result<Vec<String>> {
        self.inner.pin_names()
    }
    fn pin_object(&self, name: &str) -> Result<(Vec<u8>, String)> {
        self.inner.pin_object(name)
    }
    fn closure(&self, head: &HeadRef) -> Result<ReferenceClosure> {
        self.inner.closure(head)
    }
    fn hold(&self, id: &str, closure: &ReferenceClosure, reason: &str) -> Result<HeldReference> {
        self.hold_calls.set(self.hold_calls.get() + 1);
        self.inner.hold(id, closure, reason)
    }
    fn held(&self, id: &str) -> Result<Option<HeldReference>> {
        self.held_reads
            .borrow_mut()
            .push((id.into(), self.inner.entries.borrow().len()));
        self.inner.held(id)
    }
    fn release(&self, held: &HeldReference, binding: &Binding, owner: &Owner) -> Result<()> {
        self.release_calls.set(self.release_calls.get() + 1);
        self.inner.release(held, binding, owner)
    }
    fn serving(&self, reader: &str) -> Result<Serving> {
        self.inner.serving(reader)
    }
    fn route(&self) -> Result<Route> {
        self.inner.route()
    }
    fn drain(&self) -> Result<DrainProof> {
        self.inner.drain()
    }
    fn read_drain(&self) -> Result<DrainProof> {
        self.inner.read_drain()
    }
    fn journal(&self, digest: &str, bytes: &[u8]) -> Result<()> {
        self.inner.journal(digest, bytes)
    }
    fn read_journal(&self, digest: &str) -> Result<Vec<u8>> {
        self.inner.read_journal(digest)
    }
}

fn duplicate(held: &ParentHeld) -> ParentHeld {
    ParentHeld {
        receipt: held.receipt.clone(),
        owner: held.owner.clone(),
        checkpoint: held.checkpoint.clone(),
        superseded: held.superseded.clone(),
    }
}

#[test]
fn superseding_prepared_chain_loads_the_newest_checkpoint() {
    let (env, verified, fake) = tests::fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let held = begin(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap();
    let mut receipt = *held.receipt;
    for generation in [9, 10] {
        receipt.plan.route.generation = generation;
        let entries = fake.entries.borrow().clone();
        let digest = journal::checkpoint(&fake, &fake, &owner, &entries, &receipt).unwrap();
        let history = journal::load(&fake, &fake, &binding, &owner).unwrap();
        assert_eq!(history.prepared.as_deref(), Some(digest.as_str()));
        assert_eq!(history.digest.as_deref(), Some(digest.as_str()));
        assert_eq!(history.receipt, Some(receipt.clone()));
    }
}

#[test]
fn supersede_advances_route_with_one_chained_entry_and_no_hold_effects() {
    let (env, verified, fake) = tests::fixture();
    let port = Port::new(fake);
    let held = port.start(&env.sets, &verified);
    let checkpoint = held.checkpoint().to_owned();
    let plan_digest = held.plan_digest().unwrap();
    let receipt = held.receipt.clone();
    let holds = port.inner.held.borrow().clone();
    let calls = port.hold_calls.get();
    let entries = port.inner.entries.borrow().clone();
    port.held_reads.borrow_mut().clear();
    port.advance();

    let next = held.supersede(&port, &port, &env.sets, &verified).unwrap();
    assert_ne!(next.checkpoint(), checkpoint);
    assert_ne!(next.plan_digest().unwrap(), plan_digest);
    assert_eq!(next.route(), &port.inner.plan.borrow().route);
    assert_eq!(next.route().generation, 9);
    assert_eq!(next.owner, *port.inner.owner.borrow());
    let mut expected = receipt;
    expected.plan.route = next.route().clone();
    assert_eq!(next.receipt, expected);
    let appended = port.inner.entries.borrow();
    assert_eq!(appended.len(), entries.len() + 1);
    assert_eq!(&appended[..entries.len()], entries.as_slice());
    assert_eq!(
        appended.last().unwrap().previous,
        Some(cloud::sha_hex(&encode(entries.last().unwrap()).unwrap()))
    );
    assert_eq!(
        appended.last().unwrap().event,
        Event::Checkpoint {
            digest: next.checkpoint().into()
        }
    );
    assert_eq!(*port.inner.held.borrow(), holds);
    assert_eq!(port.hold_calls.get(), calls);
    assert_eq!(port.release_calls.get(), 0);
    let reads = port.held_reads.borrow();
    assert_eq!(reads.len(), 2 * holds.len());
    for id in holds.keys() {
        assert!(reads.contains(&(id.clone(), 1)), "pre-checkpoint {id}");
        assert!(reads.contains(&(id.clone(), 2)), "post-checkpoint {id}");
    }
}

#[test]
fn finish_and_restart_use_the_newest_prepared_and_plan() {
    for supersedes in [1, 2] {
        for restart in [false, true] {
            let (env, verified, fake) = tests::fixture();
            let port = Port::new(fake);
            let binding = port.inner.plan.borrow().binding.clone();
            let owner = port.inner.owner.borrow().clone();
            let mut held = port.start(&env.sets, &verified);
            for _ in 0..supersedes {
                port.advance();
                held = held.supersede(&port, &port, &env.sets, &verified).unwrap();
            }
            let checkpoint = held.checkpoint().to_owned();
            let plan_digest = held.plan_digest().unwrap();
            if restart {
                drop(held);
                let Resumed::Prepared(restarted) =
                    resume(&port, &port, &env.sets, &verified, &binding, &owner).unwrap()
                else {
                    panic!("not Prepared")
                };
                assert_eq!(restarted.checkpoint(), checkpoint);
                assert_eq!(restarted.plan_digest().unwrap(), plan_digest);
                held = restarted;
            }
            let resolved = held.finish(&port, &port, &env.sets, &verified).unwrap();
            assert_eq!(resolved.prepared_checkpoint(), checkpoint);
            assert_eq!(resolved.plan_digest(), plan_digest);
            assert_eq!(resolved.route(), &port.inner.plan.borrow().route);
            let Resumed::Closed(restarted) =
                resume(&port, &port, &env.sets, &verified, &binding, &owner).unwrap()
            else {
                panic!("not Closed")
            };
            assert_eq!(restarted.prepared_checkpoint(), checkpoint);
            assert_eq!(restarted.plan_digest(), plan_digest);
        }
    }
}

/// E5 driver review F1: each Prepared checkpoint names the one step that
/// installed it (none for the first), the same in the run and on resume:
/// its immediate predecessor and the owner whose entry appended it, never
/// the owner that later loads it.
#[test]
fn superseded_names_the_one_step_behind_each_prepared_in_run_and_on_resume() {
    let (env, verified, fake) = tests::fixture();
    let port = Port::new(fake);
    let binding = port.inner.plan.borrow().binding.clone();
    let owner = port.inner.owner.borrow().clone();
    let resumed = |owner: &Owner| {
        let Resumed::Prepared(held) =
            resume(&port, &port, &env.sets, &verified, &binding, owner).unwrap()
        else {
            panic!("not Prepared")
        };
        held
    };
    let mut held = port.start(&env.sets, &verified);
    assert_eq!(held.superseded(), None);
    assert_eq!(resumed(&owner).superseded(), None);
    for _ in 0..2 {
        let predecessor = held.checkpoint().to_owned();
        port.advance();
        held = held.supersede(&port, &port, &env.sets, &verified).unwrap();
        let step = held.superseded().unwrap();
        assert_eq!(step.predecessor(), predecessor);
        assert_eq!(step.owner(), &owner);
        assert_eq!(resumed(&owner).superseded(), Some(step));
    }
    let taker = Owner {
        owner_digest: "b".repeat(64),
        fence: owner.fence + 1,
    };
    *port.inner.owner.borrow_mut() = taker.clone();
    assert_eq!(resumed(&taker).superseded(), held.superseded());
}

fn assert_refusal(
    port: &Port,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    held: ParentHeld,
    expected: ClosureError,
) {
    let entries = port.inner.entries.borrow().clone();
    let holds = port.inner.held.borrow().clone();
    let calls = port.hold_calls.get();
    assert!(matches!(
        held.supersede(port, port, sets, verified),
        Err(actual) if actual == expected
    ));
    assert_eq!(*port.inner.entries.borrow(), entries);
    assert_eq!(*port.inner.held.borrow(), holds);
    assert_eq!(port.hold_calls.get(), calls);
    assert_eq!(port.release_calls.get(), 0);
}

#[test]
fn supersede_refuses_unchanged_or_lower_generation() {
    for generation in [8, 7] {
        let (env, verified, fake) = tests::fixture();
        let port = Port::new(fake);
        let held = port.start(&env.sets, &verified);
        port.advance();
        port.inner.plan.borrow_mut().route.generation = generation;
        assert_refusal(
            &port,
            &env.sets,
            &verified,
            held,
            ClosureError::Changed("superseding plan"),
        );
    }
}

#[test]
fn supersede_refuses_inventory_binding_and_pin_changes() {
    for change in ["inventory", "binding", "pins"] {
        let (env, verified, fake) = tests::fixture();
        let port = Port::new(fake);
        let held = port.start(&env.sets, &verified);
        port.advance();
        let expected = match change {
            "inventory" => {
                port.inner.plan.borrow_mut().inventory.configuration_sha256 = "a".repeat(64);
                ClosureError::Changed("superseding plan")
            }
            "binding" => {
                port.inner.plan.borrow_mut().binding.lifecycle_generation += 1;
                ClosureError::Changed("lifecycle binding")
            }
            "pins" => {
                port.inner.pins.borrow_mut().clear();
                ClosureError::Changed("superseding plan")
            }
            _ => unreachable!(),
        };
        assert_refusal(&port, &env.sets, &verified, held, expected);
    }
}

#[test]
fn supersede_refuses_stale_prepared_and_moved_owner() {
    for moved_owner in [false, true] {
        let (env, verified, fake) = tests::fixture();
        let port = Port::new(fake);
        let held = port.start(&env.sets, &verified);
        let stale = duplicate(&held);
        port.advance();
        held.supersede(&port, &port, &env.sets, &verified).unwrap();
        port.advance();
        let expected = if moved_owner {
            port.inner.owner.borrow_mut().fence += 1;
            ClosureError::Changed("closure owner or fence")
        } else {
            ClosureError::Changed("prepared checkpoint")
        };
        assert_refusal(&port, &env.sets, &verified, stale, expected);
    }
}

#[test]
fn supersede_refuses_after_drained_without_releasing_any_hold() {
    let (env, verified, fake) = tests::fixture();
    let port = Port::new(fake);
    let held = port.start(&env.sets, &verified);
    let mut drained = *held.receipt.clone();
    drained.phase = Phase::Drained;
    drained.serving = read_serving(&port, &drained.plan).unwrap();
    drained.drain = port.read_drain().unwrap();
    let entries = port.inner.entries.borrow().clone();
    journal::checkpoint(&port, &port, &held.owner, &entries, &drained).unwrap();
    port.advance();
    assert_refusal(
        &port,
        &env.sets,
        &verified,
        held,
        ClosureError::Changed("prepared checkpoint"),
    );
}

#[test]
fn supersede_requires_every_hold_before_and_after_checkpoint() {
    for after_checkpoint in [false, true] {
        let (env, verified, fake) = tests::fixture();
        let port = Port::new(fake);
        let held = port.start(&env.sets, &verified);
        let ids: Vec<_> = port.inner.held.borrow().keys().cloned().collect();
        for id in ids {
            let held = duplicate(&held);
            let entries = port.inner.entries.borrow().clone();
            let holds = port.inner.held.borrow().clone();
            port.advance();
            if after_checkpoint {
                *port.lose_on_append.borrow_mut() = Some(id.clone());
            } else {
                port.inner.held.borrow_mut().remove(&id);
            }
            assert!(matches!(
                held.supersede(&port, &port, &env.sets, &verified),
                Err(ClosureError::Changed("parent-held pin"))
            ));
            assert_eq!(
                port.inner.entries.borrow().len(),
                entries.len() + usize::from(after_checkpoint)
            );
            assert_eq!(port.release_calls.get(), 0);
            // Restore faulted state so every old and replacement hold is exercised.
            *port.inner.entries.borrow_mut() = entries;
            *port.inner.held.borrow_mut() = holds;
        }
    }
}

#[test]
fn forged_prepared_chains_refuse_non_route_changes() {
    for change in [
        "inventory",
        "holds",
        "pins",
        "kind",
        "serving",
        "drain",
        "equal",
        "lower",
    ] {
        let (env, verified, fake) = tests::fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let held = begin(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap();
        let mut forged = *held.receipt;
        forged.plan.route.generation += 1;
        match change {
            "inventory" => forged.plan.inventory.configuration_sha256 = "a".repeat(64),
            "holds" => forged.old_holds[0].reason.push('x'),
            "pins" => forged.pins.clear(),
            "kind" => {
                forged.kind = ClosureKind::NoReadersRequired(NoReaderProof {
                    configuration_sha256: forged.plan.inventory.configuration_sha256.clone(),
                    inventory_revision: forged.plan.inventory.revision.clone(),
                });
            }
            "serving" => forged.serving = read_serving(&fake, &forged.plan).unwrap(),
            "drain" => forged.drain.settled.push("unexpected".into()),
            "equal" => forged.plan.route.generation -= 1,
            "lower" => forged.plan.route.generation -= 2,
            _ => unreachable!(),
        }
        // Bypass checkpoint validation to model an untrusted immutable payload.
        let bytes = encode(&forged).unwrap();
        let digest = cloud::sha_hex(&bytes);
        fake.journal(&digest, &bytes).unwrap();
        let entries = fake.entries.borrow().clone();
        journal::append(
            &fake,
            &binding,
            &owner,
            &entries,
            Event::Checkpoint { digest },
        )
        .unwrap();
        assert!(
            journal::load(&fake, &fake, &binding, &owner).is_err(),
            "{change}"
        );
    }
}

#[test]
fn absent_authority_supersedes_and_finishes_after_restart() {
    let (env, verified, fake) = tests::fixture();
    let mut port = Port::new(fake);
    port.absent = true;
    {
        let mut plan = port.inner.plan.borrow_mut();
        plan.binding.authority = Authority::NoReadersAuthorization(ObjectRef {
            name: "seed/no-readers-authorization.json".into(),
            sha256: cloud::sha_hex(b"retained seed ABSENT authorization"),
            etag: "seed-etag".into(),
        });
        plan.inventory.revision = "b".repeat(64);
        plan.inventory.desired = 0;
        plan.inventory.old.clear();
        plan.inventory.successors.clear();
        plan.inventory.current.clear();
        plan.inventory.replacement.clear();
        plan.inventory.inflight.clear();
        plan.route.readers.clear();
    }
    port.inner.pins.borrow_mut().clear();
    *port.inner.route.borrow_mut() = port.inner.plan.borrow().route.clone();
    *port.inner.drain.borrow_mut() = DrainProof {
        inventory_revision: port.inner.plan.borrow().inventory.revision.clone(),
        settled: vec![],
        outstanding: vec![],
    };
    let held = port.start(&env.sets, &verified);
    assert!(matches!(
        held.receipt.kind,
        ClosureKind::NoReadersRequired(_)
    ));
    let holds = port.inner.held.borrow().clone();
    let calls = port.hold_calls.get();
    port.advance();
    let held = held.supersede(&port, &port, &env.sets, &verified).unwrap();
    assert_eq!(*port.inner.held.borrow(), holds);
    assert_eq!(port.hold_calls.get(), calls);
    assert_eq!(port.release_calls.get(), 0);
    let checkpoint = held.checkpoint().to_owned();
    let plan_digest = held.plan_digest().unwrap();
    let binding = held.receipt.plan.binding.clone();
    let owner = held.owner.clone();
    drop(held);
    let Resumed::Prepared(held) =
        resume(&port, &port, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Prepared")
    };
    assert_eq!(held.checkpoint(), checkpoint);
    let resolved = held.finish(&port, &port, &env.sets, &verified).unwrap();
    assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    assert_eq!(resolved.prepared_checkpoint(), checkpoint);
    assert_eq!(resolved.plan_digest(), plan_digest);
}
