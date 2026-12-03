//! DD-009 decision 31(c) (`dd009-s3-admission.md`, "Decision 31(c)"): the
//! live attempt reclaims its own superseded snapshot spools.
//! - Only a spool in the runtime's record: one it created, that the port
//!   settled as materialized, whose set it published and confirmed.
//! - Only once a later set of the same attempt is confirmed. The latest
//!   confirmed spool always stays.
//! - The port journals the reclamation first. Then the fence is rechecked,
//!   and the file must still be the recorded one, checked immediately
//!   before the unlink. Any refusal keeps the spool for the attempt's life
//!   and never changes the cycle's outcome.
//!
//! The port is the test fake, `cloud_backup::work::fake`.
#[cfg(target_os = "linux")]
use super::b2_tests::inotify;
use super::b2_tests::{Attempt, PREFIX, Port, attempt, count, retained_except, tree};
use super::s3_tests::{head, unresolved_head_cas, write};
use super::*;
use crate::server::authority::AuthorityStore;
use crate::server::cloud_backup::fake::{Fault, Op};
use crate::server::cloud_backup::work::{AttemptWork, Reclamation, SpoolOutcome, Superseding};
use crate::server::image_quarantine::Unknown;
use crate::server::writer_fence::State as FenceState;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

const AUTHORITY: &str = "vlite/prod/authority.json";

/// The spools the port registered, by name, in order.
fn registered(a: &Attempt) -> Vec<String> {
    a.port()
        .spools
        .lock()
        .unwrap()
        .iter()
        .map(|(spool, ..)| spool.name.clone())
        .collect()
}

/// The reclamations the port journaled, in order, each with whether its
/// spool was still present when it was journaled.
fn journaled(a: &Attempt) -> Vec<(Reclamation, bool)> {
    a.port().reclaims.lock().unwrap().clone()
}

fn journaled_names(a: &Attempt) -> Vec<String> {
    journaled(a)
        .into_iter()
        .map(|(reclamation, _)| reclamation.spool)
        .collect()
}

/// The spools in staging, by name.
fn kept(a: &Attempt) -> BTreeSet<String> {
    a.spools().into_keys().collect()
}

fn names<const N: usize>(names: [&String; N]) -> BTreeSet<String> {
    names.into_iter().cloned().collect()
}

/// The receipt of the set the authority's head names now.
fn receipt(a: &Attempt) -> Superseding {
    let observed = a.store.read().unwrap();
    let head = observed.record.head.clone().unwrap();
    Superseding {
        set_id: head.set_id.clone(),
        head,
        revision: observed.record.revision,
        etag: observed.etag,
    }
}

/// One confirmed snapshot after a new record `id`; returns its answer.
fn snapshot(a: &Attempt, id: u64) -> Value {
    write(&a.env, id).unwrap();
    a.runtime.run_now(&a.h).unwrap()
}

/// The reclaim outcomes the process-wide log holds for `spool` after the
/// entry `since`: each one's event, reason and detail, in order.
fn outcomes(spool: &str, since: u64) -> Vec<Value> {
    let (entries, ..) = logs::buffer().snapshot();
    entries
        .iter()
        .filter(|entry| entry.seq > since && entry.fields["spool"] == spool)
        .map(|entry| {
            let fields = &entry.fields;
            json!({"event": fields["event"], "reason": fields["reason"], "detail": fields["detail"]})
        })
        .collect()
}

