//! MEAS-001 / ITEM-003 (test builds only): times the `sync_all` inside
//! `Database::replica_append` and the `format::reload_with` inside
//! `Database::replica_reload` for the thread that arms them with
//! [`measure`]. An unarmed hook takes no timestamp.

use super::{ReplicaFollower, ReplicaStatus};
use crate::logops::LogSegment;
use crate::{CreateOptions, Database, Durability, EncryptionKey, HnswConfig, Mutation, Result};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Sync,
    Reload,
}

thread_local! {
    static SAMPLES: RefCell<Option<Vec<(Phase, u64)>>> = const { RefCell::new(None) };
}

/// Starts timing `phase` when this thread is measuring. The sample is kept
/// when the guard drops, whether or not the phase succeeded.
pub(crate) fn start(phase: Phase) -> Option<Timer> {
    let armed = SAMPLES.with(|samples| samples.borrow().is_some());
    armed.then(|| Timer(phase, Instant::now()))
}

pub(crate) struct Timer(Phase, Instant);

impl Drop for Timer {
    fn drop(&mut self) {
        let elapsed = self.1.elapsed().as_nanos() as u64;
        SAMPLES.with(|samples| {
            if let Some(samples) = samples.borrow_mut().as_mut() {
                samples.push((self.0, elapsed));
            }
        });
    }
}

/// Runs `operation` with this thread's hooks armed; returns the phases it ran.
fn measure<T>(operation: impl FnOnce() -> T) -> (T, Vec<(Phase, u64)>) {
    SAMPLES.with(|samples| *samples.borrow_mut() = Some(Vec::new()));
    let value = operation();
    let samples = SAMPLES.with(|samples| samples.borrow_mut().take());
    (value, samples.unwrap_or_default())
}

// ------------------------------------------------------------------ fixture

const DIMENSIONS: usize = 64;
const PAYLOAD_BYTES: usize = 64;
const INGEST_BATCH: u64 = 1_000;
const INDEX: HnswConfig = HnswConfig {
    m: 16,
    ef_construction: 64,
    seed: 42,
};
const QUERY_EF: usize = 512;

type Model = BTreeMap<u64, (Vec<f32>, Vec<u8>)>;

fn splitmix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// The ITEM-002 fixture's vectors: distinct per (id, version) in [0, 1).
fn vector(id: u64, version: u64) -> Vec<f32> {
    (0..DIMENSIONS as u64)
        .map(|dimension| {
            let seed = id.wrapping_mul(0x1_0000_0001) ^ (version << 48) ^ dimension;
            (splitmix(seed) >> 40) as f32 / (1u64 << 24) as f32
        })
        .collect()
}

