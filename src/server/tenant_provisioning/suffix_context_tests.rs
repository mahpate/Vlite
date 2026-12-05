//! DD-009 E7 item 8 (D3, lane I; `dd009-e7-scope.md` section 16):
//! `production::run` end to end over S2's world (`suffix_world.rs`), every
//! production port composed: R's handoff and route, S's startup, A's
//! admission, K's replay over B's ABSENT authorization, and V's
//! classification. Each test resolves the context and the expected startup
//! context exactly as the qualified runner does, under G's measurement of
//! the successor's registered context.

use super::world::{MEASUREMENT_PROFILE, World};
use super::*;
use crate::server::{
    cloud_backup::{
        ObjectStore,
        fake::{Fault, Memory, Op},
        sha_hex,
    },
    failover::operations::phase_two::lifecycle::suffix::{
        SuffixPending, contract, driver::PortError,
    },
    image_quarantine::MeasurementProfile,
    reader_apply::enrollment,
    tenant_provisioning::trusted_invocation::ClaimedInvocation,
    writer_authority::image::membership::Membership,
    writer_fence::admission_record::admission_name,
};
use crate::test_globals::{Logged, logged};
use log::Level;
use serde_json::{Value, json};

const CONTROL_STATE: &str = "control/state.json";

/// G's qualification of the world's successor: its registered measurement.
fn qualification(w: &World) -> VerifiedSuffixQualification {
    VerifiedSuffixQualification::for_test(MeasurementProfile {
        measurement_profile_id: MEASUREMENT_PROFILE.into(),
        capacity_profile_digest: w.capacity_profile_digest().into(),
    })
}

/// The identity context and the expected startup context the qualified
/// runner resolves for `claimed`.
fn resolved(
    w: &World,
    claimed: &ClaimedInvocation,
) -> Result<(IdentityContext, image_quarantine::Context), ApiError> {
    let ops = w.ops();
    let qualification = qualification(w);
    let held = claimed.held();
    let (intent, landed) = (held.intent(), held.landed());
    let Payload::Transfer { target, .. } = &intent.payload else {
        unreachable!("the world's operation is a transfer")
    };
    let reservation = resolve_suffix_reservation(
        transfer::journal(ops),
        landed.phase_two_id(),
        target,
        landed.receipt(),
    )?;
    let context = ops.suffix_context(intent, landed, &reservation, &qualification)?;
    let startup = startup_context(intent, landed, &qualification)?;
    Ok((context, startup))
}

/// `production::run` of `claimed` toward `route`, with the identity context
/// and the expected startup context the qualified runner resolves.
fn run_to(
    w: &World,
    claimed: &ClaimedInvocation,
    route: &control_state::Route,
) -> Result<SuffixResult, ApiError> {
    let (context, startup) = resolved(w, claimed)?;
    production::run(
        w.ops(),
        claimed,
        &context,
        &startup,
        &qualification(w),
        route,
    )
}

/// `production::run` of `claimed` toward the world's successor route.
fn run(w: &World, claimed: &ClaimedInvocation) -> Result<SuffixResult, ApiError> {
    run_to(w, claimed, &w.route())
}

fn pending(reason: &'static str) -> SuffixResult {
    SuffixResult::Pending(SuffixPending { reason })
}

const EVIDENCE_PENDING: &str = "suffix evidence pending";
const EFFECT_UNRESOLVED: &str = "suffix effect unresolved";

/// E5's journal through V's classification of the predecessor's volume.
const TO_CLASSIFICATION: [&str; 10] = [
    "LandedBound",
    "HandoffConfirmed",
    "ClaimObserved",
    "FirstHeadObserved",
    "AdmissionConfirmed",
    "ReaderPlanPrepared",
    "RouteObserved",
    "ReaderClosed",
    "RoundClosed",
    "PendingClassification",
];

