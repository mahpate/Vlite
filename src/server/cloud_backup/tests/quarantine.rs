//! DD-009 S6 slice B (coordinator decision 24(h) and its rulings): a managed
//! target's archive is quarantine-only. `Sets::collect` classifies the
//! target from its own records before it reads the catalog, which can
//! create it, and before any other change. It refuses a target whose
//! authority record names a writer profile, one that holds managed writer
//! history (`writer-attempts/`), and one it cannot classify. A legacy
//! target's pass is unchanged: its output and effects are golden, and its
//! calls differ only by the one history listing.
use super::*;
use crate::server::authority::WriterProfile;
use std::collections::BTreeMap;
use std::sync::Mutex;

const LINEAGE: &str = "0123456789abcdef";

/// Every call to either store, as `"{store} {op} {name}"`. Content-addressed
/// object names are folded to `objects/*`: their order follows the hashes
/// of a database whose lineage is random.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<String>>>);

impl Calls {
    fn log(&self, store: &str, op: &str, name: &str) {
        let name = match name.find("/objects/") {
            Some(at) => format!("{}/objects/*", &name[..at]),
            None => name.to_owned(),
        };
        self.0.lock().unwrap().push(format!("{store} {op} {name}"));
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// Forwards every call to `inner` after logging it.
struct Spy {
    inner: Arc<Memory>,
    store: &'static str,
    calls: Calls,
}

impl ObjectStore for Spy {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.calls.log(self.store, "get", name);
        self.inner.get(name, max)
    }

    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        self.calls.log(self.store, "download", name);
        self.inner.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.calls.log(self.store, "put", name);
        self.inner.put(name, bytes, cond)
    }

    fn put_file(&self, name: &str, path: &FilePath, cond: Cond<'_>) -> Result<String, StoreError> {
        self.calls.log(self.store, "put", name);
        self.inner.put_file(name, path, cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.calls.log(self.store, "delete", name);
        self.inner.delete(name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.calls.log(self.store, "list", prefix);
        self.inner.list(prefix)
    }
}

/// A collector over `env`'s stores whose every call is logged.
fn spied(env: &Env) -> (Sets, Calls) {
    let calls = Calls::default();
    let spy = |inner: &Arc<Memory>, store| -> Arc<dyn ObjectStore> {
        Arc::new(Spy {
            inner: inner.clone(),
            store,
            calls: calls.clone(),
        })
    };
    let sets = Sets::new(
        spy(&env.meta, "meta"),
        spy(&env.data, "data"),
        false,
        env.sets.prefix.clone(),
    );
    (sets, calls)
}

/// Every object of both stores and its bytes.
fn contents(env: &Env) -> BTreeMap<String, Vec<u8>> {
    let mut all = BTreeMap::new();
    for (store, memory) in [("meta", &env.meta), ("data", &env.data)] {
        for name in memory.names() {
            all.insert(format!("{store} {name}"), memory.raw(&name).unwrap());
        }
    }
    all
}

/// A fixed set id of `BASE`'s second, so outputs are golden.
fn fixed_id(n: u8) -> String {
    format!("{}{n:016x}", &new_set_id(BASE).unwrap()[..17])
}

/// One set of each kind a collection pass changes.
struct Debris {
    /// Published, and named by an interrupted retention decision.
    victim: String,
    /// Published, the decision's survivor.
    kept: String,
    /// `delete_pending`, still holding its objects.
    pending: String,
    /// `tombstoned` without its marker, still holding its objects (a stale
    /// writer's late upload).
    tombstoned: String,
    /// Tombstoned with its marker, plus one late object.
    marked: String,
    /// `staging` past the grace period: its manifest upload was refused.
    orphan: String,
}

fn debris(env: &Env) -> Debris {
    let publish_as = |n: u8, now: u64| {
        let id = fixed_id(n);
        let (manifest, uploads) = prepare_as(env, now, &id);
        let published = env.sets.publish(&manifest, &uploads, now, &open).unwrap();
        assert!(matches!(published, Publication::Published(_)));
        id
    };
    let restate = |id: &str, state: SetState| {
        env.sets
            .update(id, BASE, |record, _| {
                record.state = state;
                Ok(Step::Write)
            })
            .unwrap();
    };
    let victim = publish_as(1, BASE);
    let kept = publish_as(2, BASE + 1000);
    let pending = publish_as(3, BASE + 2000);
    restate(&pending, SetState::DeletePending);
    let tombstoned = publish_as(4, BASE + 3000);
    restate(&tombstoned, SetState::Tombstoned);
    let marked = publish_as(5, BASE + 4000);
    restate(&marked, SetState::Tombstoned);
    let dir = env.sets.set_dir(&marked);
    for name in env.data.names() {
        if name.starts_with(&dir) {
            env.data.remove(&name);
        }
    }
    env.meta.set_raw(&env.sets.tombstone_key(&marked), b"");
    env.data
        .set_raw(&env.sets.object_key(&marked, &"ab".repeat(32)), b"late");
    let orphan = fixed_id(6);
    let (manifest, uploads) = prepare_as(env, BASE + 5000, &orphan);
    env.data
        .fault(Op::Put, "manifest.json", Fault::Refuse, 0, 1);
    assert!(
        env.sets
            .publish(&manifest, &uploads, BASE + 5000, &open)
            .is_err()
    );
    assert_eq!(record(env, &orphan).state, SetState::Staging);
    let catalog = Catalog {
        schema: CATALOG_SCHEMA.into(),
        revision: 1,
        updated_unix_ms: BASE,
        decision: Some(Decision {
            id: "interrupted".into(),
            created_unix_ms: BASE,
            delete: vec![Victim {
                set_id: victim.clone(),
                revision: record(env, &victim).revision,
            }],
            survivors: vec![kept.clone()],
        }),
    };
    env.meta
        .set_raw(&env.sets.catalog_key(), &encode(&catalog).unwrap());
    Debris {
        victim,
        kept,
        pending,
        tombstoned,
        marked,
        orphan,
    }
}

fn authority(env: &Env) -> AuthorityStore {
    AuthorityStore::new(env.meta.clone(), env.sets.prefix.clone())
}

const LATER: u64 = BASE + 10 * HOUR;

#[track_caller]
fn disabled(error: ApiError, names: &str) {
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "cloud_backup_collection_disabled"),
        "{}",
        error.message
    );
    assert!(error.message.contains(names), "{}", error.message);
}