fn payload(id: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![b'p'; PAYLOAD_BYTES];
    bytes[..8].copy_from_slice(&id.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// An encrypted V5 follower baseline and the primary's tail after it.
struct Fixture {
    dir: tempfile::TempDir,
    key: EncryptionKey,
    baseline: Vec<u8>,
    baseline_sequence: u64,
    lineage: u64,
    tail: LogSegment,
    model: Model,
}

impl Fixture {
    /// `records` ingested in Full-durability batches of 1,000, then
    /// `commits` single-mutation Full commits: for k = i / 3, update ID 2k,
    /// delete ID 2k+1, insert ID records+k.
    fn new(records: u64, commits: u64) -> Self {
        assert!(commits > 0 && 2 * (commits / 3) + 2 <= records);
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::from_bytes([0x4d; 32]);
        let options = CreateOptions {
            encryption: Some(key.clone()),
            ..Default::default()
        };
        let mut primary =
            Database::create_with_options(dir.path().join("primary.vlite"), DIMENSIONS, options)
                .unwrap();
        assert!(primary.is_encrypted());
        assert_eq!(primary.format_version(), 5);
        primary.set_durability(Durability::Full).unwrap();
        let mut model = Model::new();
        for start in (0..records).step_by(INGEST_BATCH as usize) {
            let ids = start..(start + INGEST_BATCH).min(records);
            let batch: Vec<_> = ids
                .clone()
                .map(|id| Mutation::Put {
                    id,
                    vector: vector(id, 0),
                    payload: payload(id, 0),
                })
                .collect();
            primary.write_batch(&batch).unwrap();
            model.extend(ids.map(|id| (id, (vector(id, 0), payload(id, 0)))));
        }
        let first = primary.export_log(0, usize::MAX).unwrap();
        let baseline_path = dir.path().join("baseline.vlite");
        drop(ReplicaFollower::create(&baseline_path, &first, Some(&key)).unwrap());
        let baseline = std::fs::read(&baseline_path).unwrap();
        for index in 0..commits {
            let k = index / 3;
            if index % 3 == 1 {
                assert!(primary.delete(2 * k + 1).unwrap());
                model.remove(&(2 * k + 1));
            } else {
                let id = if index % 3 == 0 { 2 * k } else { records + k };
                let (vector, payload) = (vector(id, 1), payload(id, 1));
                primary.put(id, &vector, &payload).unwrap();
                model.insert(id, (vector, payload));
            }
        }
        let tail = primary.export_log(first.last_sequence, usize::MAX).unwrap();
        let last = first.last_sequence + commits;
        assert_eq!(
            (tail.base_sequence, tail.last_sequence, tail.head_sequence),
            (first.last_sequence, last, last)
        );
        let lineage = primary.lineage().unwrap();
        assert_eq!(tail.lineage, lineage);
        primary.close().unwrap();
        Self {
            dir,
            key,
            baseline,
            baseline_sequence: first.last_sequence,
            lineage,
            tail,
            model,
        }
    }

    /// A follower opened on a fresh, synced copy of the baseline, so no
    /// dirty baseline pages are left for the apply's `sync_all`.
    fn follower(&self, name: &str) -> ReplicaFollower {
        let path = self.dir.path().join(format!("{name}.vlite"));
        let mut file = std::fs::File::create_new(&path).unwrap();
        file.write_all(&self.baseline).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let follower = self.reopen(&path);
        assert_eq!(follower.applied_sequence(), self.baseline_sequence);
        follower
    }

    fn reopen(&self, path: &Path) -> ReplicaFollower {
        ReplicaFollower::open(path, Some(&self.key)).unwrap()
    }

    /// Exact lineage, sequence and live contents after the whole tail.
    fn verify(&self, follower: &ReplicaFollower) {
        let last = self.tail.last_sequence;
        let expected = ReplicaStatus {
            lineage: self.lineage,
            applied_sequence: last,
            primary_head: last,
            lag: 0,
        };
        assert_eq!(follower.status(), expected);
        let db = follower.db();
        assert_eq!(db.lineage(), Some(self.lineage));
        assert_eq!(db.len(), self.model.len());
        for (id, (vector, payload)) in &self.model {
            let record = db.get(*id).unwrap().unwrap();
            assert!(
                &record.vector == vector && &record.payload == payload,
                "id {id}"
            );
        }
    }

    /// Checks a closed follower file is exactly the baseline plus the tail
    /// frames, then reopens and verifies it; returns the file length.
    fn verify_file(&self, path: &Path) -> usize {
        let bytes = std::fs::read(path).unwrap();
        let (prefix, appended) = bytes.split_at(self.baseline.len());
        assert!(prefix == self.baseline && appended == self.tail.frames);
        self.verify(&self.reopen(path));
        bytes.len()
    }
}

/// Applies `segment` through `apply_owned` or `apply`, timing only the call.
fn apply_timed(
    mut follower: ReplicaFollower,
    segment: &LogSegment,
    owned: bool,
) -> (Result<ReplicaFollower>, u64) {
    let started = Instant::now();
    let result = if owned {
        follower.apply_owned(segment)
    } else {
        follower.apply(segment).map(|_| follower)
    };
    (result, started.elapsed().as_nanos() as u64)
}

fn phases(samples: &[(Phase, u64)]) -> Vec<Phase> {
    samples.iter().map(|(phase, _)| *phase).collect()
}

fn syncs() -> u64 {
    crate::tests::SYNCS.with(Cell::get)
}

/// One timed sync and one timed replay per appended segment, through both
/// entry points, even when the replay rejects it; the rollback truncate's
/// own sync is not counted as the append's.
#[test]
fn hooks_time_each_appended_sync_and_replay_once() {
    assert!(start(Phase::Sync).is_none() && start(Phase::Reload).is_none());
    let fixture = Fixture::new(8, 6);
    let mut tampered = fixture.tail.clone();
    *tampered.frames.last_mut().unwrap() ^= 1;
    for owned in [false, true] {
        let follower = fixture.follower(&format!("applied-{owned}"));
        let ((applied, _), samples) = measure(|| apply_timed(follower, &fixture.tail, owned));
        let follower = applied.unwrap();
        assert_eq!(phases(&samples), [Phase::Sync, Phase::Reload]);
        fixture.verify(&follower);
        let path = follower.path().to_path_buf();
        drop(follower);
        fixture.verify_file(&path);

        let follower = fixture.follower(&format!("tampered-{owned}"));
        let before = syncs();
        let ((rejected, _), samples) = measure(|| apply_timed(follower, &tampered, owned));
        assert!(rejected.is_err());
        assert_eq!(syncs() - before, 2, "append sync and rollback sync");
        assert_eq!(phases(&samples), [Phase::Sync, Phase::Reload]);
    }
    assert!(start(Phase::Sync).is_none());
}

/// Segments that append nothing record no phase, and a measurement never
/// carries samples from an earlier apply.
#[test]
fn empty_or_rejected_segments_record_no_phase() {
    let fixture = Fixture::new(8, 6);
    let last = fixture.tail.last_sequence;
    let empty = LogSegment {
        base_sequence: last,
        frames: Vec::new(),
        ..fixture.tail.clone()
    };
    assert!(empty.is_empty());
    let mut gap = empty.clone();
    gap.base_sequence += 1;
    gap.last_sequence += 1;
    let mut foreign = empty.clone();
    foreign.lineage ^= 1;
    let mut header = empty.clone();
    header.header[0] ^= 1;
    let cases = [
        (&empty, true),
        (&fixture.tail, false),
        (&gap, false),
        (&foreign, false),
        (&header, false),
    ];
    for owned in [false, true] {
        let follower = fixture.follower(&format!("rejects-{owned}"));
        let path: PathBuf = follower.path().into();
        let ((applied, _), samples) = measure(|| apply_timed(follower, &fixture.tail, owned));
        assert_eq!(samples.len(), 2);
        let mut follower = applied.unwrap();
        for (segment, accepted) in cases {
            let ((result, _), samples) = measure(|| apply_timed(follower, segment, owned));
            assert!(samples.is_empty(), "stale or spurious {samples:?}");
            assert_eq!(result.is_ok(), accepted);
            follower = result.unwrap_or_else(|_| fixture.reopen(&path));
            fixture.verify(&follower);
        }
        drop(follower);
        fixture.verify_file(&path);
    }
}

const PROBE_SIZES: [u64; 3] = [1_000, 10_000, 100_000];
const PROBE_TAIL: u64 = 1_000;
const PROBE_REPS: usize = 5;

/// MEAS-001 apply-phase probe: per fixture size, five reps of `apply` and
/// `apply_owned` (order alternating) of the same tail on fresh copies of the
/// same baseline, then one full HNSW rebuild of the last reopened follower.
/// Prints one `MEAS001_APPLY_PHASES {json}` line once everything verified.
#[test]
#[ignore = "MEAS-001 probe; VLITE_MEAS001_APPLY_PHASES=1 and --release"]
fn meas001_apply_phase_probe() {
    assert_eq!(
        std::env::var("VLITE_MEAS001_APPLY_PHASES").as_deref(),
        Ok("1"),
        "opt-in MEAS-001 probe"
    );
    if cfg!(debug_assertions) {
        panic!("run the MEAS-001 probe with --release");
    }
    let mut results = Vec::new();
    for records in PROBE_SIZES {
        let fixture = Fixture::new(records, PROBE_TAIL);
        let mut samples = Vec::new();
        let mut final_bytes = 0;
        let mut last = None;
        for rep in 0..PROBE_REPS {
            let order = if rep % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            };
            for owned in order {
                let variant = if owned { "apply_owned" } else { "apply" };
                let follower = fixture.follower(&format!("{variant}-{rep}"));
                let ((applied, inclusive), phases) =
                    measure(|| apply_timed(follower, &fixture.tail, owned));
                let follower = applied.unwrap();
                let [(Phase::Sync, sync), (Phase::Reload, reload)] = phases[..] else {
                    panic!("unexpected phases {phases:?}");
                };
                fixture.verify(&follower);
                let path = follower.path().to_path_buf();
                drop(follower);
                final_bytes = fixture.verify_file(&path);
                last = Some(path);
                samples.push(serde_json::json!({
                    "rep": rep,
                    "variant": variant,
                    "inclusive_apply_ns": inclusive,
                    "sync_all_ns": sync,
                    "reload_with_ns": reload,
                }));
            }
        }
        let mut database = fixture.reopen(&last.unwrap()).promote();
        let started = Instant::now();
        database.build_hnsw(INDEX).unwrap();
        let rebuild_ns = started.elapsed().as_nanos() as u64;
        let queries = [
            *fixture.model.keys().next().unwrap(),
            *fixture.model.keys().nth(fixture.model.len() / 2).unwrap(),
            *fixture.model.keys().next_back().unwrap(),
        ];
        for id in queries {
            let query = &fixture.model[&id].0;
            let exact = database.search(query, 1).unwrap();
            assert_eq!(exact[0].id, id);
            let approximate = database
                .search_approximate_ready(query, 1, QUERY_EF, INDEX)
                .unwrap();
            assert_eq!(approximate, exact);
        }
        results.push(serde_json::json!({
            "baseline_records": records,
            "tail_commits": PROBE_TAIL,
            "tail_updates": PROBE_TAIL.div_ceil(3),
            "tail_deletes": (PROBE_TAIL + 1) / 3,
            "tail_inserts": PROBE_TAIL / 3,
            "live_records": fixture.model.len(),
            "baseline_sequence": fixture.baseline_sequence,
            "final_sequence": fixture.tail.last_sequence,
            "baseline_bytes": fixture.baseline.len(),
            "tail_frame_bytes": fixture.tail.frames.len(),
            "final_bytes": final_bytes,
            "samples": samples,
            "hnsw_rebuild_ns": rebuild_ns,
            "hnsw_query_ids": queries,
        }));
    }
    let report = serde_json::json!({
        "measurement": "MEAS-001 ITEM-003 follower apply phases",
        "qualified": false,
        "debug_assertions": cfg!(debug_assertions),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "fixture": "encrypted V5 single-file disk follower; ITEM-002 splitmix64 vectors, 64 dims, 64-byte payload; baseline write_batch 1,000/commit, Full durability; tail of single-mutation Full commits cycling update/delete/insert",
        "timers": {
            "inclusive_apply_ns": "the whole ReplicaFollower::apply or apply_owned call",
            "sync_all_ns": "the sync_all inside Database::replica_append",
            "reload_with_ns": "the format::reload_with inside Database::replica_reload",
        },
        "hnsw": {"m": INDEX.m, "ef_construction": INDEX.ef_construction, "seed": INDEX.seed, "query_ef": QUERY_EF},
        "reps": PROBE_REPS,
        "verified": true,
        "results": results,
    });
    println!("MEAS001_APPLY_PHASES {report}");
}