fn event_name(event: &contract::SuffixEvent) -> &'static str {
    use contract::SuffixEvent as E;
    match event {
        E::LandedBound { .. } => "LandedBound",
        E::HandoffConfirmed { .. } => "HandoffConfirmed",
        E::ClaimObserved { .. } => "ClaimObserved",
        E::FirstHeadObserved { .. } => "FirstHeadObserved",
        E::AdmissionConfirmed { .. } => "AdmissionConfirmed",
        E::ReaderPlanPrepared { .. } => "ReaderPlanPrepared",
        E::RouteObserved { .. } => "RouteObserved",
        E::ReaderClosed { .. } => "ReaderClosed",
        E::RoundClosed { .. } => "RoundClosed",
        E::PendingClassification { .. } => "PendingClassification",
        E::QuarantineCommitted { .. } => "QuarantineCommitted",
        E::CompletionResolved { .. } => "CompletionResolved",
        E::SealPrepared { .. } => "SealPrepared",
    }
}

/// Every suffix event of the world's transfer, in journal order.
fn journal(w: &World, claimed: &ClaimedInvocation) -> Vec<contract::SuffixEvent> {
    w.ops()
        .read_suffix_events(&claimed.held().intent().operation_id)
        .unwrap()
        .events
        .into_iter()
        .map(|payload| payload.event)
        .collect()
}

/// The names of the events `attempt` journaled, in order.
fn events(w: &World, claimed: &ClaimedInvocation, attempt: &str) -> Vec<&'static str> {
    journal(w, claimed)
        .iter()
        .filter(|event| event.identity().attempt == attempt)
        .map(event_name)
        .collect()
}

/// The guard beside the authority pair's record, as stored.
fn guard(w: &World, claimed: &ClaimedInvocation) -> Value {
    let prefix = &claimed.invocation().authority().scope().prefix;
    let name = format!("{prefix}{}", super::super::guard::OBJECT);
    serde_json::from_slice(&w.authority().raw(&name).expect("the guard is stored")).unwrap()
}

/// The control state, as stored.
fn control(w: &World) -> Value {
    serde_json::from_slice(&w.control().raw(CONTROL_STATE).unwrap()).unwrap()
}

/// The resource owner `claimed`'s grant names, as the guard and the control
/// state store it.
fn owner(claimed: &ClaimedInvocation, attempt: &str) -> Value {
    let held = claimed.held();
    let (snapshot, _) = held.objects().read().unwrap();
    let generation = snapshot
        .lifecycle(&held.intent().tenant_id)
        .unwrap()
        .generation;
    json!({
        "operation_id": held.intent().operation_id,
        "lifecycle_generation": generation,
        "attempt": attempt,
        "fence": held.owned().fence_generation(),
    })
}

/// Custody: the slot is still the transfer's reservation, nothing is
/// terminal, and the guard is write-enabled under `owner`, never released.
fn assert_custody(w: &World, claimed: &ClaimedInvocation, owner: &Value, what: &str) {
    let held = claimed.held();
    let (intent, tenant) = (held.intent(), &held.intent().tenant_id);
    let (snapshot, _) = held.objects().read().unwrap();
    assert!(
        matches!(
            snapshot.lifecycle(tenant).map(|entry| &entry.slot),
            Some(super::super::Slot::Reserved { operation_id, .. })
                if *operation_id == intent.operation_id
        ),
        "{what}: the slot stays the transfer's reservation"
    );
    assert!(
        w.ops().terminal(&intent.operation_id).unwrap().is_none(),
        "{what}: nothing is terminal"
    );
    let guard = guard(w, claimed);
    assert_eq!(
        (&guard["state"], &guard["suffix_owner"]),
        (&json!("write_enabled"), owner),
        "{what}: the guard is held under the grant's owner"
    );
    assert_eq!(
        control(w)["suffix_fences"],
        json!([{"tenant": tenant, "owner": owner}]),
        "{what}: the control state's suffix fence is the grant's"
    );
}

/// The tenant's route in the directory, if any.
fn published(claimed: &ClaimedInvocation) -> Option<control_state::Route> {
    let held = claimed.held();
    let (snapshot, _) = held.objects().read().unwrap();
    snapshot.record_for(&held.intent().tenant_id).cloned()
}

