use super::*;
use std::cell::{Cell, RefCell};

pub(super) struct Fake {
    roster: Evidence<Roster>,
    pub(super) authority: Evidence<Authority>,
    pins: Evidence<Vec<Protection>>,
    pub(super) owner: Evidence<OwnerWitness>,
    pub(super) sample: Evidence<CapacitySample>,
    dependencies: Dependencies,
    changed: Cell<bool>,
    change_at: u32,
    dependency_reads: Cell<u32>,
    write_fails: bool,
    lost_response: bool,
    read_fails: bool,
    corrupt_read: bool,
    corrupt_digest: bool,
    pub(super) zero_revision: bool,
    record: RefCell<Option<StoredClassification>>,
    reserved: Cell<bool>,
}

fn context() -> Context {
    Context {
        writer_profile: "measured-profile".into(),
        incarnation: "installation".into(),
        scope: "tenant".into(),
        lineage: "lineage".into(),
        store_prefix: "logical-store/prefix".into(),
        measurement: None,
    }
}

/// An exact native authority revision: 32 lowercase hex.
pub(super) const REVISION: &str = "0123456789abcdef0123456789abcdef";

/// Revisions that are not an exact native authority revision: empty, short,
/// long, uppercase or not hex.
pub(super) const MALFORMED_REVISIONS: [&str; 6] = [
    "",
    "1",
    "0123456789abcdef0123456789abcde",
    "0123456789abcdef0123456789abcdef0",
    "0123456789ABCDEF0123456789ABCDEF",
    "0123456789abcdef0123456789abcdeg",
];

fn key(epoch: u64, nonce: u8) -> AttemptKey {
    AttemptKey {
        context: context(),
        epoch,
        writer: format!("writer-{nonce}"),
        nonce: Nonce::from_bytes(&[nonce; 16]).unwrap(),
    }
}

pub(super) fn fixture() -> (Lifecycle, Fake) {
    let root = RootLocator {
        replica: "replica".into(),
        process_start: "process-start".into(),
        private_volume: "volume".into(),
        generated_child: "generated-attempt-1".into(),
    };
    let attempt = Attempt {
        schema: 1,
        key: key(4, 1),
        root: root.clone(),
        operation: "operation".into(),
        intent_digest: "registered-before-allocation".into(),
        prepared_digest: Ok("prepared".into()),
        prepared: Ok(PreparedBinding {
            key: key(4, 1),
            root: root.clone(),
            observed_revision: REVISION.into(),
            observed_etag: "prepared-etag".into(),
            base_set: "prepared-base".into(),
            base_digest: "exact-base".into(),
            base_epoch: 3,
            base_sequence: 42,
            receipt_digest: "prepared".into(),
        }),
        base_binding: Ok("exact-base".into()),
        stage: Stage::Disposed,
        claim: Claim::Lost,
        no_resume: true,
        effects_settled: Ok(true),
        set_ids: vec!["old-set".into()],
        objects_digest: Ok("exact-upload-objects".into()),
        tombstone_revision: Ok(7),
        late_upload: false,
        age_seconds: 0,
    };
    let lifecycle = Lifecycle {
        context: context(),
        operation: "operation".into(),
        generation: 3,
        owner: "actuator".into(),
        fence: 8,
        reservation: "slot".into(),
        reservation_generation: 4,
        transfer_digest: "transfer".into(),
        successor: key(5, 2),
        successor_head: "head".into(),
        reader: ReaderRequirement::Handoff("reader-handoff".into()),
        round: "round-1".into(),
    };
    let fake = Fake {
        roster: Ok(Roster {
            schema: 1,
            operation: "operation".into(),
            sealed: true,
            revision: 1,
            attempts: vec![attempt],
            registered: Vec::new(),
            observations: vec![RootObservation {
                root,
                provenance: Provenance::ExactPrivateChild,
                allocated_bytes: Ok(60),
            }],
            complete: true,
        }),
        authority: Ok(Authority {
            context: context(),
            attempt: key(5, 2),
            epoch: 5,
            writer: "writer-2".into(),
            head: "head".into(),
            base: "base".into(),
        }),
        pins: Ok(vec![]),
        owner: Ok(OwnerWitness::Closed),
        sample: Ok(CapacitySample {
            writer_profile: context().writer_profile,
            volume: "volume".into(),
            used: 60,
            reserved: 10,
            overhead: 10,
            budget: 100,
            available_bytes: 40,
            available_inodes: 10,
            reserved_inodes: 1,
            free_reserve: 10,
            revision: 1,
            measurement: None,
        }),
        dependencies: Dependencies {
            authority_etag: "etag".into(),
            roster_revision: 1,
            pin_revision: 2,
            upload_revision: 3,
            process_revision: 4,
            lifecycle_revision: 5,
            capacity_revision: 1,
            operation_digest: "exact-owner-fence-reservation".into(),
            inventory_digest: "roster-digest".into(),
            evidence_digest: "proofs-digest".into(),
        },
        changed: Cell::new(false),
        change_at: 1,
        dependency_reads: Cell::new(0),
        write_fails: false,
        lost_response: false,
        read_fails: false,
        corrupt_read: false,
        corrupt_digest: false,
        zero_revision: false,
        record: RefCell::new(None),
        reserved: Cell::new(false),
    };
    (lifecycle, fake)
}

