//! DD-009 E7 item 9 phase 2, pair K+V (`dd009-e7-integrated.md` §3, KV-G1):
//! K3's resolved closure through lane I's custody into V's readback.
//!
//! KV-G3 (`image_quarantine/production_kv_tests.rs`) binds two real K3
//! closures into V's fenced ledger with test glue for the kind/digest to
//! `Lifecycle.reader` mapping. Here PC's `held_custody`, reached through
//! the wired accessor `ClaimedInvocation::suffix_custody`, builds each
//! lifecycle, and it is also the ledger's ownership, as `SuffixCustody`
//! specifies.
//!
//! V's `tests::{fixture, run}` and `production::committed` are private to
//! `image_quarantine`, while a `ClaimedInvocation` needs T's
//! `TransferLanded`, which only `tenant_provisioning` makes. So this module
//! reuses PC's `World` and runs V's S6 core (`assess`) over minimal views
//! of PC's lifecycle, sealing into the fenced ledger. The readback it
//! asserts is `ObjectRecordStore::read_exact`, the call `committed` maps:
//! the receipt's record is Committed, and `Changed` is Pending with a
//! Changed reason.

use super::*;
use crate::server::image_quarantine::{
    AttemptInventory, Authority, AuthorityView, CapacityReservation, CapacitySample, Completion,
    Dependencies, OwnerWitness, Peak, Ports, ProcessWitness, Protection, ProtectionView,
    Reservation, Roster, assess, records::ObjectRecordStore,
};

/// K's production backend over a fresh fixture, as KV-G3 drives it:
/// `begin`, optionally a real route supersession, then `finish`; also
/// `reresolve` of that Closed digest.
fn k3(supersede: bool) -> (closure::ResolvedClosure, closure::ResolvedClosure) {
    let (env, verified, binding, sources, authorizer, startup) = adapter_fixture();
    let backend = || {
        Backend::verified(&env.sets, &verified, &binding)
            .expect("verified backend")
            .with_no_readers(authorizer.clone())
            .with_absent(Arc::new(sources.clone()))
            .with_startup(startup.clone())
    };
    let owner = closure::Owner {
        owner_digest: "a".repeat(64),
        fence: 1,
    };
    let a = backend();
    a.take_over(&owner).expect("K3 takeover");
    let mut held =
        closure::begin(&a, &a, &env.sets, &verified, &binding, &owner).expect("Prepared");
    if supersede {
        let generation = held.route().generation;
        sources.advance_route();
        let b = backend().superseding();
        b.take_over(&owner).expect("superseding takeover");
        held = held
            .supersede(&b, &b, &env.sets, &verified)
            .expect("superseded");
        assert_eq!(held.route().generation, generation + 1);
    }
    let resolved = held.finish(&a, &a, &env.sets, &verified).expect("Closed");
    let again = closure::reresolve(
        &a,
        &a,
        &env.sets,
        &verified,
        &binding,
        &owner,
        resolved.digest(),
    )
    .expect("re-resolved");
    (resolved, again)
}

/// V's round views of one lifecycle: a sealed, complete roster with no
/// attempts, the successor authority and head the lifecycle names, no pins,
/// and capacity in its context's profile and measurement.
struct Views<'a> {
    lifecycle: &'a Lifecycle,
    volume: &'a str,
}

impl AttemptInventory for Views<'_> {
    fn roster(&self) -> Evidence<Roster> {
        Ok(Roster {
            schema: 2,
            operation: self.lifecycle.operation.clone(),
            sealed: true,
            revision: 1,
            attempts: Vec::new(),
            registered: Vec::new(),
            observations: Vec::new(),
            complete: true,
        })
    }
}

impl AuthorityView for Views<'_> {
    fn authority(&self) -> Evidence<Authority> {
        let successor = &self.lifecycle.successor;
        Ok(Authority {
            context: self.lifecycle.context.clone(),
            attempt: successor.clone(),
            epoch: successor.epoch,
            writer: successor.writer.clone(),
            head: self.lifecycle.successor_head.clone(),
            base: "base".into(),
        })
    }

    fn dependencies(&self) -> Evidence<Dependencies> {
        Ok(Dependencies {
            authority_etag: "etag".into(),
            roster_revision: 1,
            pin_revision: 1,
            upload_revision: 1,
            process_revision: 1,
            lifecycle_revision: 1,
            capacity_revision: 1,
            operation_digest: "operation".into(),
            inventory_digest: "inventory".into(),
            evidence_digest: "evidence".into(),
        })
    }
}