/// The successor's admission record in the authority pair.
fn admission(claimed: &ClaimedInvocation) -> String {
    let (_, prefix) = claimed.invocation().sets().coordination();
    admission_name(&prefix, claimed.held().landed().epoch())
}

/// K3's reader-closure ledger heads in the authority's coordination store,
/// as stored: name, bytes and revision.
fn k3_heads(w: &World) -> Vec<(String, Vec<u8>, String)> {
    let store = w.authority();
    store
        .names()
        .into_iter()
        .filter(|name| name.contains("reader-closures/") && name.ends_with("/head.json"))
        .map(|name| {
            let blob = store.get(&name, 1 << 20).unwrap();
            (name, blob.bytes, blob.etag)
        })
        .collect()
}

/// The one K3 ledger's owner, as stored.
fn k3_owner(w: &World) -> Value {
    let heads = k3_heads(w);
    let [(_, bytes, _)] = &heads[..] else {
        panic!("one K3 ledger: {heads:?}")
    };
    serde_json::from_slice::<Value>(bytes).unwrap()["owner"].clone()
}

/// E5's K3 owner for `claimed`'s grant and `attempt` (the driver's `owner`).
fn grant_k3_owner(claimed: &ClaimedInvocation, attempt: &str) -> Value {
    let held = claimed.held();
    let digest = serde_json::to_vec(&(&held.intent().operation_id, attempt)).unwrap();
    json!({
        "owner_digest": sha_hex(&digest),
        "fence": held.owned().fence_generation(),
    })
}

/// Runs `f` once, just before the `n`th (from 0) `op` from now on `memory`
/// whose name contains `needle`.
fn before_nth(
    memory: &Arc<Memory>,
    op: Op,
    needle: &str,
    n: usize,
    f: impl FnOnce() + Send + 'static,
) {
    if n == 0 {
        memory.hook(op, needle, f);
        return;
    }
    let (next, needle_owned) = (memory.clone(), needle.to_owned());
    memory.hook(op, needle, move || {
        before_nth(&next, op, &needle_owned, n - 1, f)
    });
}

/// Runs `f` once, just before E5 journals ReaderPlanPrepared (its sixth
/// suffix event): after E5 read the startup and the admission and K3
/// prepared its plan, and before R reads or publishes the route.
fn before_the_plan(w: &World, f: impl FnOnce() + Send + 'static) {
    before_nth(w.control(), Op::Put, "suffix-events/", 5, f);
}

/// Faults R's route publication: the control-state CAS, the first
/// control-state write after the publication's provenance link
/// (`control/state.json.transfer-history/…`).
fn fault_publication(w: &World, fault: Fault) {
    let control = w.control().clone();
    before_the_plan(w, move || {
        control.fault(Op::Put, CONTROL_STATE, fault, 1, 1)
    });
}