impl AttemptInventory for Fake {
    fn roster(&self) -> Evidence<Roster> {
        self.roster.clone()
    }
}
impl AuthorityView for Fake {
    fn authority(&self) -> Evidence<Authority> {
        self.authority.clone()
    }
    fn dependencies(&self) -> Evidence<Dependencies> {
        let reads = self.dependency_reads.get();
        self.dependency_reads.set(reads + 1);
        if self.changed.get() && reads >= self.change_at {
            Err(Unknown::Changed)
        } else {
            Ok(self.dependencies.clone())
        }
    }
}
impl ProtectionView for Fake {
    fn protections(&self) -> Evidence<Vec<Protection>> {
        self.pins.clone()
    }
}
impl ProcessWitness for Fake {
    fn owner(&self, _: &AttemptKey) -> Evidence<OwnerWitness> {
        self.owner.clone()
    }
    fn provisional_owner(&self, _: &ProvisionalKey) -> Evidence<OwnerWitness> {
        self.owner.clone()
    }
}
impl CapacityReservation for Fake {
    fn sample(&self) -> Evidence<CapacitySample> {
        self.sample.clone()
    }
    fn reserve_atomic(&self, sample: &CapacitySample, peak: &Peak) -> Evidence<Reservation> {
        if self.reserved.replace(true) || self.sample.as_ref() != Ok(sample) {
            return Err(Unknown::Capacity);
        }
        Ok(Reservation {
            id: "reservation".into(),
            sample_revision: sample.revision,
            peak: peak.clone(),
        })
    }
}
impl DurableRecordStore for Fake {
    fn append(&self, record: &Classification, digest: [u8; 32]) -> Evidence<()> {
        if self.write_fails {
            return Err(Unknown::Persistence);
        }
        *self.record.borrow_mut() = Some(StoredClassification {
            revision: 1,
            digest,
            classification: record.clone(),
        });
        if self.lost_response {
            Err(Unknown::Persistence)
        } else {
            Ok(())
        }
    }
    fn read_back(&self, _: [u8; 32]) -> Evidence<StoredClassification> {
        if self.read_fails {
            return Err(Unknown::Persistence);
        }
        let mut record = self.record.borrow().clone().ok_or(Unknown::Persistence)?;
        if self.corrupt_read {
            record.classification.lifecycle.fence += 1;
        }
        if self.corrupt_digest {
            record.digest[0] ^= 1;
        }
        if self.zero_revision {
            record.revision = 0;
        }
        Ok(record)
    }
}

pub(super) fn run(lifecycle: &Lifecycle, fake: &Fake) -> Assessment {
    assess(
        lifecycle,
        Ports {
            inventory: fake,
            authority: fake,
            protection: fake,
            witness: fake,
            capacity: fake,
            records: fake,
        },
    )
}

