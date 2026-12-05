//! DD-009 E7 item 9 phase 2 part 2 (`dd009-e7-integrated.md` section 3,
//! the S+A row): SA-R2, S and A through item 8's construction.
//!
//! `production::run` builds S's startup adapter and A's admission adapter
//! once per run (`ProductionPorts::new`):
//! - S over the invocation's sets and archive target, the transfer target's
//!   store ID, the expected startup context, and E+1's attempt membership
//!   at T's epoch;
//! - A over the same sets and archive target, T's record and the route's
//!   binding generation.
//!
//! E5 journals what they observe: ClaimObserved, FirstHeadObserved and
//! AdmissionConfirmed. These tests read those events against the world's
//! successor evidence as stored. Every expected value comes from a stored
//! object (its name, exact bytes, revision or JSON fields), never from S's
//! or A's code.

use super::super::*;
use crate::server::{
    writer_authority::image::{self, membership::Membership},
    writer_fence::first_head::first_head_name,
};

/// One object of the successor's evidence in the authority's coordination
/// store, as stored.
struct Stored {
    /// E5's receipt of it: its name, the SHA-256 of its exact bytes, and its
    /// revision.
    receipt: contract::ReceiptRef,
    /// Its JSON.
    value: Value,
}

fn stored(w: &World, name: &str) -> Stored {
    let blob = w
        .authority()
        .get(name, 1 << 20)
        .unwrap_or_else(|error| panic!("{name} is stored: {error:?}"));
    Stored {
        value: serde_json::from_slice(&blob.bytes).unwrap(),
        receipt: contract::ReceiptRef {
            locator: name.into(),
            digest: sha_hex(&blob.bytes),
            revision: blob.etag,
        },
    }
}

/// S's observation of the stored claim receipt `claim`: its receipt as
/// stored, the epoch, writer and nonce it names, and no first head.
fn startup_of(claim: &Stored) -> contract::StartupBinding {
    let value = &claim.value;
    contract::StartupBinding {
        claim: claim.receipt.clone(),
        epoch: value["claim_epoch"].as_u64().expect("the claim's epoch"),
        writer: value["writer_id"].as_str().expect("the writer").into(),
        nonce: value["attempt"]["nonce"]
            .as_str()
            .expect("the nonce")
            .into(),
        first_head: None,
    }
}

/// What E5 journaled of S and A for one attempt, in journal order.
#[derive(Default)]
struct Observed {
    /// Each ClaimObserved's startup: S's.
    claims: Vec<contract::StartupBinding>,
    /// Each FirstHeadObserved's startup: A's first head for S's claim.
    first_heads: Vec<contract::StartupBinding>,
    /// Each AdmissionConfirmed's receipt: A's.
    admissions: Vec<contract::ReceiptRef>,
}

fn observed(w: &World, claimed: &ClaimedInvocation, attempt: &str) -> Observed {
    let mut seen = Observed::default();
    for event in journal(w, claimed) {
        if event.identity().attempt != attempt {
            continue;
        }
        match event {
            contract::SuffixEvent::ClaimObserved { startup, .. } => seen.claims.push(startup),
            contract::SuffixEvent::FirstHeadObserved { startup, .. } => {
                seen.first_heads.push(startup)
            }
            contract::SuffixEvent::AdmissionConfirmed { receipt, .. } => {
                seen.admissions.push(receipt)
            }
            _ => {}
        }
    }
    seen
}

