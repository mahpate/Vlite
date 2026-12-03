//! DD-009 S3 (c): a disposable writer's engine commit meter against a real
//! database. The meter is the authoritative per-frame check (D-S8-2): it
//! reserves each frame's exact output under the database owner lock, before
//! the append, so no transport, background path or concurrency can commit
//! past the latch or the budget.
use super::admission::tests::{disposable_fence, receipt};
use super::admission::{Budget, CutToken};
use super::{State, WriterFence};
use crate::server::ApiError;
use crate::server::authority::{AuthorityStore, Claim, Record};
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use crate::{CommitRefusal, CreateOptions, Database, Mutation, commit_refusal};
use axum::http::StatusCode;
use std::{sync::Arc, time::Duration};

const KEY: &str = "test/authority.json";

struct Metered {
    memory: Arc<Memory>,
    store: AuthorityStore,
    claim: Claim,
    fence: WriterFence,
    db: Database,
}

/// The restored base: two commits, so C0 is 2.
fn base() -> Database {
    let mut db = Database::create_in_memory(1, CreateOptions::default()).unwrap();
    db.put(100, &[1.0], b"restored").unwrap();
    db.put(101, &[2.0], b"restored").unwrap();
    db
}

/// A serving disposable writer with `budget` and its meter installed on
/// `db`; the data latch is still closed.
fn metered(budget: Budget, mut db: Database) -> Metered {
    let memory = Arc::new(Memory::default());
    let (store, claim, fence) = disposable_fence(&memory, budget, 9);
    fence.install_meter(&mut db).unwrap();
    Metered {
        memory,
        store,
        claim,
        fence,
        db,
    }
}

/// This attempt's exact receipt for a fresh cut at the database's sequence.
fn confirm(m: &Metered, set: u64) -> CutToken {
    let cut = m.fence.cut_snapshot(m.db.sequence).unwrap();
    m.fence
        .confirm_snapshot(&cut, &receipt(&m.store, &m.claim, cut.sequence(), set))
        .unwrap();
    cut
}

fn put(db: &mut Database, id: u64) -> crate::Result<()> {
    db.put(id, &[id as f32], &[7; 64])
}

/// The exact output length of each planned put, measured on an unmetered
/// twin of the same base.
fn sizes(ids: &[u64]) -> Vec<u64> {
    let mut twin = base();
    ids.iter()
        .map(|&id| {
            let end = twin.end;
            put(&mut twin, id).unwrap();
            twin.end - end
        })
        .collect()
}

/// The database's sequence and appended length.
fn position(db: &Database) -> (u64, u64) {
    (db.sequence, db.end)
}

#[track_caller]
fn refusal<T>(result: crate::Result<T>) -> CommitRefusal {
    match result {
        Ok(_) => panic!("the meter admitted the frame"),
        Err(error) => {
            commit_refusal(&error).unwrap_or_else(|| panic!("not a meter refusal: {error:?}"))
        }
    }
}

#[track_caller]
fn error<T: std::fmt::Debug>(result: Result<T, ApiError>, status: StatusCode, code: &str) {
    let error = result.unwrap_err();
    assert_eq!((error.status, error.code), (status, code));
}

fn change(memory: &Memory, update: impl FnOnce(&mut Record)) {
    let mut record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
    update(&mut record);
    memory.set_raw(KEY, &serde_json::to_vec(&record).unwrap());
}

/// DD-009 S3 (c), design 4.2 rows 304 and 310, D-S8-2: each cap is a hard
/// cap of its own. Equality is admitted and the first projected excess is
/// refused before any byte is appended. The frame that exhausts a cap keeps
/// its success. Only a confirmed cut releases budget, exactly the bytes it
/// covers. An explicit zero admits nothing.
#[test]
fn disposable_commit_and_byte_caps_are_independent() {
    let sizes = sizes(&[1, 2, 3, 4]);
    let mut m = metered(
        Budget {
            commits: 3,
            bytes: u64::MAX,
        },
        base(),
    );
    confirm(&m, 1);
    for id in 1..=3 {
        put(&mut m.db, id).unwrap();
    }
    assert!(m.fence.ready(), "the frame that exhausts the cap succeeded");
    let before = position(&m.db);
    assert_eq!(
        refusal(put(&mut m.db, 4)),
        CommitRefusal::UnarchivedBudgetExceeded
    );
    assert_eq!(position(&m.db), before);
    assert!(m.db.get(4).unwrap().is_none());
    error(
        m.fence.admit_mutation(),
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_unarchived_budget_exceeded",
    );
    let cut = confirm(&m, 2);
    assert_eq!(cut.sequence(), before.0);
    assert_eq!(cut.bytes(), sizes[..3].iter().sum::<u64>());
    put(&mut m.db, 4).unwrap();

    for (cap, fits) in [
        (sizes[0] + sizes[1], 2),
        (sizes[0] + sizes[1] - 1, 1),
        (sizes[0], 1),
        (sizes[0] - 1, 0),
        (0, 0),
    ] {
        let mut m = metered(
            Budget {
                commits: u64::MAX,
                bytes: cap,
            },
            base(),
        );
        confirm(&m, 1);
        for id in 1..=fits {
            put(&mut m.db, id).unwrap();
        }
        let before = position(&m.db);
        assert_eq!(
            refusal(put(&mut m.db, fits + 1)),
            CommitRefusal::UnarchivedBudgetExceeded,
            "byte cap {cap}"
        );
        assert_eq!(position(&m.db), before, "byte cap {cap}");
    }
    let mut m = metered(
        Budget {
            commits: 0,
            bytes: u64::MAX,
        },
        base(),
    );
    confirm(&m, 1);
    assert_eq!(
        refusal(put(&mut m.db, 1)),
        CommitRefusal::UnarchivedBudgetExceeded
    );
}