fn pending(result: &Assessment) {
    assert!(
        matches!(&result.completion, Completion::PendingClassification(reasons) if !reasons.is_empty()),
        "{result:?}"
    );
    assert!(result.items.iter().all(|i| !i.would_be_eligible));
    assert_eq!(result.destructive_effects, 0);
}

pub(super) fn roster(fake: &mut Fake) -> &mut Roster {
    fake.roster.as_mut().unwrap()
}

#[test]
fn dd009_s6_inventory_distinguishes_same_epoch_attempts() {
    let (lifecycle, mut fake) = fixture();
    let mut second = roster(&mut fake).attempts[0].clone();
    second.key = key(4, 3);
    second.root.generated_child = "generated-attempt-3".into();
    second.prepared.as_mut().unwrap().key = second.key.clone();
    second.prepared.as_mut().unwrap().root = second.root.clone();
    let observation = RootObservation {
        root: second.root.clone(),
        provenance: Provenance::ExactPrivateChild,
        allocated_bytes: Ok(0),
    };
    roster(&mut fake).attempts.push(second);
    roster(&mut fake).observations.push(observation);
    assert!(validate(roster(&mut fake), &context(), "operation").is_ok());
    assert_eq!(run(&lifecycle, &fake).items.len(), 2);
    let original = fake.roster.clone();
    for corruption in 0..5 {
        fake.roster = original.clone();
        let r = roster(&mut fake);
        match corruption {
            0 => r.attempts[1].key.nonce = r.attempts[0].key.nonce.clone(),
            1 => r.attempts[1].root = r.attempts[0].root.clone(),
            2 => r.attempts[1].key.context.lineage = "other".into(),
            3 => r.attempts[1].key.context.store_prefix = "other".into(),
            _ => r.attempts[1].base_binding = Ok("mismatched-base".into()),
        }
        assert!(validate(r, &context(), "operation").is_err());
    }
    for width in [0, 15, 17, 32] {
        assert!(Nonce::from_bytes(&vec![1; width]).is_err());
    }
}

#[test]
fn dd009_s6_prepared_base_accepts_same_epoch_but_not_future_epoch() {
    let (_, mut fake) = fixture();
    let r = roster(&mut fake);
    let attempt = &mut r.attempts[0];
    let epoch = attempt.key.epoch;
    attempt.prepared.as_mut().unwrap().base_epoch = epoch;
    assert_eq!(validate(r, &context(), "operation"), Ok(()));

    r.attempts[0].prepared.as_mut().unwrap().base_epoch = epoch + 1;
    assert_eq!(
        validate(r, &context(), "operation"),
        Err(Unknown::Invalid("prepared identity or base binding"))
    );
}

/// Slice E ruling D7: a prepared binding carries the authority's exact
/// native revision, compared by equality only. One that is not 32
/// lowercase hex is refused like an unset one.
#[test]
fn dd009_s6_prepared_binding_carries_the_exact_native_revision() {
    let (_, mut fake) = fixture();
    let r = roster(&mut fake);
    assert_eq!(validate(r, &context(), "operation"), Ok(()));
    for malformed in MALFORMED_REVISIONS {
        r.attempts[0].prepared.as_mut().unwrap().observed_revision = malformed.into();
        assert_eq!(
            validate(r, &context(), "operation"),
            Err(Unknown::Invalid("prepared identity or base binding")),
            "{malformed:?}"
        );
    }
}

#[test]
fn dd009_s6_allocation_crash_has_no_untracked_attempt() {
    for stage in [
        Stage::Registered,
        Stage::Created,
        Stage::ManifestSynced,
        Stage::Prepared,
        Stage::Claimed,
    ] {
        let (lifecycle, mut fake) = fixture();
        roster(&mut fake).attempts[0].stage = stage;
        roster(&mut fake).attempts[0].effects_settled = Ok(false);
        pending(&run(&lifecycle, &fake));
    }
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).observations.clear();
    pending(&run(&lifecycle, &fake));
    let (lifecycle, mut fake) = fixture();
    let mut unexpected = roster(&mut fake).observations[0].clone();
    unexpected.root.generated_child = "unregistered".into();
    roster(&mut fake).observations.push(unexpected);
    pending(&run(&lifecycle, &fake));
}