impl ProtectionView for Views<'_> {
    fn protections(&self) -> Evidence<Vec<Protection>> {
        Ok(Vec::new())
    }
}

impl ProcessWitness for Views<'_> {
    fn owner(&self, _: &AttemptKey) -> Evidence<OwnerWitness> {
        Ok(OwnerWitness::Closed)
    }
}

impl CapacityReservation for Views<'_> {
    fn sample(&self) -> Evidence<CapacitySample> {
        Ok(CapacitySample {
            writer_profile: self.lifecycle.context.writer_profile.clone(),
            volume: self.volume.into(),
            used: 0,
            reserved: 0,
            overhead: 0,
            budget: 1,
            available_bytes: 1,
            available_inodes: 1,
            reserved_inodes: 0,
            free_reserve: 0,
            revision: 1,
            measurement: self.lifecycle.context.measurement.clone(),
        })
    }

    fn reserve_atomic(&self, _: &CapacitySample, _: &Peak) -> Evidence<Reservation> {
        Err(Unknown::Capacity)
    }
}

#[test]
fn kv_g1_custody_carries_each_k3_closed_digest_into_v_readback() {
    let (r1, r1b) = k3(false);
    let (r2, _) = k3(true);
    assert_eq!(r1b.digest(), r1.digest(), "reresolve is the Closed digest");
    assert_ne!(r1.digest(), r2.digest(), "a superseded route closes anew");
    for resolved in [&r1, &r1b, &r2] {
        assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    }
    let w = World::new();
    let custody = w.custody();
    let lifecycle = |resolved: &closure::ResolvedClosure| {
        custody
            .expected_lifecycle(&w.identity, &w.round, resolved)
            .expect("PC's lifecycle")
    };
    let (l1, l1b, l2) = (lifecycle(&r1), lifecycle(&r1b), lifecycle(&r2));
    assert_eq!(
        l1.reader,
        ReaderRequirement::NoReadersRequired(r1.digest().into()),
        "custody's lifecycle carries R1's requirement: its exact Closed digest"
    );
    assert_eq!(
        l2.reader,
        ReaderRequirement::NoReadersRequired(r2.digest().into()),
        "custody's lifecycle carries R2's requirement: its exact Closed digest"
    );
    assert_eq!(l1b, l1, "the re-resolved R1 maps to R1's lifecycle");
    assert_eq!(
        Lifecycle {
            reader: l1.reader.clone(),
            ..l2.clone()
        },
        l1,
        "the two lifecycles differ only in reader"
    );

    // V's S6 core round for R1's lifecycle, sealed into the fenced ledger
    // in the authority pair's store, under PC's custody.
    let ledger = ObjectRecordStore::fenced(&*w.authority, PREFIX, l1.context.clone(), &*custody)
        .expect("fenced ledger");
    ledger
        .take_over(&l1)
        .expect("R1's lifecycle owns the ledger");
    let views = Views {
        lifecycle: &l1,
        volume: &w.round.volume,
    };
    let ports = Ports {
        inventory: &views,
        authority: &views,
        protection: &views,
        witness: &views,
        capacity: &views,
        records: &ledger,
    };
    let receipt = match assess(&l1, ports).completion {
        Completion::Complete(receipt) => receipt,
        other => panic!("{other:?}"),
    };
    let record = receipt.record();
    assert_eq!(record.classification.lifecycle, l1);
    let read_back = |lifecycle: &Lifecycle| {
        ledger.read_exact(
            record.digest,
            lifecycle,
            &record.classification.dependencies,
            &views,
        )
    };
    assert_eq!(
        read_back(&l1),
        Ok(record.clone()),
        "committed for R1's lifecycle"
    );
    assert_eq!(
        read_back(&l1b),
        Ok(record.clone()),
        "committed for the re-resolved R1's lifecycle"
    );
    // PC owns R2's lifecycle too, and the ledger's resource owner omits
    // `reader`, so only the readback's lifecycle comparison refuses it.
    RecordOwnership::check(&*custody, &l2).expect("PC returned R2's lifecycle");
    assert_eq!(
        read_back(&l2),
        Err(Unknown::Changed),
        "R2's lifecycle must not read back the round committed for R1's"
    );
}