/// Item 8 (D3): over the started world, a qualified production run drives
/// E5 from T to V's classification over every production port:
/// - R's handoff and route fence the guard and the control state under the
///   grant's owner;
/// - S observes the successor's claim and A its first head and admission,
///   at T's epoch;
/// - K binds the successor's strict enrollment at T and B's ABSENT
///   authorization, and prepares and closes its reader plan;
/// - R publishes exactly the frozen successor route, under the fresh
///   plan digest;
/// - V classifies E's one predecessor volume, which is pending.
///
/// The run is Pending, and custody holds (I3): nothing seals or releases.
#[test]
fn d3_a_qualified_run_drives_e5_from_t_to_classification() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    assert_eq!(published(&claimed), None, "unrouted before the suffix");
    let result = run(&w, &claimed);
    let journal = journal(&w, &claimed);
    assert_eq!(
        events(&w, &claimed, "suffix"),
        TO_CLASSIFICATION,
        "result {result:?}; journal {journal:#?}"
    );
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "classification");
    assert_eq!(
        published(&claimed),
        Some(w.route()),
        "R published exactly the frozen route"
    );
    let rounds: Vec<_> = journal
        .iter()
        .filter_map(|event| match event {
            contract::SuffixEvent::RoundClosed { round, .. } => Some(round.volume.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(rounds, ["predecessor-volume"], "V's round is E's volume");
    // V sealed E's membership (the epoch before the successor's) under the
    // grant, at the invocation's clock, and only producer 4 is missing.
    let held = claimed.held();
    let epoch = held.landed().epoch();
    let (store, prefix) = claimed.invocation().sets().coordination();
    let sealed = Membership::open(store.as_ref(), &prefix, epoch - 1)
        .unwrap()
        .sealed()
        .expect("E's membership is sealed");
    assert_eq!(
        (
            sealed.epoch,
            sealed.seal.operation_id.as_str(),
            sealed.seal.fence,
            sealed.seal.successor_epoch,
            sealed.seal.sealed_unix_ms,
        ),
        (
            epoch - 1,
            held.intent().operation_id.as_str(),
            held.owned().fence_generation(),
            epoch,
            claimed.invocation().now_unix_ms().unwrap(),
        )
    );
    let reasons: Vec<_> = journal
        .iter()
        .filter_map(|event| match event {
            contract::SuffixEvent::PendingClassification { pending, .. } => {
                Some(pending.reasons.clone())
            }
            _ => None,
        })
        .collect();
    assert!(
        matches!(&reasons[..], [reasons] if reasons.len() == 1
            && reasons[0].category == "Missing"
            && reasons[0].subject.starts_with("V: no exact root observation for member ")
            && reasons[0].subject.contains(" on predecessor-volume (producer 4)")),
        "only V's producer 4 is missing: {reasons:#?}"
    );
}

/// Item 8 (D3): the same invocation run again resumes over the journal and
/// K3's closed plan: it re-verifies every step against fresh evidence,
/// appends nothing and publishes nothing new.
///
/// S3's review L2: K's resume takes K3 over, so E5's resume and R's plan
/// digest each commit K3's ledger again. Those writes stay idempotent and
/// fenced: the ledger is the grant's (E5's owner at the grant's fence), and
/// a rerun leaves its bytes as they were.
#[test]
fn d3_a_rerun_resumes_without_new_effects() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(
        k3_owner(&w),
        grant_k3_owner(&claimed, "suffix"),
        "K3 is the grant's"
    );
    let (journal_before, control_before) = (journal(&w, &claimed), control(&w));
    let (guard_before, k3_before) = (guard(&w, &claimed), k3_heads(&w));
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(journal(&w, &claimed), journal_before, "nothing appended");
    assert_eq!(
        control(&w),
        control_before,
        "the control state is as it was"
    );
    assert_eq!(guard(&w, &claimed), guard_before, "the guard is as it was");
    let bytes = |heads: Vec<(String, Vec<u8>, String)>| -> Vec<(String, Vec<u8>)> {
        heads
            .into_iter()
            .map(|(name, bytes, _)| (name, bytes))
            .collect()
    };
    assert_eq!(bytes(k3_heads(&w)), bytes(k3_before), "K3 is as it was");
}

/// Item 8 (D3, section 1 rule 5: two resumers): a second claim takes over
/// at the next fence. Its run fences the guard and the control state under
/// its own owner and resumes K3's plan to the same classification. The
/// fenced attempt can no longer act: its run refuses and changes nothing.
#[test]
fn d3_a_takeover_fences_the_previous_attempt_out() {
    let w = World::new();
    let first = w.claimed("suffix");
    assert_eq!(run(&w, &first).unwrap(), pending(EVIDENCE_PENDING));
    let second = w.claimed("suffix-2");
    let result = run(&w, &second);
    assert_eq!(
        events(&w, &second, "suffix-2"),
        TO_CLASSIFICATION,
        "result {result:?}; journal {:#?}",
        journal(&w, &second)
    );
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    let owner2 = owner(&second, "suffix-2");
    assert_custody(&w, &second, &owner2, "the second attempt");
    assert_eq!(published(&second), Some(w.route()));
    assert_eq!(
        k3_owner(&w),
        grant_k3_owner(&second, "suffix-2"),
        "K3 is the second grant's"
    );

    let (journal_before, control_before) = (journal(&w, &first), control(&w));
    let (guard_before, k3_before) = (guard(&w, &first), k3_heads(&w));
    let refused = run(&w, &first).expect_err("the fenced attempt refuses");
    assert_eq!(refused.status.as_u16(), 409, "{refused:?}");
    assert_eq!(journal(&w, &first), journal_before, "nothing appended");
    assert_eq!(control(&w), control_before, "no control-state write");
    assert_eq!(guard(&w, &first), guard_before, "no guard write");
    assert_eq!(k3_heads(&w), k3_before, "no K3 write");
    assert_custody(&w, &second, &owner2, "after the fenced attempt");
}

/// Requests cancellation on the transfer's slot, as a cancellation that
/// raced T's dispatch leaves it: `cancel` itself refuses once T dispatched,
/// and the slot refuses one once the route is activated.
fn request_cancel(claimed: &ClaimedInvocation) {
    let held = claimed.held();
    let (tenant, id) = (&held.intent().tenant_id, &held.intent().operation_id);
    let now = claimed.invocation().now_unix_ms().unwrap();
    held.objects()
        .update(now, |snapshot| snapshot.request_cancel(tenant, id, now))
        .unwrap();
}

/// Item 8 (D3, section 1 rule 5: cancel): a raced cancellation before any
/// suffix run. The settler's run installs no fence and E5 only settles: it
/// journals observations only, dispatches no handoff, plan or route, and
/// is Pending with the guard and the control state as they were. K3 is
/// never written: no reader-closure ledger exists (S3's review L3).
#[test]
fn d3_a_raced_cancellation_before_the_first_run_only_settles() {
    let w = World::new();
    request_cancel(&w.claimed("suffix"));
    let settler = w.claimed("settler");
    assert!(settler.held().owned().cancellation_requested());
    let (guard_before, control_before) = (guard(&w, &settler), control(&w));
    let result = run(&w, &settler);
    let journal = journal(&w, &settler);
    assert_eq!(
        result.unwrap(),
        pending(EVIDENCE_PENDING),
        "journal {journal:#?}"
    );
    assert!(
        !journal.is_empty() && journal.iter().all(contract::SuffixEvent::settling),
        "observations only: {journal:#?}"
    );
    assert!(!events(&w, &settler, "settler").contains(&"HandoffConfirmed"));
    assert_eq!(guard(&w, &settler), guard_before, "no guard fence");
    assert_eq!(control(&w), control_before, "no control-state write");
    let heads = k3_heads(&w);
    assert!(heads.is_empty(), "no K3 ledger: {heads:?}");
    assert_eq!(published(&settler), None, "nothing published");
    let id = &settler.held().intent().operation_id;
    assert!(
        w.ops().terminal(id).unwrap().is_none(),
        "nothing is terminal"
    );
}

/// Item 8 (D3, section 1 rule 5: cancel): the same race after K3 prepared
/// the first attempt's plan, whose publication was not applied. The
/// settler's run never publishes, journals observations only, and leaves
/// the guard and the control state's fence the first attempt's. K3's
/// Prepared ledger is never written: its bytes and revision are as they
/// were (S3's review L3).
#[test]
fn d3_a_raced_cancellation_after_the_plan_never_publishes() {
    let w = World::new();
    let first = w.claimed("suffix");
    fault_publication(&w, Fault::Before);
    assert_eq!(run(&w, &first).unwrap(), pending(EFFECT_UNRESOLVED));
    request_cancel(&first);
    let settler = w.claimed("settler");
    let (guard_before, fences_before) = (guard(&w, &first), control(&w)["suffix_fences"].clone());
    let k3_before = k3_heads(&w);
    assert_eq!(k3_before.len(), 1, "K3 prepared the first attempt's plan");
    let result = run(&w, &settler);
    let settled: Vec<_> = journal(&w, &settler)
        .into_iter()
        .filter(|event| event.identity().attempt == "settler")
        .collect();
    assert!(
        matches!(&result, Ok(result) if *result == pending(EVIDENCE_PENDING)),
        "{result:?}; {settled:#?}"
    );
    assert!(
        !settled.is_empty() && settled.iter().all(contract::SuffixEvent::settling),
        "observations only: {settled:#?}"
    );
    assert!(!events(&w, &settler, "settler").contains(&"HandoffConfirmed"));
    assert_eq!(published(&first), None, "never published");
    assert_eq!(guard(&w, &first), guard_before, "no guard fence");
    assert_eq!(
        control(&w)["suffix_fences"],
        fences_before,
        "no control-state fence"
    );
    assert_eq!(k3_heads(&w), k3_before, "no K3 write");
    let id = &first.held().intent().operation_id;
    assert!(
        w.ops().terminal(id).unwrap().is_none(),
        "nothing is terminal"
    );
}

/// Item 8 (D3, section 1 rule 5: unknown): R's route publication whose
/// outcome is unknown.
/// - Applied: R reads it back within the run, which observes it and goes
///   on to V's classification.
/// - Not applied: the run is Pending `suffix effect unresolved`, with no
///   RouteObserved, nothing published and custody held. The next run
///   publishes it.
#[test]
fn d3_an_unknown_publication_is_read_back_or_left_unresolved() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    fault_publication(&w, Fault::After);
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION);
    assert_eq!(published(&claimed), Some(w.route()));

    let w = World::new();
    let claimed = w.claimed("suffix");
    fault_publication(&w, Fault::Before);
    assert_eq!(
        run(&w, &claimed).unwrap(),
        pending(EFFECT_UNRESOLVED),
        "journal {:#?}",
        journal(&w, &claimed)
    );
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION[..6]);
    assert_eq!(published(&claimed), None, "not applied");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "unresolved");
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION);
    assert_eq!(published(&claimed), Some(w.route()));
}