#[test]
fn dd009_s6_age_is_not_abandonment() {
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).attempts[0].age_seconds = u64::MAX;
    roster(&mut fake).attempts[0].key = key(5, 2);
    roster(&mut fake).attempts[0].prepared.as_mut().unwrap().key = key(5, 2);
    roster(&mut fake).attempts[0].no_resume = false;
    roster(&mut fake).attempts[0].claim = Claim::Applied;
    fake.owner = Ok(OwnerWitness::Active);
    let result = run(&lifecycle, &fake);
    assert_eq!(result.items[0].disposition, Disposition::Live);
    assert!(!result.items[0].would_be_eligible);
    roster(&mut fake).attempts[0].claim = Claim::Pending;
    fake.owner = Err(Unknown::Missing("owner"));
    pending(&run(&lifecycle, &fake));
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).attempts[0].claim = Claim::PreparationFailed;
    assert_eq!(
        run(&lifecycle, &fake).items[0].disposition,
        Disposition::Quarantined
    );
}

#[test]
fn dd009_s6_unknown_authority_or_inventory_fails_closed() {
    for failure in 0..18 {
        let (lifecycle, mut fake) = fixture();
        let error = Unknown::Unreadable("injected evidence");
        match failure {
            0 => fake.authority = Err(error),
            1 => fake.roster = Err(error),
            2 => fake.pins = Err(error),
            3 => fake.owner = Err(error),
            4 => roster(&mut fake).attempts[0].objects_digest = Err(error),
            5 => roster(&mut fake).schema = 99,
            6 => roster(&mut fake).complete = false,
            7 => roster(&mut fake).sealed = false,
            8 => fake.sample = Err(error),
            9 => roster(&mut fake).observations[0].allocated_bytes = Err(error),
            10 => roster(&mut fake).attempts[0].effects_settled = Err(error),
            11 => roster(&mut fake).attempts[0].prepared = Err(error),
            12 => roster(&mut fake).attempts[0].tombstone_revision = Err(error),
            13 => roster(&mut fake).attempts[0].intent_digest.clear(),
            14 => fake.authority.as_mut().unwrap().context.lineage = "other".into(),
            15 => fake.dependencies.operation_digest.clear(),
            16 => fake.dependencies.pin_revision = 0,
            _ => fake.sample.as_mut().unwrap().used = 59,
        }
        pending(&run(&lifecycle, &fake));
    }
}

#[test]
fn dd009_s6_head_base_and_every_pin_protect() {
    for kind in [
        ProtectionKind::Reader,
        ProtectionKind::Restore,
        ProtectionKind::Operation,
        ProtectionKind::LegalHold,
        ProtectionKind::NewestVerified,
        ProtectionKind::PassingBaseline,
        ProtectionKind::Manifest,
        ProtectionKind::Segment,
        ProtectionKind::ReaderReplacement,
    ] {
        let (lifecycle, mut fake) = fixture();
        fake.pins = Ok(vec![Protection {
            set: "old-set".into(),
            kind: kind.clone(),
        }]);
        let result = run(&lifecycle, &fake);
        assert!(!result.items[0].would_be_eligible);
        assert_eq!(result.items[0].protections, vec![kind]);
    }
    for base in [false, true] {
        let (mut lifecycle, mut fake) = fixture();
        if base {
            fake.authority.as_mut().unwrap().base = "old-set".into();
        } else {
            fake.authority.as_mut().unwrap().head = "old-set".into();
            lifecycle.successor_head = "old-set".into();
        }
        let result = run(&lifecycle, &fake);
        assert!(!result.items[0].would_be_eligible);
        assert!(result.items[0].exclusions.contains(if base {
            &Exclusion::Base
        } else {
            &Exclusion::Head
        }));
    }
}