/// Decision 31(c), items 1 and 4: three confirmed snapshots. Each
/// confirmation supersedes the latest confirmed spool before it. The port
/// journals that spool after the confirmed set's uploads settle, while the
/// file is still there: its own set and head, and the superseding set's
/// receipt. Then the file is gone. The latest spool always stays.
#[test]
fn reclaim_keeps_only_the_latest_confirmed_spool() {
    let a = attempt(0x70, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    let first = receipt(&a);
    a.events.take();
    snapshot(&a, 100);
    let second = receipt(&a);
    let spools = registered(&a);
    assert_eq!(
        kept(&a),
        names([&spools[1]]),
        "the first spool is reclaimed"
    );
    let events = a.events.take();
    assert_eq!(count(&events, "reclaim_spool "), 1, "{events:#?}");
    let reclaim = events
        .iter()
        .position(|event| event.starts_with("reclaim_spool "))
        .unwrap();
    let settled = events
        .iter()
        .rposition(|event| event.starts_with("settle_uploads "))
        .unwrap();
    assert!(settled < reclaim, "{events:#?}");
    snapshot(&a, 101);
    let third = receipt(&a);
    let spools = registered(&a);
    assert_eq!(spools.len(), 3);
    assert_eq!(kept(&a), names([&spools[2]]), "only the latest spool stays");

    let spools_registered = a.port().spools.lock().unwrap().clone();
    let expected: Vec<(Reclamation, bool)> = [(0, &first, &second), (1, &second, &third)]
        .into_iter()
        .map(|(i, own, by)| {
            let (spool, ..) = &spools_registered[i];
            (
                Reclamation {
                    spool: spool.name.clone(),
                    path: spool.path.clone(),
                    bytes: spool.source_bytes,
                    set_id: own.set_id.clone(),
                    head: own.head.clone(),
                    superseded_by: by.clone(),
                },
                true,
            )
        })
        .collect();
    assert_eq!(journaled(&a), expected);
}

/// Decision 31(c), item 1: a spool whose set was not confirmed is never
/// reclaimed, and that set supersedes nothing. Run 1 confirms spool A. The
/// middle run leaves spool B's set unconfirmed. Run 3 confirms spool C,
/// which supersedes A only: A is journaled and gone, and B stays.
#[test]
fn reclaim_keeps_every_spool_whose_set_was_not_confirmed() {
    type Middle = fn(&Attempt);
    let cases: [(&str, u8, Middle); 5] = [
        ("a failed publication", 0x71, |a: &Attempt| {
            a.env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
            a.runtime.run_now(&a.h).unwrap_err();
        }),
        ("an unresolved head CAS", 0x72, |a: &Attempt| {
            unresolved_head_cas(&a.env);
            let error = a.runtime.run_now(&a.h).unwrap_err();
            assert_eq!(
                error.code, "writer_authority_unresolved",
                "{}",
                error.message
            );
        }),
        ("an unsettled copy", 0x73, |a: &Attempt| {
            ops::SPOOL_FAULT.with(|fault| fault.set(Some(std::io::ErrorKind::StorageFull)));
            a.runtime.run_now(&a.h).unwrap_err();
        }),
        ("an unwound cycle", 0x74, |a: &Attempt| {
            a.env
                .data
                .hook(Op::Put, "/objects/", || panic!("injected store panic"));
            let unwound = catch_unwind(AssertUnwindSafe(|| a.runtime.run_now(&a.h)));
            assert!(unwound.is_err(), "the upload did not unwind");
        }),
        (
            "a head CAS whose receipt was not applied",
            0x75,
            |a: &Attempt| {
                let meta = a.env.meta.clone();
                a.env.meta.hook(Op::Put, AUTHORITY, move || {
                    meta.fault(Op::Get, AUTHORITY, Fault::Refuse, 1, 1);
                });
                let error = a.runtime.run_now(&a.h).unwrap_err();
                assert_eq!(
                    error.code, "writer_authority_unavailable",
                    "{}",
                    error.message
                );
                a.env.service.writer_fence.verify_before_commit().unwrap();
            },
        ),
    ];
    for (what, nonce, middle) in cases {
        let a = attempt(nonce, Port::Own);
        a.runtime.run_now(&a.h).unwrap();
        middle(&a);
        let spools = registered(&a);
        assert_eq!(spools.len(), 2, "{what}: {spools:?}");
        assert_eq!(
            kept(&a),
            names([&spools[0], &spools[1]]),
            "{what}: an unconfirmed set supersedes nothing"
        );
        assert!(journaled(&a).is_empty(), "{what}");
        a.runtime.run_now(&a.h).unwrap();
        let spools = registered(&a);
        assert_eq!(journaled_names(&a), [spools[0].clone()], "{what}");
        assert_eq!(kept(&a), names([&spools[1], &spools[2]]), "{what}");
    }
}

/// Decision 31(c), item 1: a spool whose `Materialized` settle the port
/// refused stays charged in C, so it is kept for the attempt's life, though
/// C may have journaled the settle (the fake counts it as journaled). Its
/// confirmed set still supersedes the spool before it.
#[test]
fn reclaim_keeps_a_spool_whose_materialized_settle_was_refused() {
    let a = attempt(0x76, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    a.port().script.lock().unwrap().settle_spool = Some(Unknown::Persistence);
    snapshot(&a, 100);
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone()]);
    assert_eq!(kept(&a), names([&spools[1]]));
    snapshot(&a, 101);
    let spools = registered(&a);
    assert_eq!(
        journaled_names(&a),
        [spools[0].clone()],
        "B is not recorded"
    );
    assert_eq!(kept(&a), names([&spools[1], &spools[2]]));
    snapshot(&a, 102);
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone(), spools[2].clone()]);
    assert_eq!(kept(&a), names([&spools[1], &spools[3]]));
}