/// SA-R2 (item 8's construction): over the started world, the S and A that
/// `production::run` builds observe exactly the successor's evidence as
/// stored:
/// - S's ClaimObserved is the claim receipt as stored, with the epoch,
///   writer and nonce it names, and no first head;
/// - A's FirstHeadObserved is S's claim with the first head as stored;
/// - A's AdmissionConfirmed is the admission record as stored.
///
/// The boundary is T's, and the successor's:
/// - the epoch is T's;
/// - the nonce is the one attempt E+1's membership links, which requested
///   its claim;
/// - the writer is the one its claim installed in the authority record at
///   that epoch;
/// - the first head and the admission record are that attempt's, over that
///   claim receipt, and the admission record names that first head.
#[test]
fn sa_r2_s_and_a_observe_the_successors_evidence_as_stored() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    let result = run(&w, &claimed);
    let epoch = claimed.held().landed().epoch();
    let (_, prefix) = claimed.invocation().sets().coordination();
    let claim = stored(
        &w,
        &image::coordination_name(&prefix, epoch, image::CLAIM_FILE),
    );
    let first_head = stored(&w, &first_head_name(&prefix, epoch));
    let admission = stored(&w, &admission(&claimed));
    let startup = startup_of(&claim);
    let (observed, journal) = (observed(&w, &claimed, "suffix"), journal(&w, &claimed));
    assert_eq!(
        observed.claims,
        std::slice::from_ref(&startup),
        "S: the claim receipt as stored; result {result:?}; journal {journal:#?}"
    );
    assert_eq!(
        observed.first_heads,
        [contract::StartupBinding {
            first_head: Some(first_head.receipt.clone()),
            ..startup.clone()
        }],
        "A: S's claim with the first head as stored; journal {journal:#?}"
    );
    assert_eq!(
        observed.admissions,
        std::slice::from_ref(&admission.receipt),
        "A: the admission record as stored; journal {journal:#?}"
    );

    assert_eq!(startup.epoch, epoch, "T's epoch");
    let membership = Membership::open(w.authority().as_ref(), &prefix, epoch).unwrap();
    let head = stored(&w, &membership.head_name()).value;
    assert_eq!(
        head["count"],
        json!(1),
        "E+1's membership links one attempt"
    );
    let member = stored(&w, &membership.member_name(1)).value;
    assert_eq!(
        (&member["epoch"], &member["nonce"]),
        (&json!(epoch), &json!(startup.nonce)),
        "the nonce is that attempt's, at T's epoch"
    );
    let request = stored(&w, &membership.claim_name(&startup.nonce)).value;
    assert_eq!(
        request["operation_id"], member["operation_id"],
        "that attempt requested its claim"
    );
    let authority = stored(&w, &format!("{prefix}authority.json")).value;
    assert_eq!(
        (&authority["epoch"], &authority["writer_id"]),
        (&json!(epoch), &json!(startup.writer)),
        "the writer is the one its claim installed at T's epoch"
    );
    for (what, value) in [
        ("first head", &first_head.value),
        ("admission record", &admission.value),
    ] {
        assert_eq!(
            (
                &value["epoch"],
                &value["writer_id"],
                &value["attempt_nonce"],
                &value["claim_receipt_sha256"],
            ),
            (
                &json!(epoch),
                &json!(startup.writer),
                &json!(startup.nonce),
                &json!(startup.claim.digest),
            ),
            "the {what} is that attempt's, over its claim receipt"
        );
    }
    assert_eq!(
        admission.value["first_head_sha256"],
        json!(first_head.receipt.digest),
        "the admission record names the first head"
    );
}

/// SA-R2: S and A share one expected boundary, never one cached
/// observation. After S read the claim receipt, and before A reads
/// anything, the receipt is rewritten: the same bytes at a new revision. A
/// reads the claim again itself and holds it to the revision S observed, so
/// the run stops at A:
/// - E5 journals S's ClaimObserved, the claim as S read it, and no first
///   head or admission;
/// - the run is Pending, nothing is published, and custody holds.
#[test]
fn sa_r2_a_holds_a_claim_rewritten_after_s_to_ss_revision() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    let (_, prefix) = claimed.invocation().sets().coordination();
    let epoch = claimed.held().landed().epoch();
    let name = image::coordination_name(&prefix, epoch, image::CLAIM_FILE);
    let before = stored(&w, &name);
    let (authority, rewritten) = (w.authority().clone(), name.clone());
    // Just before E5 journals ClaimObserved, its third suffix event.
    before_nth(w.control(), Op::Put, "suffix-events/", 2, move || {
        let bytes = authority.raw(&rewritten).expect("the claim receipt");
        authority.set_raw(&rewritten, &bytes);
    });
    let result = run(&w, &claimed);
    let (observed, journal) = (observed(&w, &claimed, "suffix"), journal(&w, &claimed));
    assert_eq!(
        observed.claims,
        [startup_of(&before)],
        "S: the claim as S read it; result {result:?}; journal {journal:#?}"
    );
    assert!(
        observed.first_heads.is_empty() && observed.admissions.is_empty(),
        "A refused the claim's new revision: journal {journal:#?}"
    );
    let after = stored(&w, &name);
    assert_eq!(
        after.receipt.digest, before.receipt.digest,
        "the same bytes"
    );
    assert_ne!(
        after.receipt.revision, before.receipt.revision,
        "a new revision"
    );
    assert_eq!(
        events(&w, &claimed, "suffix"),
        TO_CLASSIFICATION[..3],
        "the run stops at A"
    );
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(published(&claimed), None, "nothing published");
    assert_custody(&w, &claimed, &owner(&claimed, "suffix"), "claim rewritten");
}
