/// S2 owner review repro (V2-1): a custody that follows amendment 3's
/// stated contract (`check` accepts exactly a lifecycle `expected_lifecycle`
/// returned in this invocation) refuses the seal's custody check, because
/// no round exists before `rounds()`.
#[test]
fn owner_repro_amendment_3_custody_refuses_the_seal_before_any_round() {
    struct Source(std::sync::Arc<Memory>, u64);
    impl MembershipSource for Source {
        fn membership(&self) -> Evidence<Membership<'_>> {
            Membership::open(self.0.as_ref(), "authority/", self.1)
                .map_err(|_| Unknown::Invalid("test membership"))
        }
    }
    struct Faithful {
        held: Lifecycle,
        returned: std::sync::Mutex<Vec<Lifecycle>>,
    }
    impl RecordOwnership for Faithful {
        fn check(&self, lifecycle: &Lifecycle) -> Evidence<()> {
            if self.returned.lock().unwrap().contains(lifecycle) {
                Ok(())
            } else {
                Err(Unknown::Changed)
            }
        }
    }
    impl SuffixCustody for Faithful {
        fn expected_lifecycle(
            &self,
            _: &contract::SuffixIdentity,
            round: &contract::VolumeRoundRef,
            _: &closure::ResolvedClosure,
        ) -> Evidence<Lifecycle> {
            let mut lifecycle = self.held.clone();
            lifecycle.round.clone_from(&round.round);
            self.returned.lock().unwrap().push(lifecycle.clone());
            Ok(lifecycle)
        }
    }
    let lifecycle = classification().lifecycle;
    let mut identity = identity();
    identity.operation_id.clone_from(&lifecycle.operation);
    identity.lifecycle_generation = lifecycle.generation;
    identity.fence = lifecycle.fence;
    identity.reservation_id.clone_from(&lifecycle.reservation);
    identity.reservation_generation = lifecycle.reservation_generation;
    identity
        .transfer_receipt
        .clone_from(&lifecycle.transfer_digest);
    let epoch = lifecycle.successor.epoch - 1;
    let outcome = |custody: std::sync::Arc<dyn SuffixCustody>| {
        let memory = std::sync::Arc::new(Memory::default());
        let adapter = ClassificationAdapter::new(
            std::sync::Arc::new(Source(memory, epoch)),
            custody,
            lifecycle.clone(),
            123,
        );
        match adapter.rounds(&identity) {
            Err(PortError::Pending(reason)) => format!("{} {}", reason.category, reason.subject),
            Err(_) => "refused".to_owned(),
            Ok(rounds) => format!("{} rounds", rounds.len()),
        }
    };
    let faithful = outcome(std::sync::Arc::new(Faithful {
        held: lifecycle.clone(),
        returned: std::sync::Mutex::new(Vec::new()),
    }));
    let double = outcome(std::sync::Arc::new(LiveCustody {
        expected: lifecycle.clone(),
        held: true.into(),
    }));
    eprintln!("amendment-3 custody: {faithful}");
    eprintln!("round-blind test double: {double}");
    assert!(faithful.starts_with("Changed"), "{faithful}");
    assert!(double.contains("membership unwired"), "{double}");
}