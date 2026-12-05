//! DD-009 E7 item 9 phase 2 part 2 (`dd009-e7-integrated.md` section 3.5):
//! KV-G4, the K+V dependency-binding pair under E5, over S2's world.
//! `production::run` composes K's real replay over K3's ledger and V's real
//! classification, and E5 must record V's verdict on E's volume at the
//! checkpoint K3 closed. Each expected digest is read raw from K3's ledger
//! in the authority's coordination store, never from E5 or K's adapter.

use super::super::*;
use crate::server::writer_authority::image::membership::SealedRoster;

/// K3's one reader-closure ledger, as stored.
struct K3 {
    /// The operation the stored ledger's binding names.
    operation: String,
    /// Each indexed checkpoint's stored phase and digest, in index order.
    checkpoints: Vec<(String, String)>,
}

impl K3 {
    /// Reads K3's head (`…reader-closures/<binding>/head.json`) and each
    /// checkpoint object its index names (`…/checkpoints/<digest>.json`) as
    /// raw bytes. K3 content-addresses its checkpoints, admitted each one it
    /// indexed, and stores no other.
    fn stored(w: &World) -> Self {
        let heads = k3_heads(w);
        let [(head, bytes, _)] = &heads[..] else {
            let names: Vec<_> = heads.iter().map(|(name, ..)| name).collect();
            panic!("one K3 ledger: {names:?}")
        };
        let root = head.strip_suffix("head.json").expect("K3's head");
        let ledger: Value = serde_json::from_slice(bytes).unwrap();
        let digests: Vec<&str> = ledger["entries"]
            .as_array()
            .expect("K3's index")
            .iter()
            .filter_map(|entry| entry["event"]["Checkpoint"]["digest"].as_str())
            .collect();
        let object = |digest: &str| format!("{root}checkpoints/{digest}.json");
        let mut indexed: Vec<_> = digests.iter().map(|digest| object(digest)).collect();
        indexed.sort();
        let objects: Vec<_> = w
            .authority()
            .names()
            .into_iter()
            .filter(|name| name.starts_with(&format!("{root}checkpoints/")))
            .collect();
        assert_eq!(
            objects, indexed,
            "K3 stores exactly its indexed checkpoints"
        );
        let mut admitted = digests.clone();
        admitted.sort();
        assert_eq!(
            ledger["journals"],
            json!(admitted),
            "K3 admitted each indexed checkpoint"
        );
        let checkpoints = digests
            .iter()
            .map(|digest| {
                let bytes = w.authority().raw(&object(digest)).unwrap();
                assert_eq!(
                    sha_hex(&bytes),
                    *digest,
                    "K3 content-addresses its checkpoints"
                );
                let receipt: Value = serde_json::from_slice(&bytes).unwrap();
                let phase = receipt["phase"].as_str().expect("the checkpoint's phase");
                (phase.to_owned(), (*digest).to_owned())
            })
            .collect();
        Self {
            operation: ledger["binding"]["operation"]
                .as_str()
                .expect("K3's binding")
                .to_owned(),
            checkpoints,
        }
    }

    fn phases(&self) -> Vec<&str> {
        self.checkpoints
            .iter()
            .map(|(phase, _)| phase.as_str())
            .collect()
    }

    /// The digest of K3's one checkpoint stored at `phase`.
    fn at(&self, phase: &str) -> String {
        let found: Vec<_> = self
            .checkpoints
            .iter()
            .filter(|(stored, _)| stored == phase)
            .collect();
        let [(_, digest)] = &found[..] else {
            panic!("one {phase} checkpoint: {:?}", self.checkpoints)
        };
        digest.clone()
    }
}

/// E's attempt membership (the epoch before the successor's), sealed, as
/// the authority pair stores it.
fn sealed_e(claimed: &ClaimedInvocation) -> SealedRoster {
    let epoch = claimed.held().landed().epoch();
    let (store, prefix) = claimed.invocation().sets().coordination();
    Membership::open(store.as_ref(), &prefix, epoch - 1)
        .unwrap()
        .sealed()
        .expect("E's membership is sealed")
}

