//! DD-009 E7 item 9, pair K+V (`dd009-e7-integrated.md` §3, KV-G3): two
//! real K3 closures from K's production `Backend`, bound into V's fenced
//! ledger. The kind/digest to `Lifecycle.reader` mapping is test glue for
//! lane I's item-8 custody (KV-G1); this test is that mapping's oracle.

use super::*;
use crate::server::{
    image_quarantine::tests::{fixture, run},
    reader_apply::closure::{
        self, ClosureKind, ResolvedClosure,
        production::{Backend, tests::adapter_fixture},
    },
};

/// K's production backend over a fresh fixture: `begin`, optionally a real
/// route supersession, then `finish`; also `reresolve` of that Closed digest.
fn k3(supersede: bool) -> (ResolvedClosure, ResolvedClosure) {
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

fn requirement(resolved: &ResolvedClosure) -> ReaderRequirement {
    match resolved.kind() {
        ClosureKind::Handoff => ReaderRequirement::Handoff(resolved.digest().into()),
        ClosureKind::NoReadersRequired(_) => {
            ReaderRequirement::NoReadersRequired(resolved.digest().into())
        }
    }
}

#[test]
fn kv_g3_v_readback_binds_the_exact_k3_closed_digest() {
    let (r1, r1b) = k3(false);
    let (r2, _) = k3(true);
    assert_eq!(r1b.digest(), r1.digest(), "reresolve is the Closed digest");
    assert_ne!(r1.digest(), r2.digest(), "a superseded route closes anew");
    for resolved in [&r1, &r1b, &r2] {
        assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    }
    let (mut lifecycle, fake) = fixture();
    lifecycle.reader = requirement(&r1);
    let receipt = match run(&lifecycle, &fake).completion {
        Completion::Complete(receipt) => receipt,
        other => panic!("{other:?}"),
    };
    let record = &receipt.record().classification;
    assert_eq!(record.lifecycle.reader, requirement(&r1));
    let memory = Memory::default();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&lifecycle).unwrap();
    store.append(record, receipt.record().digest).unwrap();
    let with = |resolved: &ResolvedClosure| {
        let mut bound = lifecycle.clone();
        bound.reader = requirement(resolved);
        committed(&receipt, &store, &bound, &Boundary(record.clone()))
    };
    assert!(
        matches!(with(&r1b), VolumeOutcome::Committed(_)),
        "the re-resolved K3 closure binds the committed round"
    );
    assert!(
        matches!(with(&r2), VolumeOutcome::Pending(reasons)
            if reasons.iter().any(|reason| reason.category == "Changed")),
        "another K3 closure's digest must not bind this round"
    );
}