/// Item 8 (D3; residual R-CR82-1 of section 14): before publication, a
/// retry given another route, which passes checks 1-3, meets K3's retained
/// plan for the first route. K's resume derives the plan for the route the
/// run was given (CR-I8-2), so it finds K3's plan changed: the retry is
/// Pending before R is reached. Nothing is journaled or published, K3's
/// ledger keeps its bytes, and custody holds. The first route then
/// publishes.
#[test]
fn d3_r_cr82_1_another_route_before_publication_never_publishes() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    fault_publication(&w, Fault::Before);
    assert_eq!(run(&w, &claimed).unwrap(), pending(EFFECT_UNRESOLVED));
    assert_eq!(published(&claimed), None, "not applied");

    let mut other = w.route();
    other.audience = "vlite-successor-2".into();
    let (snapshot, _) = claimed.held().objects().read().unwrap();
    check_route(
        &other,
        &snapshot,
        claimed.held().intent(),
        claimed.held().landed().epoch(),
        claimed.invocation().binding(),
    )
    .expect("the other route passes checks 1-3");
    let (before, k3_before) = (journal(&w, &claimed), k3_owner(&w));
    assert_eq!(
        run_to(&w, &claimed, &other).unwrap(),
        pending(EVIDENCE_PENDING),
        "another route waits"
    );
    assert_eq!(journal(&w, &claimed), before, "nothing journaled");
    assert_eq!(published(&claimed), None, "nothing published");
    assert_eq!(k3_owner(&w), k3_before, "K3 is the grant's");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "another route");

    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION);
    assert_eq!(published(&claimed), Some(w.route()));
}

