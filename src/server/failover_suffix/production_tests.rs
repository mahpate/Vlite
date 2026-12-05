//! DD-009 E7, lane I's tests. Item 0 pinned the scaffold. Lane I's
//! reservation context resolves the reservation T ran under from the
//! sealed `TransferPrepared` T's receipt names. It refuses (409
//! `transfer_refused`) each of:
//! - another receipt or target;
//! - a record T did not seal, or a forged seal;
//! - a missing, corrupt, foreign, re-generationed or superseded claim.
//!
//! A read that cannot settle now is 503 `transfer_indeterminate`.
//!
//! The composition and interleaving tests follow (`dd009-e7-scope.md`).

use crate::server::{
    ApiError,
    cloud_backup::{Cond, ObjectStore},
    failover::{
        api::TargetBinding,
        operations::phase_two::{
            lifecycle::{self, Stage},
            reservation_context::{SuffixReservation, resolve_suffix_reservation},
        },
    },
    tenant_provisioning::{Payload, landed_fixture::Landed},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const JOURNAL: &str = "ops/failover/";
const MAX: u64 = 1 << 20;

fn target(lab: &Landed) -> TargetBinding {
    let Payload::Transfer { target, .. } = &lab.intent().payload else {
        unreachable!("the fixture is a transfer")
    };
    target.clone()
}

fn resolve(
    lab: &Landed,
    target: &TargetBinding,
    receipt: &str,
) -> Result<SuffixReservation, ApiError> {
    let store: Arc<dyn ObjectStore> = lab.memory().clone();
    resolve_suffix_reservation(
        (store, JOURNAL.into()),
        lab.landed().phase_two_id(),
        target,
        receipt,
    )
}

/// The one reservation claim the transfer's phase two wrote.
fn claim(lab: &Landed) -> (String, Value) {
    let names = lab
        .memory()
        .list(&format!("{JOURNAL}failover-reservations/"))
        .unwrap();
    let [name] = names.as_slice() else {
        panic!("one claim: {names:?}")
    };
    let bytes = lab.memory().get(name, MAX).unwrap().bytes;
    (name.clone(), serde_json::from_slice(&bytes).unwrap())
}

fn replace(lab: &Landed, name: &str, bytes: &[u8]) {
    let etag = lab.memory().get(name, MAX).unwrap().etag;
    lab.memory().put(name, bytes, Cond::Match(&etag)).unwrap();
}

#[test]
fn lane_i_resolves_the_reservation_t_ran_under() {
    let lab = Landed::new();
    let (name, record) = claim(&lab);
    let resolved = resolve(&lab, &target(&lab), lab.landed().receipt()).unwrap();
    assert_eq!(resolved.reservation_id(), name);
    assert_eq!(
        Some(resolved.generation()),
        record["reservation"]["generation"].as_u64()
    );
    assert_eq!(
        record["reservation"]["target"],
        serde_json::to_value(target(&lab)).unwrap()
    );
}

#[test]
fn lane_i_refuses_another_receipt_or_target() {
    let lab = Landed::new();
    assert_refused(resolve(&lab, &target(&lab), &"0".repeat(64)));
    let mut other = target(&lab);
    other.target_id = "other".into();
    assert_refused(resolve(&lab, &other, lab.landed().receipt()));
    let mut other = target(&lab);
    other.lifecycle_generation = (other.lifecycle_generation.0 + 1).into();
    assert_refused(resolve(&lab, &other, lab.landed().receipt()));
    // Nothing above was a write: the authentic inputs still resolve.
    assert!(resolve(&lab, &target(&lab), lab.landed().receipt()).is_ok());
}

/// A record T did not seal, under its own exact digest: the dispatched
/// `Reconciling` record the seal replaced (one operation generation
/// earlier, indeterminate, no terminal). The stage reader accepts it as
/// dispatched, so only the resolver's own sealed check refuses it.
#[test]
fn lane_i_refuses_a_record_t_did_not_seal() {
    let lab = Landed::new();
    let name = format!(
        "{JOURNAL}failover-operations/{}.json",
        lab.landed().phase_two_id()
    );
    let mut record: Value =
        serde_json::from_slice(&lab.memory().get(&name, MAX).unwrap().bytes).unwrap();
    let generation: u64 = record["status"]["operation_generation"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    record["status"]["operation_generation"] = (generation - 1).to_string().into();
    record["status"]["phase"] = "reconciling".into();
    record["status"]["indeterminate"] = true.into();
    record["status"]["terminal"] = Value::Null;
    record["execution"]["terminal_digest"] = Value::Null;
    let bytes = serde_json::to_vec(&record).unwrap();
    replace(&lab, &name, &bytes);
    let intent = lab.intent();
    let store: Arc<dyn ObjectStore> = lab.memory().clone();
    assert_eq!(
        lifecycle::stage(
            store,
            JOURNAL,
            &intent.principal,
            &intent.operation_id,
            &target(&lab)
        )
        .unwrap(),
        Stage::Dispatched
    );
    let digest = format!("{:x}", Sha256::digest(&bytes));
    assert_refused(resolve(&lab, &target(&lab), &digest));
}

/// A `TransferPrepared` record whose seal does not verify, under its own
/// exact digest: only the journal's record validation refuses it.
#[test]
fn lane_i_refuses_a_forged_seal() {
    let lab = Landed::new();
    let name = format!(
        "{JOURNAL}failover-operations/{}.json",
        lab.landed().phase_two_id()
    );
    let mut record: Value =
        serde_json::from_slice(&lab.memory().get(&name, MAX).unwrap().bytes).unwrap();
    assert_eq!(record["status"]["phase"], "transfer_prepared");
    record["execution"]["terminal_digest"] = "0".repeat(64).into();
    let bytes = serde_json::to_vec(&record).unwrap();
    replace(&lab, &name, &bytes);
    let digest = format!("{:x}", Sha256::digest(&bytes));
    assert_refused(resolve(&lab, &target(&lab), &digest));
}

fn assert_refused(result: Result<SuffixReservation, ApiError>) {
    let error = result.unwrap_err();
    assert_eq!(
        (error.status.as_u16(), error.code),
        (409, "transfer_refused")
    );
}

/// A read that cannot settle now is indeterminate, never a refusal or a
/// reservation; nothing was written, so the authentic inputs then resolve.
#[test]
fn lane_i_an_unreadable_record_or_claim_is_indeterminate() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    for (op, needle) in [
        (Op::Get, "failover-operations/"),
        (Op::List, "failover-reservations/"),
        (Op::Get, "failover-reservations/"),
    ] {
        let lab = Landed::new();
        lab.memory().fault(op, needle, Fault::Before, 0, 1);
        let error = resolve(&lab, &target(&lab), lab.landed().receipt()).unwrap_err();
        assert_eq!(
            (error.status.as_u16(), error.code),
            (503, "transfer_indeterminate"),
            "{op:?} {needle}"
        );
        assert!(resolve(&lab, &target(&lab), lab.landed().receipt()).is_ok());
    }
}

#[test]
fn lane_i_refuses_a_missing_corrupt_foreign_or_superseded_claim() {
    type Tamper = fn(&Landed, &str, Value);
    let cases: [(&str, Tamper); 5] = [
        ("missing", |lab, name, _| lab.memory().delete(name).unwrap()),
        ("corrupt", |lab, name, _| replace(lab, name, b"{")),
        ("foreign", |lab, name, mut record| {
            record["reservation"]["owner"] = "another-attempt".into();
            replace(lab, name, &serde_json::to_vec(&record).unwrap());
        }),
        ("regenerationed", |lab, name, mut record| {
            let generation = record["reservation"]["generation"].as_u64().unwrap();
            record["reservation"]["generation"] = (generation + 1).into();
            replace(lab, name, &serde_json::to_vec(&record).unwrap());
        }),
        ("superseded", |lab, name, mut record| {
            let generation = record["reservation"]["generation"].as_u64().unwrap();
            record["reservation"]["generation"] = (generation + 1).into();
            let newer = format!(
                "{}{:020}.json",
                name.strip_suffix(&format!("{generation:020}.json"))
                    .unwrap(),
                generation + 1
            );
            lab.memory()
                .put(&newer, &serde_json::to_vec(&record).unwrap(), Cond::Create)
                .unwrap();
        }),
    ];
    for (case, tamper) in cases {
        let lab = Landed::new();
        let (name, record) = claim(&lab);
        tamper(&lab, &name, record);
        let error = resolve(&lab, &target(&lab), lab.landed().receipt()).unwrap_err();
        assert_eq!(
            (error.status.as_u16(), error.code),
            (409, "transfer_refused"),
            "{case}"
        );
    }
}

/// Item 8 (S3's review L5): every refusal of the successor's strict
/// enrollment keeps custody (K's Pending), and its category tells a
/// definitive refusal (`Invalid`, which E5 logs at warn) from a moved
/// enrollment (`Changed`) and one that cannot be read now (`Unreadable`).
#[test]
fn item8_enrollment_refusals_are_pending_in_their_own_category() {
    use axum::http::StatusCode;
    let cases = [
        (
            409,
            "reader_enrollment_stale",
            "strict enrollment evidence moved",
            "Changed",
        ),
        (
            503,
            "writer_authority_unavailable",
            "the store is unavailable",
            "Unreadable",
        ),
        (
            503,
            "writer_authority_missing",
            "the writer authority is missing",
            "Unreadable",
        ),
        (
            409,
            "reader_enrollment_unproven",
            "claim receipt unavailable",
            "Unreadable",
        ),
        (
            409,
            "reader_enrollment_unproven",
            "first-head receipt unavailable",
            "Unreadable",
        ),
        (
            409,
            "reader_enrollment_unproven",
            "strict enrollment requires a Serving claim",
            "Invalid",
        ),
        (
            409,
            "reader_enrollment_unproven",
            "invalid claim receipt",
            "Invalid",
        ),
        (
            409,
            "reader_profile_mismatch",
            "strict enrollment requires disposable-v1",
            "Invalid",
        ),
        (
            502,
            "writer_authority_invalid",
            "the writer authority record is invalid",
            "Invalid",
        ),
    ];
    for (status, code, message, category) in cases {
        let error = ApiError::new(StatusCode::from_u16(status).unwrap(), code, message);
        let super::PortError::Pending(reason) = super::enrollment_pending(&error) else {
            panic!("{code} ({message}): custody is kept")
        };
        assert_eq!(reason.category, category, "{code} ({message})");
        assert!(reason.subject.contains(code), "{code}: {}", reason.subject);
    }
}
