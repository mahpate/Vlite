//! Decision 41 section 1.4: [`acceptance_provenance`] under S3's option A.
//! The revocation marker's name is derived here from W5's frozen layout,
//! independently of the reader.

use super::*;
use crate::server::{
    cloud_backup::fake::{Fault, Memory, Op},
    failover::operations::phase_two::lifecycle::suffix::qualification::{self, acceptance_key},
};

const EVIDENCE: &str = "s8-evidence/run-0123456789ab/";
const RG: &str =
    "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";

/// G's candidate fixture's binding, in the S8 campaign's resource group (as
/// G's `scoped_candidate` makes it).
fn binding() -> CampaignBinding {
    let mut binding: CampaignBinding =
        serde_json::from_value(qualification::tests::candidate()["binding"].clone()).unwrap();
    binding.resource_group_id = RG.into();
    binding.subscription_id = "82506e98-9fdb-41f5-ab67-031005041a26".into();
    for (workload, name) in [
        (&mut binding.principals.drv, "drv"),
        (&mut binding.principals.gw, "gw"),
        (&mut binding.principals.w0, "w0"),
    ] {
        workload.resource_id =
            format!("{RG}/providers/microsoft.managedidentity/userassignedidentities/{name}");
    }
    binding
}

/// The same campaign at another run: another acceptance key.
fn other_run() -> CampaignBinding {
    let mut other = binding();
    other.run_id = "0123456789ac".into();
    other
}

/// G's name for `binding`'s acceptance: its key under the operations root.
fn name(binding: &CampaignBinding) -> String {
    format!(
        "{}{}",
        binding.scope.operations.prefix,
        acceptance_key(binding).unwrap()
    )
}

/// The 64-hex stem of `binding`'s acceptance key, `dd009-d9/acceptances/{h}.json`.
fn stem(binding: &CampaignBinding) -> String {
    let key = acceptance_key(binding).unwrap();
    let stem = key
        .strip_prefix("dd009-d9/acceptances/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .unwrap()
        .to_owned();
    assert!(
        stem.len() == 64
            && stem
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    stem
}

/// W5's revocation marker for `binding`'s acceptance.
fn marker(binding: &CampaignBinding) -> String {
    format!("{EVIDENCE}control/v1/revoked/{}.json", stem(binding))
}

fn check(binding: &CampaignBinding, name: &str, evidence: &Memory) -> Result<(), ApiError> {
    acceptance_provenance(binding, name, evidence, EVIDENCE)
}

#[track_caller]
fn refused(result: Result<(), ApiError>, check: &str, case: &str) {
    let error = result.expect_err(case);
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "qualification_missing"),
        "{case}: {}",
        error.message
    );
    assert!(error.message.contains(check), "{case}: {}", error.message);
}

#[test]
fn provenance_accepts_the_unrevoked_acceptance_at_its_key_under_the_operations_root() {
    let binding = binding();
    check(&binding, &name(&binding), &Memory::default())
        .expect("an unrevoked acceptance at its key qualifies");
}

#[test]
fn provenance_refuses_an_acceptance_revoked_by_its_w5_marker() {
    let binding = binding();
    for (case, bytes) in [("a marker", &b"{}"[..]), ("an empty marker", b"")] {
        let evidence = Memory::default();
        evidence.set_raw(&marker(&binding), bytes);
        refused(
            check(&binding, &name(&binding), &evidence),
            "acceptance is revoked",
            case,
        );
    }
}

#[test]
fn provenance_only_this_acceptances_marker_revokes_it() {
    let binding = binding();
    let key = acceptance_key(&binding).unwrap();
    let stem = stem(&binding);
    let evidence = Memory::default();
    for decoy in [
        marker(&other_run()),
        format!("control/v1/revoked/{stem}.json"),
        format!("{EVIDENCE}control/v1/revoked/{stem}"),
        format!("{EVIDENCE}control/v1/revoked/{key}"),
    ] {
        evidence.set_raw(&decoy, b"{}");
    }
    check(&binding, &name(&binding), &evidence)
        .expect("markers of another acceptance or at another name do not revoke this one");
}