/// Item 8 (D3; A3): a resumed run never trusts the journaled
/// AdmissionConfirmed. With the successor's admission record gone, it is
/// Pending at admission and appends nothing.
#[test]
fn d3_a3_a_resumed_run_reads_its_admission_again() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    let before = journal(&w, &claimed);
    w.authority().remove(&admission(&claimed));
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(journal(&w, &claimed), before, "nothing appended");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "admission gone");
}

/// Item 8 (D3; R's plan digest): the admission E5 read is re-read for R.
/// It vanishes after E5 confirmed it, just before the plan is journaled:
/// R's route read refuses the plan as not fresh, so nothing is published or
/// observed, and custody holds.
#[test]
fn d3_the_plan_digest_rereads_the_admission() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    let (authority, name) = (w.authority().clone(), admission(&claimed));
    before_the_plan(&w, move || authority.remove(&name));
    assert_eq!(
        run(&w, &claimed).unwrap(),
        pending(EVIDENCE_PENDING),
        "journal {:#?}",
        journal(&w, &claimed)
    );
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION[..6]);
    assert_eq!(published(&claimed), None, "nothing published");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "admission gone");
}

/// Item 8 (D3; R's plan digest): the plan's proof is the fresh admission's.
/// The admission record is rewritten (same bytes, a new revision) after E5
/// confirmed it, just before the plan is journaled: R's route read finds
/// the proof stale, so nothing is published or observed.
#[test]
fn d3_the_plan_digest_needs_the_proof_of_the_fresh_admission() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    let (authority, name) = (w.authority().clone(), admission(&claimed));
    before_the_plan(&w, move || {
        let bytes = authority.raw(&name).expect("the admission record");
        authority.set_raw(&name, &bytes);
    });
    assert_eq!(
        run(&w, &claimed).unwrap(),
        pending(EVIDENCE_PENDING),
        "journal {:#?}",
        journal(&w, &claimed)
    );
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION[..6]);
    assert_eq!(published(&claimed), None, "nothing published");
}