#[test]
fn dd009_s6_same_epoch_loser_is_not_eligible() {
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).attempts[0].key.epoch = 5;
    roster(&mut fake).attempts[0]
        .prepared
        .as_mut()
        .unwrap()
        .key
        .epoch = 5;
    let result = run(&lifecycle, &fake);
    assert_eq!(result.items[0].disposition, Disposition::Quarantined);
    assert!(!result.items[0].would_be_eligible);
    roster(&mut fake).attempts[0].no_resume = false;
    roster(&mut fake).attempts[0].claim = Claim::Applied;
    roster(&mut fake).attempts[0].key.writer = "writer-2".into();
    fake.owner = Ok(OwnerWitness::Active);
    let result = run(&lifecycle, &fake);
    assert_eq!(result.items[0].disposition, Disposition::Unknown);
    pending(&result);
}

#[test]
fn dd009_s6_unknown_claim_never_reclaims_or_reopens() {
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).attempts[0].claim = Claim::Unknown;
    pending(&run(&lifecycle, &fake));
    for claim in [Claim::Applied, Claim::Relinquished, Claim::Lost] {
        roster(&mut fake).attempts[0].claim = claim;
        let result = run(&lifecycle, &fake);
        assert_eq!(result.items[0].disposition, Disposition::Quarantined);
        assert_eq!(result.destructive_effects, 0);
    }
    // Late exact applied readback must not resume even the matching current claim.
    roster(&mut fake).attempts[0].claim = Claim::Applied;
    roster(&mut fake).attempts[0].key = key(5, 2);
    roster(&mut fake).attempts[0].prepared.as_mut().unwrap().key = key(5, 2);
    assert_eq!(
        run(&lifecycle, &fake).items[0].disposition,
        Disposition::Quarantined
    );
}

#[test]
fn dd009_s6_eligibility_is_read_only() {
    let (lifecycle, fake) = fixture();
    let before = fake.roster.clone();
    let result = run(&lifecycle, &fake);
    assert!(result.items[0].would_be_eligible);
    assert_eq!(result.destructive_effects, 0);
    assert_eq!(fake.roster, before);
    match result.completion {
        Completion::Complete(receipt) => {
            assert_eq!(receipt.record().classification.mode, "quarantine_only");
            assert_eq!(receipt.record().classification.lifecycle, lifecycle);
            assert_eq!(receipt.record().classification.authority.base, "base");
            assert_eq!(
                receipt.record().classification.items[0].set_ids,
                ["old-set"]
            );
        }
        other => panic!("expected persisted receipt: {other:?}"),
    }
}

#[test]
fn dd009_s6_late_upload_is_debt_not_resurrection() {
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).attempts[0].late_upload = true;
    roster(&mut fake).observations[0].allocated_bytes = Ok(70);
    fake.sample.as_mut().unwrap().used = 70;
    let before = fake.roster.clone();
    let result = run(&lifecycle, &fake);
    assert!(result.items[0].cleanup_debt);
    assert!(!result.items[0].would_be_eligible);
    assert_eq!(result.items[0].charged_bytes, Ok(70));
    assert_eq!(result.items[0].disposition, Disposition::Quarantined);
    assert_eq!(fake.roster, before);
}

#[test]
fn dd009_s6_path_alias_and_superseded_files_are_unknown() {
    for provenance in [
        Provenance::Alias,
        Provenance::Reparse,
        Provenance::UntrustedParent,
        Provenance::LegacySuperseded,
    ] {
        let (lifecycle, mut fake) = fixture();
        roster(&mut fake).observations[0].provenance = provenance;
        let result = run(&lifecycle, &fake);
        pending(&result);
        assert!(
            result.items[0]
                .reasons
                .contains(&Unknown::Invalid("provenance"))
        );
    }
}