/// DD-009 S3 (c), coordinator decision 9 condition 1: the meter is the
/// engine's own gate. Every frame-committing path (record, expiring record,
/// batch, delete, collection, graph and import frames, whatever transport or
/// background mutator reaches it) is refused before the first baseline,
/// with an unknown position, during an authority outage and once the
/// writer is fenced, drained or stopped. Nothing is appended.
#[test]
fn disposable_meter_refuses_every_engine_writer_until_admitted() {
    type Write = fn(&mut Database) -> crate::Result<()>;
    let writers: [(&str, Write); 7] = [
        ("put", |db| put(db, 1)),
        ("expiring put", |db| {
            db.put_with_expiry(2, &[2.0], b"", &crate::Metadata::new(), Some(u64::MAX / 2))
                .map(drop)
        }),
        ("batch", |db| {
            db.write_batch(&[
                Mutation::Put {
                    id: 3,
                    vector: vec![3.0],
                    payload: Vec::new(),
                },
                Mutation::Delete { id: 100 },
            ])
        }),
        ("delete", |db| db.delete(101).map(drop)),
        ("collection", |db| {
            db.create_collection(
                "metered",
                crate::CollectionSpec {
                    dimensions: 1,
                    settings: Default::default(),
                },
            )
            .map(drop)
        }),
        ("graph", |db| db.create_graph("metered").map(drop)),
        ("import", |db| {
            let marker = crate::format::ImportMarker {
                job: 1,
                chunk: 0,
                rows_committed: 1,
                rows_skipped: 0,
                flags: 0,
                digest: [0; 32],
            };
            let rows = [Mutation::Put {
                id: 4,
                vector: vec![4.0],
                payload: Vec::new(),
            }];
            db.commit_import_frame(0, &rows, &marker).map(drop)
        }),
    ];
    let check = |m: &mut Metered, expected: CommitRefusal| {
        for (name, write) in writers {
            let before = position(&m.db);
            assert_eq!(refusal(write(&mut m.db)), expected, "{name}");
            assert_eq!(position(&m.db), before, "{name}");
        }
    };
    let mut m = metered(
        Budget {
            commits: 100,
            bytes: 1 << 20,
        },
        base(),
    );
    check(&mut m, CommitRefusal::ArchiveNotReady);
    confirm(&m, 1);
    m.fence.mark_archive_unknown("head_unresolved");
    check(&mut m, CommitRefusal::ArchivePositionUnknown);
    confirm(&m, 2);
    m.memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
    assert!(m.fence.verify_before_commit().is_err());
    assert_eq!(m.fence.state(), State::AuthorityUnavailable);
    check(&mut m, CommitRefusal::WriterClosed);
    m.fence.verify_before_commit().unwrap();
    put(&mut m.db, 1).unwrap();
    change(&m.memory, |record| record.epoch += 1);
    assert!(m.fence.verify_before_commit().is_err());
    for next in [None, Some(State::Draining), Some(State::Stopped)] {
        if let Some(next) = next {
            m.fence.transition(next).unwrap();
        }
        check(&mut m, CommitRefusal::WriterClosed);
    }
    error(
        Err::<(), _>(CommitRefusal::WriterClosed.into()),
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_authority_unavailable",
    );
}