/// Item 8 (D3; I2): a successor that has not started is a readiness wait,
/// never a re-entry. The run is Pending at S's claim after binding T and
/// the handoff. No object other than those two suffix events is created in
/// any store: no reservation, T or phase-two record, and nothing in the
/// archive.
#[test]
fn d3_i2_an_unstarted_successor_waits_without_reentering_the_prefix() {
    let w = World::unstarted();
    let claimed = w.claimed("suffix");
    let names = |memory: &Arc<Memory>| memory.names();
    let before = (
        names(w.authority()),
        names(w.control()),
        names(w.archive()),
        names(w.evidence()),
    );
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(
        events(&w, &claimed, "suffix"),
        ["LandedBound", "HandoffConfirmed"]
    );
    let created: Vec<_> = names(w.control())
        .into_iter()
        .filter(|name| !before.1.contains(name))
        .collect();
    assert!(
        created.len() == 2 && created.iter().all(|name| name.contains("suffix-events/")),
        "only the two events: {created:?}"
    );
    assert_eq!(names(w.authority()), before.0, "no authority object");
    assert_eq!(names(w.archive()), before.2, "no archive object");
    assert_eq!(names(w.evidence()), before.3, "no evidence object");
    assert_eq!(published(&claimed), None, "nothing published");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "unstarted");
}

/// The startup a verified enrollment names: its claim and first head.
fn observed(verified: &enrollment::VerifiedEnrollment) -> contract::StartupBinding {
    let binding = verified.binding();
    let receipt = |name: &str, sha256: &str, etag: &str| contract::ReceiptRef {
        locator: name.into(),
        digest: sha256.into(),
        revision: etag.into(),
    };
    contract::StartupBinding {
        claim: receipt(
            &binding.claim.name,
            &binding.claim.sha256,
            &binding.claim.etag,
        ),
        epoch: binding.epoch,
        writer: binding.writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        first_head: Some(receipt(
            &binding.first_head.name,
            &binding.first_head.sha256,
            &binding.first_head.etag,
        )),
    }
}