#[test]
fn dd009_s6_capacity_charges_retained_and_inflight() {
    let peak = Peak {
        additional_bytes: 20,
        inodes: 2,
    };
    let (_, fake) = fixture();
    assert!(reserve(&fake, &context(), "volume", peak.clone()).is_ok());
    assert!(reserve(&fake, &context(), "volume", peak.clone()).is_err());
    for bad in 0..9 {
        let (_, mut fake) = fixture();
        match bad {
            0 => fake.sample.as_mut().unwrap().used += 1,
            1 => fake.sample.as_mut().unwrap().reserved += 1,
            2 => fake.sample.as_mut().unwrap().used = u64::MAX,
            3 => fake.sample.as_mut().unwrap().available_bytes = 39,
            4 => fake.sample.as_mut().unwrap().available_inodes = 2,
            5 => fake.sample = Err(Unknown::Missing("measured profile")),
            6 => fake.sample.as_mut().unwrap().writer_profile = "stale".into(),
            7 => fake.sample.as_mut().unwrap().volume = "other-volume".into(),
            _ => fake.sample.as_mut().unwrap().overhead = u64::MAX,
        }
        assert!(reserve(&fake, &context(), "volume", peak.clone()).is_err());
        assert!(!fake.reserved.get(), "refuse before allocation/reservation");
    }
    struct ConcurrentCapacity {
        sample: std::sync::Mutex<CapacitySample>,
        both_sampled: std::sync::Barrier,
    }
    impl CapacityReservation for ConcurrentCapacity {
        fn sample(&self) -> Evidence<CapacitySample> {
            let sample = self.sample.lock().unwrap().clone();
            self.both_sampled.wait();
            Ok(sample)
        }
        fn reserve_atomic(&self, expected: &CapacitySample, peak: &Peak) -> Evidence<Reservation> {
            let mut sample = self.sample.lock().unwrap();
            if *sample != *expected {
                return Err(Unknown::Changed);
            }
            check_capacity(&sample, &sample.writer_profile, &sample.volume, peak)?;
            sample.reserved = sample
                .reserved
                .checked_add(peak.additional_bytes)
                .ok_or(Unknown::Capacity)?;
            sample.reserved_inodes = sample
                .reserved_inodes
                .checked_add(peak.inodes)
                .ok_or(Unknown::Capacity)?;
            sample.revision += 1;
            Ok(Reservation {
                id: "atomic-grant".into(),
                sample_revision: expected.revision,
                peak: peak.clone(),
            })
        }
    }
    let (_, fake) = fixture();
    let concurrent = ConcurrentCapacity {
        sample: std::sync::Mutex::new(fake.sample.unwrap()),
        both_sampled: std::sync::Barrier::new(2),
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(|| reserve(&concurrent, &context(), "volume", peak.clone()));
        let b = scope.spawn(|| reserve(&concurrent, &context(), "volume", peak.clone()));
        assert_eq!(
            [a.join().unwrap(), b.join().unwrap()]
                .iter()
                .filter(|result| result.is_ok())
                .count(),
            1
        );
    });
}

#[test]
fn dd009_s6_capacity_distinguishes_free_reserve_from_overhead_and_checks_overflow() {
    let peak = Peak {
        additional_bytes: 20,
        inodes: 2,
    };
    for case in [
        "free reserve exceeds available bytes",
        "overhead exceeds budget",
        "total overflow",
        "free required overflow",
        "inode overflow",
    ] {
        let (_, mut fake) = fixture();
        let sample = fake.sample.as_mut().unwrap();
        match case {
            "free reserve exceeds available bytes" => {
                sample.free_reserve = 11;
                sample.overhead = 10;
            }
            "overhead exceeds budget" => {
                sample.free_reserve = 10;
                sample.overhead = 11;
            }
            "total overflow" => sample.used = u64::MAX,
            "free required overflow" => sample.free_reserve = u64::MAX,
            "inode overflow" => sample.reserved_inodes = u64::MAX,
            _ => unreachable!(),
        }
        assert_eq!(
            reserve(&fake, &context(), "volume", peak.clone()),
            Err(Unknown::Capacity),
            "{case}"
        );
        assert!(
            !fake.reserved.get(),
            "{case}: must refuse before reservation"
        );
    }
}