/// Decision 31(c), item 3: where the spool's identity cannot be read from
/// its copy's handle, it is never recorded, so it is kept. Its confirmed
/// set still supersedes the spool before it.
#[test]
fn reclaim_keeps_a_spool_without_an_identity() {
    let a = attempt(0x77, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    reclaim::NO_IDENTITY.with(|fault| fault.set(true));
    snapshot(&a, 100);
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone()]);
    assert!(!reclaim::NO_IDENTITY.with(|fault| fault.get()), "consumed");
    snapshot(&a, 101);
    let spools = registered(&a);
    assert_eq!(
        journaled_names(&a),
        [spools[0].clone()],
        "B is not recorded"
    );
    assert_eq!(kept(&a), names([&spools[1], &spools[2]]));
    snapshot(&a, 102);
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone(), spools[2].clone()]);
    assert_eq!(kept(&a), names([&spools[1], &spools[3]]));
}

/// Decision 31(c), items 2 and 4: a journal refusal keeps the spool for the
/// attempt's life. Nothing is unlinked, the cycle answers its confirmed
/// set, and the spool is never offered again. The next confirmation still
/// reclaims the spool after it.
#[test]
fn reclaim_a_journal_refusal_keeps_the_spool_for_good() {
    let a = attempt(0x78, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    a.port().script.lock().unwrap().reclaim = Some(Unknown::Persistence);
    let answer = snapshot(&a, 100);
    assert_eq!(answer["set_id"], json!(head(&a.store).unwrap().set_id));
    assert!(a.env.service.writer_fence.ready());
    let spools = registered(&a);
    let first = format!("reclaim_spool {} ", spools[0]);
    assert_eq!(count(&a.events.take(), &first), 1);
    assert!(journaled(&a).is_empty());
    assert_eq!(kept(&a), names([&spools[0], &spools[1]]));
    snapshot(&a, 101);
    let spools = registered(&a);
    assert_eq!(count(&a.events.take(), &first), 0, "never offered again");
    assert_eq!(journaled_names(&a), [spools[1].clone()]);
    assert_eq!(kept(&a), names([&spools[0], &spools[2]]));
}

/// Decision 31(c), item 2 (S2's amendment 1): the fake refuses, as C2 does,
/// unless its journal holds this attempt's registration of the spool at
/// exactly the reclaimed path, a `Materialized` settle of exactly its bytes
/// and no reclaim entry since that registration. Each refusal keeps the
/// spool, and the cycle answers its confirmed set.
#[test]
fn reclaim_a_cross_check_refusal_keeps_the_spool() {
    type Tamper = Box<dyn Fn(&Attempt)>;
    let cases: [(&str, u8, Tamper); 4] = [
        (
            "an unregistered spool",
            0x79,
            Box::new(|a: &Attempt| {
                a.port().spools.lock().unwrap().remove(0);
            }),
        ),
        (
            "another path",
            0x7a,
            Box::new(|a: &Attempt| {
                a.port().spools.lock().unwrap()[0]
                    .0
                    .path
                    .set_extension("other");
            }),
        ),
        (
            "other bytes",
            0x7b,
            Box::new(|a: &Attempt| {
                a.port().spools.lock().unwrap()[0].2 =
                    Some(SpoolOutcome::Materialized { bytes: 1 });
            }),
        ),
        (
            "a closed registration",
            0x7c,
            Box::new(|a: &Attempt| {
                let spool = a.port().spools.lock().unwrap()[0].0.clone();
                let own = receipt(a);
                a.port().reclaims.lock().unwrap().push((
                    Reclamation {
                        spool: spool.name,
                        path: spool.path,
                        bytes: spool.source_bytes,
                        set_id: own.set_id.clone(),
                        head: own.head.clone(),
                        superseded_by: own,
                    },
                    true,
                ));
            }),
        ),
    ];
    for (what, nonce, tamper) in cases {
        let a = attempt(nonce, Port::Own);
        a.runtime.run_now(&a.h).unwrap();
        let first = registered(&a)[0].clone();
        tamper(&a);
        let journaled_before = journaled(&a).len();
        let answer = snapshot(&a, 100);
        assert_eq!(
            answer["set_id"],
            json!(head(&a.store).unwrap().set_id),
            "{what}"
        );
        let events = a.events.take();
        assert_eq!(
            count(&events, &format!("reclaim_spool {first} ")),
            1,
            "{what}: {events:#?}"
        );
        assert_eq!(journaled(&a).len(), journaled_before, "{what}: refused");
        assert!(a.spools().contains_key(&first), "{what}: the spool stays");
        assert_eq!(a.spools().len(), 2, "{what}");
    }
}

/// Review 9e5b16c8 F2: the fake keeps C2's open state, as S2's journal
/// does. A reclamation closes its spool's registration, so a second
/// reclaim is refused, but a later registration of the same name opens it
/// again, to be reclaimed once. S3 relies on nothing stronger: names are
/// not unique for the attempt's life, and its identity check binds each
/// reclamation to the file it recorded.
#[test]
fn reclaim_the_port_journals_once_per_registration() {
    let a = attempt(0x86, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    snapshot(&a, 100);
    let port = a.port();
    let journaled_once = journaled(&a);
    let [(reclamation, true)] = journaled_once.as_slice() else {
        panic!("one journaled reclamation expected: {journaled_once:?}");
    };
    assert!(
        port.reclaim_spool(reclamation).is_err(),
        "its registration is closed"
    );
    let spool = port.spools.lock().unwrap()[0].0.clone();
    assert_eq!(spool.name, reclamation.spool);
    let reservation = port.reserve_spool(&spool).unwrap();
    assert!(
        port.reclaim_spool(reclamation).is_err(),
        "the open registration is the new one, not yet materialized"
    );
    let materialized = SpoolOutcome::Materialized {
        bytes: reclamation.bytes,
    };
    let settled = port.settle_spool(&spool, &reservation, materialized);
    assert_eq!(settled, Ok(()));
    assert_eq!(
        port.reclaim_spool(reclamation),
        Ok(()),
        "a new registration opens the name again"
    );
    assert_eq!(
        port.reclaim_spool(reclamation),
        Err(Unknown::Invalid("reclaim of a closed registration")),
        "and its reclaim closes it"
    );
    assert_eq!(
        journaled_names(&a),
        [reclamation.spool.clone(), reclamation.spool.clone()]
    );
}

/// Decision 31(c), item 4, step 4: after the fence re-check, immediately
/// before the unlink, the file at the spool's path must be a regular file,
/// opened without following a link, with the identity read when the spool
/// was copied and exactly its bytes. Otherwise nothing is unlinked. The
/// journal then holds the intent with the file present, which S6 reads as
/// retained.
#[test]
fn reclaim_an_identity_mismatch_keeps_the_file() {
    type Swap = fn(&FilePath);
    let moved = |path: &FilePath| path.with_extension("moved");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut cases: Vec<(&str, u8, Swap)> = vec![
        (
            "another file with the same bytes",
            0x7d,
            |path: &FilePath| {
                let moved = path.with_extension("moved");
                std::fs::rename(path, &moved).unwrap();
                std::fs::copy(&moved, path).unwrap();
            },
        ),
        ("one more byte", 0x7e, |path: &FilePath| {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(b"!").unwrap();
            file.sync_all().unwrap();
        }),
    ];
    #[cfg(unix)]
    cases.push(("a link to the spool", 0x7f, |path: &FilePath| {
        let moved = path.with_extension("moved");
        std::fs::rename(path, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, path).unwrap();
    }));
    for (what, nonce, swap) in cases {
        let a = attempt(nonce, Port::Own);
        a.runtime.run_now(&a.h).unwrap();
        a.port().script.lock().unwrap().on_reclaim = Some(Box::new(move |reclamation| {
            swap(&reclamation.path);
        }));
        let answer = snapshot(&a, 100);
        assert_eq!(
            answer["set_id"],
            json!(head(&a.store).unwrap().set_id),
            "{what}"
        );
        let journaled = journaled(&a);
        let [(reclamation, true)] = journaled.as_slice() else {
            panic!("{what}: one journaled reclamation expected: {journaled:?}");
        };
        let path = &reclamation.path;
        assert!(
            std::fs::symlink_metadata(path).is_ok(),
            "{what}: the file at the spool's path is kept"
        );
        if moved(path).exists() {
            assert_eq!(
                std::fs::read(moved(path)).unwrap().len() as u64,
                reclamation.bytes,
                "{what}: the moved spool is untouched"
            );
        }
        let spools = registered(&a);
        let on_disk = kept(&a);
        assert!(
            on_disk.contains(&spools[0]) && on_disk.contains(&spools[1]),
            "{what}: {on_disk:?}"
        );
    }
}

/// Review 9e5b16c8 F1: no remote I/O sits between the identity check and
/// the unlink. Here the fence's authority read, after the journal entry,
/// renames the spool aside and writes a sentinel of the same length at its
/// path. The check then sees another file, so nothing is unlinked: the
/// sentinel and the moved spool both survive, the fence still serves, the
/// spool is retained for `identity` and the cycle answers its confirmed set.
#[test]
fn reclaim_checks_the_identity_after_the_fence_read() {
    let sentinel = |bytes: u64| vec![b'S'; usize::try_from(bytes).unwrap()];
    let a = attempt(0x85, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    let meta = a.env.meta.clone();
    a.port().script.lock().unwrap().on_reclaim = Some(Box::new(move |reclamation| {
        let (path, bytes) = (reclamation.path.clone(), reclamation.bytes);
        meta.hook(Op::Get, AUTHORITY, move || {
            std::fs::rename(&path, path.with_extension("moved")).unwrap();
            std::fs::write(&path, sentinel(bytes)).unwrap();
        });
    }));
    let (_, _, _, since) = logs::buffer().snapshot();
    let answer = snapshot(&a, 100);
    assert_eq!(answer["set_id"], json!(head(&a.store).unwrap().set_id));
    let journaled = journaled(&a);
    let [(reclamation, true)] = journaled.as_slice() else {
        panic!("one journaled reclamation expected: {journaled:?}");
    };
    let path = &reclamation.path;
    assert_eq!(
        std::fs::read(path)
            .map(|found| found == sentinel(reclamation.bytes))
            .map_err(|error| error.kind()),
        Ok(true),
        "the sentinel at the spool's path survives"
    );
    assert_eq!(
        std::fs::metadata(path.with_extension("moved"))
            .map(|moved| moved.len())
            .map_err(|error| error.kind()),
        Ok(reclamation.bytes),
        "the moved spool is untouched"
    );
    let retained = json!({"event": "writer_spool_retained", "reason": "identity",
        "detail": "another file"});
    assert_eq!(outcomes(&reclamation.spool, since), [retained]);
    assert_eq!(a.env.service.writer_fence.state(), FenceState::Serving);
}

/// Decision 31(c), item 4, step 3: the fence is rechecked after the journal
/// entry, before the identity check and the unlink. Here the authority
/// moves to a prepared transfer while the port journals the reclamation.
/// The recheck fences the writer, nothing is unlinked, and the cycle still
/// answers its confirmed set.
#[test]
fn reclaim_rechecks_the_fence_after_the_journal_entry() {
    let a = attempt(0x80, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    let meta = a.env.meta.clone();
    a.port().script.lock().unwrap().on_reclaim = Some(Box::new(move |_| {
        let transfer = AuthorityStore::new(meta, PREFIX.into());
        let observed = transfer.read().unwrap();
        transfer
            .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
            .unwrap();
    }));
    let set_id = {
        write(&a.env, 100).unwrap();
        let answer = a.runtime.run_now(&a.h).unwrap();
        answer["set_id"].as_str().unwrap().to_owned()
    };
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone()]);
    assert_eq!(journaled(&a)[0].0.superseded_by.set_id, set_id);
    assert_eq!(kept(&a), names([&spools[0], &spools[1]]));
    assert_eq!(a.env.service.writer_fence.state(), FenceState::Fenced);
}

/// Decision 31(c), item 4, step 5: an unlink that fails keeps the spool for
/// the attempt's life, and the cycle answers its confirmed set. The spool
/// is never offered again; the next confirmation reclaims the spool after
/// it.
#[test]
fn reclaim_an_unlink_error_keeps_the_spool_for_good() {
    let a = attempt(0x81, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    reclaim::UNLINK_FAULT.with(|fault| fault.set(Some(std::io::ErrorKind::PermissionDenied)));
    let answer = snapshot(&a, 100);
    assert_eq!(answer["set_id"], json!(head(&a.store).unwrap().set_id));
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone()]);
    assert_eq!(
        reclaim::UNLINK_FAULT.with(|fault| fault.get()),
        None,
        "consumed"
    );
    assert_eq!(kept(&a), names([&spools[0], &spools[1]]));
    a.events.take();
    snapshot(&a, 101);
    let spools = registered(&a);
    let events = a.events.take();
    assert_eq!(
        count(&events, &format!("reclaim_spool {} ", spools[0])),
        0,
        "never offered again: {events:#?}"
    );
    assert_eq!(journaled_names(&a), [spools[0].clone(), spools[1].clone()]);
    assert_eq!(kept(&a), names([&spools[0], &spools[2]]));
}

/// Decision 31(c), item 1: reclamation reaches only the runtime's record. A
/// file planted in `staging` under a spool's name, and a checkpoint,
/// reclaim nothing. The next confirmed snapshot reclaims only the spool
/// before it.
#[test]
fn reclaim_a_checkpoint_and_a_planted_file_reclaim_nothing() {
    let a = attempt(0x82, Port::Own);
    let planted = format!("snapshot-{}.vlite", "ab".repeat(16));
    std::fs::write(a.staging().join(&planted), b"not this runtime's spool").unwrap();
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    a.runtime.archive_now(&a.h).unwrap();
    let events = a.events.take();
    assert_eq!(count(&events, "reclaim_spool "), 0, "{events:#?}");
    let spools = registered(&a);
    assert_eq!(spools.len(), 1, "a checkpoint takes no spool");
    assert_eq!(kept(&a), names([&planted, &spools[0]]));
    snapshot(&a, 101);
    let spools = registered(&a);
    assert_eq!(journaled_names(&a), [spools[0].clone()]);
    assert_eq!(kept(&a), names([&planted, &spools[1]]));
}

/// Decision 31(c), item 7: the IO spies change from zero deletes to exactly
/// the journaled reclamations. Across a confirmed snapshot that supersedes
/// a spool, the only removal is that spool, which the port journaled while
/// it was still there. The tree spy runs everywhere; the event spy runs
/// where the kernel reports events (Linux).
#[test]
fn reclaim_the_io_spies_see_exactly_the_journaled_reclamations() {
    let a = attempt(0x83, Port::Own);
    let state = a.backup_state();
    a.runtime.run_now(&a.h).unwrap();
    #[cfg(target_os = "linux")]
    let mut watch = inotify::Watch::new(&[&state, &a.staging()]);
    let before = tree(&state);
    snapshot(&a, 100);
    let after = tree(&state);
    let journaled = journaled(&a);
    let [(reclamation, true)] = journaled.as_slice() else {
        panic!("one reclamation, journaled before its unlink: {journaled:?}");
    };
    let relative = reclamation.path.strip_prefix(&state).unwrap().to_path_buf();
    assert!(before.contains_key(&relative) && !after.contains_key(&relative));
    retained_except(
        &before,
        &after,
        "a superseding snapshot",
        &BTreeSet::from([relative]),
    );
    #[cfg(target_os = "linux")]
    inotify::check_except(
        &watch.drain(),
        &state,
        "a superseding snapshot",
        &BTreeSet::from([(a.staging(), reclamation.spool.clone())]),
    );
}

/// Decision 31(c), item 6: after any run of confirmed snapshots, staging
/// holds exactly the latest confirmed spool, plus every spool whose set
/// was not confirmed.
#[test]
fn reclaim_steady_state_keeps_the_latest_and_the_unconfirmed() {
    let a = attempt(0x84, Port::Own);
    let mut unconfirmed = BTreeSet::new();
    for cycle in 0..6u64 {
        if cycle > 0 {
            write(&a.env, 100 + cycle).unwrap();
        }
        match cycle {
            2 => a.env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1),
            4 => ops::SPOOL_FAULT.with(|fault| fault.set(Some(std::io::ErrorKind::StorageFull))),
            _ => {}
        }
        let outcome = a.runtime.run_now(&a.h);
        let latest = registered(&a).last().unwrap().clone();
        if outcome.is_err() {
            unconfirmed.insert(latest);
            continue;
        }
        let mut expected = unconfirmed.clone();
        expected.insert(latest);
        assert_eq!(kept(&a), expected, "cycle {cycle}");
    }
    assert_eq!(unconfirmed.len(), 2);
    assert_eq!(journaled(&a).len(), 3);
}