/// A `disposable-v1` record refuses the pass with retention off or on,
/// after reading only the owner marker and the authority record: the old
/// decision is not resumed, no catalog is read or created, and no set is
/// condemned, deleted, swept or marked. No janitor can be made for the
/// target either, so no destructive helper can run.
#[test]
fn a_managed_target_is_never_collected() {
    for (enabled, catalog) in [(false, true), (true, true), (true, false)] {
        let why = format!("retention {enabled}, catalog {catalog}");
        let env = setup();
        authority(&env)
            .create_profiled(INSTALL, "scope", LINEAGE, Some(WriterProfile::DisposableV1))
            .unwrap();
        debris(&env);
        if !catalog {
            env.meta.remove(&env.sets.catalog_key());
        }
        let before = contents(&env);
        let (sets, calls) = spied(&env);
        let refused = sets.collect(INSTALL, &retention(enabled), LATER);
        disabled(refused.unwrap_err(), "disposable");
        assert_eq!(contents(&env), before, "{why}");
        assert_eq!(
            calls.take(),
            [
                "meta get vlite/prod/owner.json",
                "meta get vlite/prod/authority.json"
            ],
            "{why}"
        );
        disabled(sets.janitor().err().unwrap(), "disposable");
        assert_eq!(contents(&env), before, "{why}");
    }
}

/// Ruling 2: managed writer history keeps a target managed after its
/// record is lost (only S2's `claim.json` is left) or re-created without a
/// profile (a first-head receipt is left). One listing of `writer-attempts/`
/// finds it and refuses before the catalog, touching nothing.
#[test]
fn managed_writer_history_refuses_a_missing_or_unmarked_record() {
    for (recreated, leaf) in [(false, "claim.json"), (true, "first-head.json")] {
        let env = setup();
        if recreated {
            authority(&env).create(INSTALL, "scope", LINEAGE).unwrap();
        }
        let history = format!("{}{WRITER_ATTEMPTS}v1/e-{:020}/{leaf}", env.sets.prefix, 1);
        env.meta.set_raw(&history, b"{}");
        debris(&env);
        let before = contents(&env);
        let (sets, calls) = spied(&env);
        let refused = sets.collect(INSTALL, &retention(true), LATER);
        disabled(refused.unwrap_err(), "writer-attempts/");
        assert_eq!(contents(&env), before, "{leaf}");
        assert_eq!(
            calls.take(),
            [
                "meta get vlite/prod/owner.json",
                "meta get vlite/prod/authority.json",
                "meta list vlite/prod/writer-attempts/"
            ],
            "{leaf}"
        );
    }
}