#[test]
fn provenance_an_unreadable_marker_refuses() {
    let binding = binding();
    for case in ["unknown", "failed", "over the bound"] {
        let evidence = Memory::default();
        match case {
            "unknown" => evidence.fault(Op::Get, "control/v1/revoked/", Fault::Before, 0, 1),
            "failed" => evidence.fault(Op::Get, "control/v1/revoked/", Fault::Refuse, 0, 1),
            _ => evidence.set_raw(&marker(&binding), &vec![b' '; 64 * 1024 + 1]),
        }
        refused(
            check(&binding, &name(&binding), &evidence),
            "acceptance revocation marker is unreadable",
            case,
        );
    }
}

#[test]
fn provenance_refuses_a_name_that_is_not_the_bindings_key_under_the_operations_root() {
    let binding = binding();
    let key = acceptance_key(&binding).unwrap();
    let root = &binding.scope.operations.prefix;
    for (case, named) in [
        ("the bare key", key.clone()),
        ("another root", format!("control/other-operations/{key}")),
        (
            "the authority root",
            format!("{}{key}", binding.scope.authority.prefix),
        ),
        ("a nested root", format!("{root}nested/{key}")),
        ("a longer name", format!("{root}{key}.bak")),
        ("another run's acceptance", name(&other_run())),
    ] {
        refused(
            check(&binding, &named, &Memory::default()),
            "acceptance is not the binding's key under the trusted operations root",
            case,
        );
    }
}

#[test]
fn provenance_an_empty_evidence_prefix_roots_the_marker_at_the_container_root() {
    // Readers keep accepting "" (F.5's erratum), the container's root.
    let binding = binding();
    let at_root = format!("control/v1/revoked/{}.json", stem(&binding));
    assert_eq!(revocation_marker("", &binding).unwrap(), at_root);
    let evidence = Memory::default();
    let verify = |evidence: &Memory| acceptance_provenance(&binding, &name(&binding), evidence, "");
    verify(&evidence).expect("no marker at the container's root");
    evidence.set_raw(&marker(&binding), b"{}");
    verify(&evidence).expect("a marker under another prefix does not revoke");
    evidence.set_raw(&at_root, b"{}");
    refused(
        verify(&evidence),
        "acceptance is revoked",
        "a marker at the container's root",
    );
}

#[test]
fn provenance_the_s8_evidence_prefix_roots_the_marker_under_s8() {
    // F.5 as amended by its erratum: the S8 harness's per-run evidence target
    // has the prefix "s8/", since Target::validate refuses "".
    let binding = binding();
    let other = stem(&other_run());
    let stem = stem(&binding);
    let under_s8 = format!("s8/control/v1/revoked/{stem}.json");
    assert_eq!(revocation_marker("s8/", &binding).unwrap(), under_s8);
    let verify =
        |evidence: &Memory| acceptance_provenance(&binding, &name(&binding), evidence, "s8/");
    let evidence = Memory::default();
    verify(&evidence).expect("no marker under s8/");
    for decoy in [
        format!("control/v1/revoked/{stem}.json"),
        marker(&binding),
        format!("s8/s8/control/v1/revoked/{stem}.json"),
        format!("s8control/v1/revoked/{stem}.json"),
        format!("S8/control/v1/revoked/{stem}.json"),
        format!("s8/control/v1/revoked/{stem}"),
        format!("s8/control/v1/revoked/{other}.json"),
    ] {
        evidence.set_raw(&decoy, b"{}");
    }
    verify(&evidence).expect("only a marker at exactly s8/control/v1/revoked/{h}.json revokes");
    evidence.set_raw(&under_s8, b"{}");
    refused(
        verify(&evidence),
        "acceptance is revoked",
        "a marker under s8/",
    );
}

#[test]
fn provenance_refuses_an_evidence_prefix_that_cannot_root_the_marker() {
    let binding = binding();
    for prefix in ["s8-evidence/run-0123456789ab", "s8-evidence"] {
        refused(
            acceptance_provenance(&binding, &name(&binding), &Memory::default(), prefix),
            "acceptance evidence prefix must be empty or end with /",
            prefix,
        );
    }
}
