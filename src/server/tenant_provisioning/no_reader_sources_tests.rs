//! DD-009 E7, packet B's tests. Item 0 pins the scaffold: the sources, the
//! domain and the C4 verifier are `Unsupported`, and the C4 stage is a
//! closed type. Packet B replaces this with its red-first tests and
//! mutants (`dd009-e7-scope.md`).

use super::*;
use crate::server::{
    cloud_backup::fake::Memory,
    failover::operations::phase_two::lifecycle::suffix::qualification::{self, D9Candidate},
    tenant_provisioning::landed_fixture::Landed,
};
use serde_json::json;

#[test]
fn item0_the_no_reader_sources_scaffold_is_unsupported() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    assert!(matches!(
        lab.operations()
            .no_reader_sources(lab.objects(), lab.intent(), &owned),
        Err(no_readers::Outcome::Unsupported { .. })
    ));
    let coordination = Memory::default();
    assert!(matches!(
        lab.operations()
            .no_reader_domain(&coordination, lab.intent()),
        Err(no_readers::Outcome::Unsupported { .. })
    ));
}

#[test]
fn item0_the_c4_stage_is_closed_and_the_c4_verifier_is_unsupported() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let artifact = serde_json::to_value(&candidate.archive_target).unwrap();
    let seed = json!({"kind": "seed-preflight", "seed_intent": artifact, "seed_receipt": artifact});
    let suffix = json!({
        "kind": "suffix-live",
        "operation_id": "1".repeat(32),
        "attempt_id": "suffix",
        "fence": 3,
        "reservation": artifact,
        "custody_before": artifact,
        "custody_after": artifact,
        "route_history": artifact,
    });
    for stage in [&seed, &suffix] {
        let parsed: C4Stage = serde_json::from_value(stage.clone()).unwrap();
        assert_eq!(&serde_json::to_value(&parsed).unwrap(), stage);
    }
    let mut other = seed.clone();
    other["kind"] = json!("production");
    let mut extra = suffix.clone();
    extra["enabled"] = json!(true);
    for refused in [other, extra] {
        assert!(serde_json::from_value::<C4Stage>(refused).is_err());
    }

    let lab = Landed::new();
    let evidence = Memory::default();
    assert!(matches!(
        lab.operations().verify_campaign_c4(
            &evidence,
            &candidate.binding,
            &candidate.c4.foundation,
            &candidate.c4.foundation,
            C4Expected::SeedPreflight {
                coordination: &evidence
            },
        ),
        Err(no_readers::Outcome::Unsupported { .. })
    ));
}
