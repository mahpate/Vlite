//! DD-009 E7, packet V's tests. Item 0 pins the scaffold: the classification
//! port and the round sources refuse. Packet V replaces this with its
//! red-first tests and mutants (`dd009-e7-scope.md`).

use super::*;

fn identity() -> contract::SuffixIdentity {
    contract::SuffixIdentity {
        tenant: "0".repeat(32),
        operation_id: "1".repeat(32),
        phase_two_id: "2".repeat(64),
        request_digest: "3".repeat(64),
        target_digest: "4".repeat(64),
        authority_store_id: "store".into(),
        authority_prefix: "authority/".into(),
        lifecycle_generation: 1,
        attempt: "attempt".into(),
        fence: 1,
        reservation_id: "reservation".into(),
        reservation_generation: 1,
        transfer_receipt: "5".repeat(64),
        context_digest: "6".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

#[test]
fn item0_the_classification_and_round_scaffolds_refuse() {
    assert!(matches!(
        ClassificationAdapter::unwired().rounds(&identity()),
        Err(PortError::Refused(error)) if error.code == "qualification_missing"
    ));
    let sources = RoundSources::unwired();
    let missing = Some(Unknown::Missing(UNWIRED));
    assert_eq!(sources.roster().err(), missing);
    assert_eq!(sources.authority().err(), missing);
    assert_eq!(sources.dependencies().err(), missing);
    assert_eq!(sources.protections().err(), missing);
}