/// `attempt`'s journal binds `k3` as stored. E5 journals:
/// - K3's Prepared checkpoint as its reader plan;
/// - K3's Closed checkpoint as the closure;
/// - V's verdict on E's one sealed volume, which is producer 4 missing for
///   each member on it, at that same Closed checkpoint.
///
/// Each receipt names K3's stored digest as its digest and revision.
fn assert_classified_at(w: &World, claimed: &ClaimedInvocation, attempt: &str, k3: &K3) {
    use contract::SuffixEvent as E;
    let id = &claimed.held().intent().operation_id;
    assert_eq!(&k3.operation, id, "K3's ledger is the transfer's");
    let (prepared, closed) = (k3.at("Prepared"), k3.at("Closed"));
    assert_ne!(
        prepared, closed,
        "K3's Prepared and Closed checkpoints differ"
    );
    let k3_receipt = |digest: &str| contract::ReceiptRef {
        locator: format!("reader-closure/{id}"),
        digest: digest.into(),
        revision: digest.into(),
    };
    let events: Vec<_> = journal(w, claimed)
        .into_iter()
        .filter(|event| event.identity().attempt == attempt)
        .collect();
    let (mut plans, mut closures, mut rounds, mut verdicts) = (vec![], vec![], vec![], vec![]);
    for event in events.iter().cloned() {
        match event {
            E::ReaderPlanPrepared { receipt, .. } => plans.push(receipt),
            E::ReaderClosed { receipt, .. } => closures.push(receipt),
            E::RoundClosed { round, .. } => rounds.push(round),
            E::PendingClassification { pending, .. } => verdicts.push(pending),
            _ => {}
        }
    }
    let ([plan], [reader_closed], [round], [verdict]) =
        (&plans[..], &closures[..], &rounds[..], &verdicts[..])
    else {
        panic!("{attempt}: one plan, closure, round and verdict: {events:#?}")
    };
    assert_eq!(
        *plan,
        k3_receipt(&prepared),
        "{attempt}: E5 journals K3's Prepared checkpoint, as stored, as its plan"
    );
    assert_eq!(
        *reader_closed,
        k3_receipt(&closed),
        "{attempt}: E5 journals K3's Closed checkpoint, as stored"
    );
    assert_eq!(
        verdict.checkpoint,
        k3_receipt(&closed),
        "{attempt}: V's verdict is at K3's Closed checkpoint as stored"
    );
    let sealed = sealed_e(claimed);
    let members: Vec<_> = sealed
        .members
        .iter()
        .filter(|member| member.volume == round.volume)
        .collect();
    assert!(
        !members.is_empty()
            && round.roster_revision == sealed.revision
            && round.inventory_revision == sealed.inventory,
        "{attempt}: V's round is on E's sealed roster as stored: {round:#?}"
    );
    let reasons = members
        .iter()
        .map(|member| contract::PendingReason {
            category: "Missing".into(),
            subject: format!(
                "V: no exact root observation for member {} on {} (producer 4): \
                 exact root observation",
                member.nonce, member.volume
            ),
        })
        .collect();
    assert_eq!(
        *verdict,
        contract::PendingClassification {
            rounds: vec![round.clone()],
            reasons,
            evidence: round.dependencies.clone(),
            unresolved_actions: vec![],
            checkpoint: k3_receipt(&closed),
        },
        "{attempt}: E5 records V's own verdict on its round at K3's Closed checkpoint"
    );
}

/// KV-G4: over the started world, a qualified production run has K3
/// prepare, drain and close its reader plan once. E5 records V's verdict on
/// E's volume at K3's Closed checkpoint exactly as K3 stored it, the one
/// its ReaderClosed names, and never at the Prepared checkpoint its plan
/// names.
#[test]
fn kv_g4_e5_records_vs_verdict_at_k3s_stored_closed_digest() {
    let w = World::new();
    let claimed = w.claimed("suffix");
    let result = run(&w, &claimed);
    assert_eq!(
        events(&w, &claimed, "suffix"),
        TO_CLASSIFICATION,
        "result {result:?}; journal {:#?}",
        journal(&w, &claimed)
    );
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    let k3 = K3::stored(&w);
    assert_eq!(
        k3.phases(),
        ["Prepared", "Drained", "Closed"],
        "K3 prepared, drained and closed its plan once"
    );
    assert_classified_at(&w, &claimed, "suffix", &k3);
}

/// KV-G4 over D3's takeover: the second claim's run resumes K3's Closed
/// closure under its own owner and writes no checkpoint, so K3's index and
/// objects are as the first attempt left them. Through E5's resumed-Closed
/// path, the second attempt journals K3's stored Prepared checkpoint as its
/// plan, and V's verdict at the same stored Closed digest as the first.
#[test]
fn kv_g4_a_takeover_records_vs_verdict_at_the_same_stored_closed_digest() {
    let w = World::new();
    let first = w.claimed("suffix");
    assert_eq!(run(&w, &first).unwrap(), pending(EVIDENCE_PENDING));
    let before = K3::stored(&w);
    let second = w.claimed("suffix-2");
    let result = run(&w, &second);
    assert_eq!(
        events(&w, &second, "suffix-2"),
        TO_CLASSIFICATION,
        "result {result:?}; journal {:#?}",
        journal(&w, &second)
    );
    assert_eq!(result.unwrap(), pending(EVIDENCE_PENDING));
    assert_eq!(
        k3_owner(&w),
        grant_k3_owner(&second, "suffix-2"),
        "K3 is the second grant's"
    );
    let after = K3::stored(&w);
    assert_eq!(
        after.checkpoints, before.checkpoints,
        "the takeover writes no K3 checkpoint"
    );
    assert_classified_at(&w, &second, "suffix-2", &after);
    assert_classified_at(&w, &first, "suffix", &after);
}