#[test]
fn dd009_s6_seal_refuses_digest_only_readback_mismatch() {
    let (lifecycle, mut fake) = fixture();
    assert!(matches!(
        run(&lifecycle, &fake).completion,
        Completion::Complete(_)
    ));
    let stored = fake.record.borrow().clone().unwrap();
    let expected_digest = digest(&stored.classification);
    fake.corrupt_digest = true;
    let returned = fake.read_back(expected_digest).unwrap();
    assert_ne!(returned.digest, expected_digest);
    assert_eq!(returned.digest[0], expected_digest[0] ^ 1);
    assert_eq!(returned.digest[1..], expected_digest[1..]);
    assert_eq!(returned.classification, stored.classification);
    assert_eq!(returned.revision, 1);
    assert!(matches!(
        seal(&stored.classification, &fake, &fake),
        Err(Unknown::Persistence)
    ));
}

#[test]
fn dd009_s6_receipt_waits_for_durable_coverage() {
    for bad in 0..12 {
        let (mut lifecycle, mut fake) = fixture();
        match bad {
            0 => fake.write_fails = true,
            1 => fake.read_fails = true,
            2 => fake.corrupt_read = true,
            3 => lifecycle.reader = ReaderRequirement::Handoff(String::new()),
            4 => roster(&mut fake).attempts[0].effects_settled = Ok(false),
            5 => fake.changed.set(true),
            6 => fake.dependencies.roster_revision = 99,
            7 => roster(&mut fake).attempts[0].no_resume = false,
            8 => lifecycle.successor.context.lineage = "other".into(),
            9 => {
                fake.changed.set(true);
                fake.change_at = 2;
            }
            10 => lifecycle.reader = ReaderRequirement::NoReadersRequired(String::new()),
            _ => fake.dependencies.capacity_revision = 2,
        }
        pending(&run(&lifecycle, &fake));
    }
    let (mut lifecycle, fake) = fixture();
    lifecycle.reader = ReaderRequirement::NoReadersRequired("valid-no-reader-proof".into());
    assert!(matches!(
        run(&lifecycle, &fake).completion,
        Completion::Complete(_)
    ));
    let (lifecycle, mut fake) = fixture();
    fake.lost_response = true;
    assert!(matches!(
        run(&lifecycle, &fake).completion,
        Completion::Complete(_)
    ));
}

#[test]
fn dd009_s6_open_owner_blocks_eligibility_not_isolation() {
    let (lifecycle, mut fake) = fixture();
    fake.owner = Ok(OwnerWitness::OpenButIsolated);
    let result = run(&lifecycle, &fake);
    assert_eq!(result.items[0].disposition, Disposition::Quarantined);
    assert!(!result.items[0].would_be_eligible);
    assert!(matches!(result.completion, Completion::Complete(_)));
    roster(&mut fake).attempts[0].effects_settled = Ok(false);
    pending(&run(&lifecycle, &fake));
}

#[test]
fn dd009_s6_owner_witness_uses_retired_attempt_key_not_successor() {
    struct KeyedWitness {
        retired: AttemptKey,
        successor: AttemptKey,
        requested: RefCell<Vec<AttemptKey>>,
    }
    impl ProcessWitness for KeyedWitness {
        fn owner(&self, key: &AttemptKey) -> Evidence<OwnerWitness> {
            self.requested.borrow_mut().push(key.clone());
            if key == &self.retired {
                Ok(OwnerWitness::OpenButIsolated)
            } else if key == &self.successor {
                Ok(OwnerWitness::Closed)
            } else {
                Err(Unknown::Missing("keyed owner witness"))
            }
        }
    }
    let (lifecycle, fake) = fixture();
    let retired = fake.roster.as_ref().unwrap().attempts[0].key.clone();
    let witness = KeyedWitness {
        retired: retired.clone(),
        successor: lifecycle.successor.clone(),
        requested: RefCell::new(Vec::new()),
    };
    let result = assess(
        &lifecycle,
        Ports {
            inventory: &fake,
            authority: &fake,
            protection: &fake,
            witness: &witness,
            capacity: &fake,
            records: &fake,
        },
    );
    assert!(!result.items[0].would_be_eligible);
    assert!(
        result.items[0]
            .exclusions
            .contains(&Exclusion::OwnerNotClosed)
    );
    assert_eq!(*witness.requested.borrow(), vec![retired]);
    assert!(matches!(result.completion, Completion::Complete(_)));
}