/// FU-D3-1 (D3-M9): K's replay port verifies the successor's strict
/// enrollment at T's record, never unbound. In S2's rewritten world, the
/// successor started over E+1's record as rewritten after T, at another
/// revision. Its enrollment verifies unbound to a lifecycle, so the startup
/// it names is real, and K's port refuses it at T's record, keeping
/// custody: Pending, `Invalid`. E5's run stops before K there, because A's
/// admission checks the same record first, so the port is then asked
/// directly, as E5's driver asks it, over a run's ports. In the world as T
/// left it, the run binds K, and the same call binds that startup again.
#[test]
fn d3_k_binds_only_a_successor_enrolled_at_ts_record() {
    for (w, binds) in [(World::new(), true), (World::rewritten(), false)] {
        let claimed = w.claimed("suffix");
        let _ = run(&w, &claimed);
        assert_eq!(
            events(&w, &claimed, "suffix").contains(&"ReaderPlanPrepared"),
            binds,
            "E5's run reaches K only in the world as T left it"
        );
        let (context, startup) = resolved(&w, &claimed).unwrap();
        let route = w.route();
        let invocation = claimed.invocation();
        let (_, prefix) = invocation.sets().coordination();
        let verified = enrollment::verify(
            invocation.sets(),
            &prefix,
            invocation.archive_target_bytes(),
            enrollment::Expect {
                lifecycle: None,
                route_binding_generation: route.binding_generation,
            },
        )
        .unwrap();
        let observed = observed(&verified);
        let bound = production::k_binding(w.ops(), &claimed, &context, &startup, &route, &observed)
            .map(|binding| (binding.epoch, binding.nonce))
            .map_err(|error| match error {
                PortError::Pending(reason) => {
                    format!("Pending {}: {}", reason.category, reason.subject)
                }
                PortError::Refused(error) => format!("Refused {}: {}", error.code, error.message),
                PortError::Unresolved(_) => "Unresolved".to_owned(),
            });
        if binds {
            assert_eq!(bound, Ok((observed.epoch, observed.nonce)));
        } else {
            assert_eq!(
                bound,
                Err("Pending Invalid: K: the successor's enrollment (reader_enrollment_unproven: strict enrollment lifecycle or route differs)".to_owned())
            );
        }
    }
}

/// Item 8 (D3; S3's review L5): a refusal of the seed's ABSENT
/// authorization keeps custody either way, and only a definitive one is
/// visible at warn.
/// - The object gone: B refuses it as definitive (`MissingAuthorization`).
///   The run is Pending at K's binding, custody holds, and E5 logs the
///   refusal at warn.
/// - The object's read unknown once: a wait, logged below warn. The next
///   run goes on to V's classification.
#[test]
fn d3_l5_only_a_definitive_refusal_is_visible_at_warn() {
    let authorization = |claimed: &ClaimedInvocation| {
        claimed
            .no_readers_campaign()
            .no_readers_authorization()
            .ok()
            .expect("B's seed authorization")
            .name
    };
    let lines = |records: &Logged, level: Level| -> Vec<String> {
        records
            .iter()
            .filter(|(at, _, line)| *at == level && line.contains("ABSENT authorization"))
            .map(|(_, _, line)| line.clone())
            .collect()
    };

    let w = World::new();
    let claimed = w.claimed("suffix");
    let name = authorization(&claimed);
    w.authority().remove(&name);
    let (result, records) = logged(|| run(&w, &claimed));
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION[..5]);
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "refused");
    let warned = lines(&records, Level::Warn);
    assert!(
        matches!(&warned[..], [line] if line.contains("(Invalid)")
            && line.contains(" is refused (MissingAuthorization)")),
        "{records:#?}"
    );

    let w = World::new();
    let claimed = w.claimed("suffix");
    let name = authorization(&claimed);
    w.authority().fault(Op::Get, &name, Fault::Before, 0, 1);
    let (result, records) = logged(|| run(&w, &claimed));
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION[..5]);
    assert_eq!(
        lines(&records, Level::Warn),
        [] as [String; 0],
        "{records:#?}"
    );
    assert!(
        lines(&records, Level::Debug)
            .iter()
            .any(|line| line.contains("(Unreadable)")),
        "{records:#?}"
    );
    assert_eq!(run(&w, &claimed).unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(events(&w, &claimed, "suffix"), TO_CLASSIFICATION);
}

/// DD-009 E7 item 9 phase 2 part 2: KV-G4 and SA-R2 over D3's helpers.
#[path = "suffix_context_item9_tests.rs"]
mod item9;