/// DD-009 S3 (c), design 4.2 row 309: an append or group sync that fails
/// after admission makes the archived position unknown and never refunds
/// the reservation. The ledger keeps every admitted frame, so only a cut at
/// the reserved head is consistent; reads and the acknowledgement guard
/// stay as they were.
#[test]
fn disposable_indeterminate_commit_never_refunds_unknown_exposure() {
    for group in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::create(directory.path().join("indeterminate.vlite"), 1)
            .unwrap()
            .with_durability(crate::Durability::Full)
            .unwrap();
        let mut m = metered(
            Budget {
                commits: 10,
                bytes: 1 << 20,
            },
            db,
        );
        let c0 = m.db.sequence;
        confirm(&m, 1);
        put(&mut m.db, 1).unwrap();
        let failed = if group {
            m.db.fail_next_group_sync = true;
            m.db.durable_group(|db| {
                put(db, 2).unwrap();
                put(db, 3).unwrap();
            })
        } else {
            let record = crate::Record {
                vector: vec![2.0],
                payload: Vec::new(),
                metadata: crate::Metadata::new(),
            };
            let sequence = m.db.sequence + 1;
            let frame = crate::format::frame(sequence, 2, Some(&record));
            m.db.commit_frame_with_sync(sequence, &frame, |_| {
                Err(std::io::Error::other("injected sync failure"))
            })
        };
        assert!(
            matches!(failed, Err(crate::Error::CommitIndeterminate(_))),
            "{group}"
        );
        error(
            m.fence.admit_mutation(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        m.fence.admit_read().unwrap();
        assert!(m.fence.ready(), "{group}");
        let reserved = c0 + if group { 3 } else { 2 };
        error(
            m.fence.cut_snapshot(reserved - 1),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        assert_eq!(m.fence.cut_snapshot(reserved).unwrap().sequence(), reserved);
    }
}

/// DD-009 S3 (c), design 4.2 row 308: concurrent writes that queue behind a
/// held owner lock, grouped or not, commit exactly the frames that fit; the
/// rest get the budget refusal and nothing else changes.
#[tokio::test]
async fn disposable_group_and_queued_writes_cannot_oversubscribe() {
    use crate::server::{GroupCommitConfig, MAX_IN_FLIGHT, ServeMode, Service};
    for group in [false, true] {
        let memory = Arc::new(Memory::default());
        let budget = Budget {
            commits: 3,
            bytes: 1 << 20,
        };
        let (store, claim, fence) = disposable_fence(&memory, budget, 9);
        let service = Service::new(base())
            .with_serve_mode(ServeMode::Writer)
            .unwrap();
        let service = if group {
            service
                .with_group_commit(GroupCommitConfig::default())
                .unwrap()
        } else {
            service
        };
        let service = service.with_writer_fence(fence.clone()).unwrap();
        let c0 = {
            let mut owner = service.database.write().unwrap();
            let db = owner.as_mut().unwrap();
            fence.install_meter(db).unwrap();
            db.sequence
        };
        let cut = fence.cut_snapshot(c0).unwrap();
        fence
            .confirm_snapshot(&cut, &receipt(&store, &claim, c0, 1))
            .unwrap();
        let (held, holding) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let database = service.database.clone();
        let holder = std::thread::spawn(move || {
            let _owner = database.write().unwrap();
            held.send(()).unwrap();
            released.recv().unwrap();
        });
        holding.recv().unwrap();
        let writes: Vec<_> = (1..=10u64)
            .map(|id| {
                let service = service.clone();
                tokio::spawn(async move {
                    service
                        .run_mutation(1024, move |db| put(db, id).map_err(ApiError::from))
                        .await
                })
            })
            .collect();
        tokio::time::timeout(Duration::from_secs(30), async {
            while service.workers.available_permits() != MAX_IN_FLIGHT - 10 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("every write queues behind the held owner lock");
        release.send(()).unwrap();
        holder.join().unwrap();
        let mut outcomes = (0, 0);
        for write in writes {
            match write.await.unwrap() {
                Ok(()) => outcomes.0 += 1,
                Err(error) => {
                    assert_eq!(
                        error.code, "writer_unarchived_budget_exceeded",
                        "{group}: {error:?}"
                    );
                    outcomes.1 += 1;
                }
            }
        }
        assert_eq!(outcomes, (3, 7), "{group}");
        assert_eq!(
            service.database.read().unwrap().as_ref().unwrap().sequence,
            c0 + 3,
            "{group}"
        );
    }
}

/// DD-009 S3 (f), coordinator condition 2: no other writer gets the engine
/// meter. A legacy writer authority and a disabled fence both refuse to
/// install one, and the database then commits unmetered. A disposable
/// fence's meter still installs on that database afterwards, so the refused
/// calls installed nothing.
#[test]
fn install_meter_refuses_every_other_fence_and_installs_nothing() {
    let memory = Arc::new(Memory::default());
    let store = AuthorityStore::new(memory.clone(), "test/".into());
    let prepared = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    let (claim, _) = store.claim(&prepared, 1).unwrap();
    let legacy = WriterFence::new(store, claim);
    legacy.transition(State::Recovering).unwrap();
    legacy.transition(State::Serving).unwrap();
    let mut db = base();
    for fence in [legacy, WriterFence::disabled()] {
        assert_eq!(
            fence.install_meter(&mut db).unwrap_err(),
            super::admission::NOT_DISPOSABLE
        );
    }
    put(&mut db, 1).unwrap();
    assert_eq!(db.sequence, 3);
    let budget = Budget {
        commits: 1,
        bytes: 1 << 20,
    };
    let (_, _, disposable) = disposable_fence(&Arc::new(Memory::default()), budget, 9);
    disposable.install_meter(&mut db).unwrap();
    assert_eq!(
        commit_refusal(&put(&mut db, 2).unwrap_err()),
        Some(CommitRefusal::ArchiveNotReady)
    );
}