/// A target that cannot be classified is never collected: an unreadable
/// or invalid authority record (an unknown profile included) refuses with
/// the authority's error, and a failed history listing with the store's.
/// Nothing is read beyond them and nothing changes.
#[test]
fn an_unclassifiable_target_is_never_collected() {
    type Arrange = fn(&Env);
    let cases: [(&str, Arrange, StatusCode, &str); 6] = [
        (
            "authority unknown",
            |env| {
                env.meta
                    .fault(Op::Get, "authority.json", Fault::Before, 0, 1)
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        ),
        (
            "authority refused",
            |env| {
                env.meta
                    .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1)
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        ),
        (
            "authority invalid",
            |env| {
                let key = format!("{}authority.json", env.sets.prefix);
                env.meta.set_raw(&key, b"{\"schema\":");
            },
            StatusCode::BAD_GATEWAY,
            "writer_authority_invalid",
        ),
        (
            "unknown profile",
            |env| {
                authority(env).create(INSTALL, "scope", LINEAGE).unwrap();
                let key = format!("{}authority.json", env.sets.prefix);
                let text = String::from_utf8(env.meta.raw(&key).unwrap()).unwrap();
                let text = format!(
                    "{},\"writer_profile\":\"disposable-v2\"}}",
                    &text[..text.len() - 1]
                );
                env.meta.set_raw(&key, text.as_bytes());
            },
            StatusCode::BAD_GATEWAY,
            "writer_authority_invalid",
        ),
        (
            "history listing unknown",
            |env| {
                env.meta
                    .fault(Op::List, "writer-attempts/", Fault::Before, 0, 1)
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_store_unavailable",
        ),
        (
            "history listing refused",
            |env| {
                env.meta
                    .fault(Op::List, "writer-attempts/", Fault::Refuse, 0, 1)
            },
            StatusCode::BAD_GATEWAY,
            "cloud_store_failed",
        ),
    ];
    for (why, arrange, status, code) in cases {
        let env = setup();
        debris(&env);
        arrange(&env);
        let before = contents(&env);
        let (sets, calls) = spied(&env);
        let error = sets.collect(INSTALL, &retention(true), LATER).unwrap_err();
        assert_eq!((error.status, error.code), (status, code), "{why}");
        assert_eq!(contents(&env), before, "{why}");
        let calls = calls.take();
        assert!(
            calls.iter().all(|call| call.starts_with("meta get ")
                || call == "meta list vlite/prod/writer-attempts/"),
            "{why}: {calls:?}"
        );
    }
}

/// The calls of the debris pass on a legacy target before slice B: the
/// collector at `d7060fe3` (HA `83e06f1b` merged), recorded by this test's
/// spy against the red scaffold, whose only changes to the pass are the
/// no-op janitor and the capability parameters. Slice B reads the
/// authority record first, before the catalog, and then lists
/// `writer-attempts/` once; nothing else changes.
const LEGACY_CALLS: &[&str] = &[
    "meta get vlite/prod/owner.json",
    "meta get vlite/prod/catalog.json",
    "meta get vlite/prod/authority.json",
    "meta list vlite/prod/reader-pins/20231114T221320Z-0000000000000001/",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000001/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000001/record.json",
    "meta list vlite/prod/reader-pins/20231114T221320Z-0000000000000001/",
    "data list vlite/prod/sets/20231114T221320Z-0000000000000001/",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000001/manifest.json",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000001/objects/*",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000001/objects/*",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000001/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000001/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000001/tombstone",
    "meta put vlite/prod/catalog.json",
    "meta list vlite/prod/sets/",
    "data list vlite/prod/sets/",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000006/record.json",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000004/record.json",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000003/record.json",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000002/record.json",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000006/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000006/record.json",
    "meta list vlite/prod/reader-pins/20231114T221320Z-0000000000000006/",
    "data list vlite/prod/sets/20231114T221320Z-0000000000000006/",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000006/objects/*",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000006/objects/*",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000006/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000006/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000006/tombstone",
    "data list vlite/prod/sets/20231114T221320Z-0000000000000004/",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000004/manifest.json",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000004/objects/*",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000004/objects/*",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000004/tombstone",
    "meta list vlite/prod/reader-pins/20231114T221320Z-0000000000000003/",
    "data list vlite/prod/sets/20231114T221320Z-0000000000000003/",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000003/manifest.json",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000003/objects/*",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000003/objects/*",
    "meta get vlite/prod/sets/20231114T221320Z-0000000000000003/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000003/record.json",
    "meta put vlite/prod/sets/20231114T221320Z-0000000000000003/tombstone",
    "data list vlite/prod/sets/20231114T221320Z-0000000000000005/",
    "data delete vlite/prod/sets/20231114T221320Z-0000000000000005/objects/*",
    "meta list vlite/prod/reader-pins/",
];

const AUTHORITY_READ: &str = "meta get vlite/prod/authority.json";
const HISTORY_LISTING: &str = "meta list vlite/prod/writer-attempts/";

/// `legacy` as slice B makes it: the authority read moves ahead of the
/// catalog, right after the owner marker, and the history listing follows.
fn classified_first(legacy: &[&str]) -> Vec<String> {
    let mut calls: Vec<String> = legacy
        .iter()
        .filter(|call| **call != AUTHORITY_READ)
        .map(|call| (*call).to_owned())
        .collect();
    let at = calls.len().min(1);
    calls.splice(
        at..at,
        [AUTHORITY_READ.to_owned(), HISTORY_LISTING.to_owned()],
    );
    calls
}

/// Ruling 2, case (iii), and the legacy golden: a target without an
/// authority record, or with an unmarked one, and without writer history
/// collects exactly as before. Its report and every write and delete are
/// the legacy pass's, and its calls differ from the legacy pass's only by
/// the history listing and by the authority read coming first.
#[test]
fn a_legacy_target_collects_as_before_but_for_one_history_listing() {
    for recorded in [false, true] {
        let env = setup();
        if recorded {
            authority(&env).create(INSTALL, "scope", LINEAGE).unwrap();
        }
        let debris = debris(&env);
        let (sets, calls) = spied(&env);
        let out = sets.collect(INSTALL, &retention(true), LATER).unwrap();
        assert_eq!(
            serde_json::to_value(&out).unwrap(),
            serde_json::json!({
                "decision": null,
                "deleted": [debris.pending],
                "orphans_deleted": [debris.orphan],
                "resumed": [debris.victim],
                "skipped": [],
                "swept": [debris.tombstoned, debris.marked],
                "unreadable": [],
                "failures": [],
            }),
            "recorded {recorded}"
        );
        let calls = calls.take();
        assert_eq!(calls, classified_first(LEGACY_CALLS), "recorded {recorded}");
        let effects = |calls: &[String]| -> Vec<String> {
            calls
                .iter()
                .filter(|call| !call.contains(" get ") && !call.contains(" list "))
                .cloned()
                .collect()
        };
        let legacy: Vec<String> = LEGACY_CALLS.iter().map(|call| (*call).to_owned()).collect();
        assert_eq!(effects(&calls), effects(&legacy), "recorded {recorded}");
        for id in [
            &debris.victim,
            &debris.pending,
            &debris.tombstoned,
            &debris.orphan,
        ] {
            assert_eq!(record(&env, id).state, SetState::Tombstoned, "{id}");
            assert_eq!(data_objects(&env, id), 0, "{id}");
        }
        assert_eq!(data_objects(&env, &debris.marked), 0);
        assert_eq!(record(&env, &debris.kept).state, SetState::Published);
        assert_eq!(data_objects(&env, &debris.kept), 3);
    }
    // The legacy pass read the authority record exactly once.
    let reads = LEGACY_CALLS.iter().filter(|call| **call == AUTHORITY_READ);
    assert_eq!(reads.count(), 1);
}
