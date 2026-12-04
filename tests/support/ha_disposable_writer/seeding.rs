//! The seeded base of the coordinator's ruling (b) on S7a's rows
//! (2026-12-04): R(E) at E=3 whose frozen base, H_seed, is a set with
//! archived checkpoints, for the rows whose restore must replay frames
//! (`during-restore-replay@2`: B11 and F02). Seeded rows run at E=3, with
//! E+1 = 4, and read H1 as H_seed in their oracles.
//!
//! 1. [`Fixture::bootstrap`]: R(2), with H1 as its base.
//! 2. The seeding writer, a disposable-v1 writer with a control on its own
//!    image root [`SEED_ROOT`] beside A's, restores H1 at E=2, claims, and
//!    publishes its own baseline: `writer_archive_baseline_confirmed`, then
//!    `writer_archive_initial_base_published`, once that first cycle ended.
//! 3. Each of [`SEED_RECORDS`] in turn: one `PUT` (204), then two archive
//!    triggers. The first starts a cycle after the record's commit, so that
//!    cycle's checkpoint holds the record. The archive runtime takes a
//!    trigger only while no cycle runs, so the second trigger's consumption
//!    proves that cycle ended, and the next record commits after it, into a
//!    checkpoint of its own. No wait is timed.
//! 4. The seeding writer stops on TERM, and `show` reads S_A(2, H_seed; H1)
//!    ([`check_serving`]): serving at 2 with its writer, H1 still the base,
//!    and the head H_seed of epoch 2, which [`check_seed_head`] requires in
//!    the seeding writer's own baseline set, naming an index.
//! 5. H_seed's index is the object its head names, [`index_key`], in the
//!    data container. [`check_seed_index`]: its bytes hash to that digest,
//!    and it lists exactly one checkpoint per seed record, each the seeding
//!    writer's at 2, contiguous from the baseline to H_seed's sequence and
//!    chain.
//! 6. `authority prepare-transfer`, conditioned on step 4's `show`, then
//!    `show`: R(3), with H_seed frozen as the base ([`check_transferred`]).
//!
//! The checks are pure functions, so a self-test refuses each single-field
//! mismatch on synthetic values.

use super::bootstrap::{AuthorityView, Bootstrap, Head, Transfer, check_transferred};
use super::capacity::sha256_hex;
use super::fixture::{AuthorityFiles, Fixture};
use super::frames::AttemptExpectation;
use super::http::RequestSpec;
use super::process::Termination;
use super::successor::{check_answer, check_serving};
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The records the seeding writer writes, each archived in a checkpoint of
/// its own: two, the fewest a `during-restore-replay@2` row needs.
pub const SEED_RECORDS: [(u64, [f32; 3]); 2] = [(1, [0.25, -1.0, 2.0]), (2, [-0.5, 3.0, 1.5])];
/// The seeding writer's image root, beside A's `a/`.
pub const SEED_ROOT: &str = "seed";
/// The schema of an HA archive index, and of each of its checkpoints.
pub const HA_INDEX_SCHEMA: &str = "vlite.cloud-backup-ha-archive/1";
pub const HA_CHECKPOINT_SCHEMA: &str = "vlite.cloud-backup-ha-checkpoint/1";
const TERM_GRACE: Duration = Duration::from_secs(20);
const KILL_GRACE: Duration = Duration::from_secs(10);

/// One checkpoint of H_seed's index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexCheckpoint {
    pub base_sequence: u64,
    pub sequence: u64,
    pub chain_sha256: String,
}

/// H_seed's archive index, read at the key its head names and checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedIndex {
    /// [`index_key`]: the object in the data container.
    pub key: String,
    /// The SHA-256 of its bytes: H_seed's `index_sha256`.
    pub sha256: String,
    pub baseline_sequence: u64,
    pub checkpoints: Vec<IndexCheckpoint>,
}

/// A seeded authority: R(3), with H_seed frozen as its base.
#[derive(Clone, Debug)]
pub struct Seeded {
    /// R(2) with H1: the seeding writer's start.
    pub bootstrap: Bootstrap,
    /// S_A(2, H_seed; H1), read once the seeding writer stopped.
    pub serving: AuthorityView,
    pub index: SeedIndex,
    pub transfer: Transfer,
    /// R(3), as `show` read it back after the transfer.
    pub recovering: AuthorityView,
}

impl Seeded {
    /// E=3, the epoch the seeded rows' writers start at.
    pub fn epoch(&self) -> u64 {
        self.recovering.epoch
    }

    /// H_seed, the frozen base the seeded rows' writers restore.
    pub fn base(&self) -> &Head {
        self.recovering
            .base
            .as_ref()
            .expect("check_transferred requires the base")
    }

    /// The lineage, unchanged since the seed publication.
    pub fn lineage(&self) -> &str {
        &self.recovering.lineage
    }

    /// The records H_seed holds, as `SuccessorProbes::seeds` names them.
    pub fn records() -> Vec<(u64, Vec<f32>)> {
        SEED_RECORDS
            .iter()
            .map(|(id, vector)| (*id, vector.to_vec()))
            .collect()
    }
}

/// Step 4's own checks of H_seed, the head [`check_serving`] returned:
/// it is not in H1's set but in the seeding writer's own baseline, and it
/// names an archive index.
pub fn check_seed_head(h1: &Head, head: &Head) -> Result<(), String> {
    if head.set_id == h1.set_id {
        return Err("H_seed is in H1's set, not the seeding writer's own baseline".into());
    }
    if head.index_sha256.is_none() {
        return Err("H_seed names no archive index".into());
    }
    Ok(())
}

/// `<prefix>sets/<set ID>/objects/<index_sha256>`: where the server keeps
/// the index `head` names, in the data container. `None` for a head that
/// names no index.
pub fn index_key(prefix: &str, head: &Head) -> Option<String> {
    head.index_sha256
        .as_ref()
        .map(|sha| format!("{prefix}sets/{}/objects/{sha}", head.set_id))
}

/// Step 5: `bytes`, read at `key`, is the index H_seed names: they hash to
/// its `index_sha256`, and the index, of H_seed's set, lists exactly
/// `records` checkpoints, each the seeding writer's at H_seed's epoch,
/// contiguous from the baseline sequence to H_seed's sequence and chain.
pub fn check_seed_index(
    head: &Head,
    key: &str,
    bytes: &[u8],
    records: usize,
) -> Result<SeedIndex, String> {
    let sha256 = head
        .index_sha256
        .clone()
        .ok_or("H_seed names no archive index")?;
    if sha256_hex(bytes) != sha256 {
        return Err("the index's bytes do not hash to H_seed's index_sha256".into());
    }
    let index: Value =
        serde_json::from_slice(bytes).map_err(|error| format!("the index is not JSON: {error}"))?;
    if index["schema"] != HA_INDEX_SCHEMA {
        return Err(format!("the index's schema is {}", index["schema"]));
    }
    if index["set_id"] != head.set_id.as_str() {
        return Err(format!("the index is of the set {}", index["set_id"]));
    }
    let baseline = index["baseline_sequence"]
        .as_u64()
        .ok_or("the index names no baseline sequence")?;
    let entries = index["checkpoints"]
        .as_array()
        .ok_or("the index lists no checkpoints")?;
    if entries.len() != records {
        return Err(format!(
            "the index lists {} checkpoints, not {records}",
            entries.len()
        ));
    }
    let (mut base, mut tip) = (baseline, None);
    let mut checkpoints = Vec::with_capacity(records);
    for (n, entry) in entries.iter().enumerate() {
        if entry["schema"] != HA_CHECKPOINT_SCHEMA {
            return Err(format!("checkpoint {n}'s schema is {}", entry["schema"]));
        }
        if entry["authority"]["epoch"].as_u64() != Some(head.epoch) {
            return Err(format!(
                "checkpoint {n} was archived at {}, not E={}",
                entry["authority"]["epoch"], head.epoch
            ));
        }
        let checkpoint = &entry["checkpoint"];
        let (Some(from), Some(to), Some(chain)) = (
            checkpoint["base_sequence"].as_u64(),
            checkpoint["sequence"].as_u64(),
            checkpoint["chain_sha256"].as_str(),
        ) else {
            return Err(format!("checkpoint {n} names no sequences or chain"));
        };
        if from != base || to <= from {
            return Err(format!(
                "checkpoint {n} spans {from} to {to}, not from {base} onwards"
            ));
        }
        checkpoints.push(IndexCheckpoint {
            base_sequence: from,
            sequence: to,
            chain_sha256: chain.to_owned(),
        });
        (base, tip) = (to, Some(chain));
    }
    if (base, tip) != (head.sequence, Some(head.chain_sha256.as_str())) {
        return Err(format!(
            "the index ends at {base}, not at H_seed's sequence {} and chain",
            head.sequence
        ));
    }
    Ok(SeedIndex {
        key: key.to_owned(),
        sha256,
        baseline_sequence: baseline,
        checkpoints,
    })
}

/// The object prefix `files`' target names.
fn target_prefix(files: &AuthorityFiles) -> HarnessResult<String> {
    let bytes = std::fs::read(&files.target)
        .map_err(|error| HarnessError::io(Kind::Fixture, "read the authority target", &error))?;
    let target: Value = serde_json::from_slice(&bytes).map_err(|error| {
        HarnessError::new(
            Kind::Fixture,
            format!("the authority target is not JSON: {error}"),
        )
    })?;
    target["prefix"]
        .as_str()
        .filter(|prefix| prefix.ends_with('/'))
        .map(str::to_owned)
        .ok_or_else(|| {
            HarnessError::new(
                Kind::Fixture,
                "the authority target names no prefix ending in /",
            )
        })
}

fn protocol(what: &str, why: String) -> HarnessError {
    HarnessError::new(Kind::Protocol, format!("{what}: {why}"))
}

impl Fixture {
    /// Steps 1 to 6 for `files`: R(3), with H_seed frozen as its base. The
    /// operator children are labelled `<label>-…`, as for
    /// [`Fixture::bootstrap`], and the seeding writer `<label>-seeder`.
    /// `deadline` bounds the seeding writer's waits and calls.
    pub fn bootstrap_seeded(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
        deadline: Instant,
    ) -> HarnessResult<Seeded> {
        let bootstrap = self.bootstrap(label, files)?;
        let epoch = bootstrap.epoch();
        let seeder = format!("{label}-seeder");
        let capability = self.capability(&seeder)?;
        let seed_files = files.writer_root(SEED_ROOT)?;
        let mut writer =
            self.spawn_writer(&seeder, seed_files.disposable().control(&capability))?;
        let pid = writer.pid();
        let failed = |why: String| {
            HarnessError::new(
                Kind::Protocol,
                format!("seeding writer {seeder} at E={epoch}: {why}"),
            )
            .with_pid(pid)
        };
        let mut control = writer.wait_control(deadline)?;
        control.go()?;
        let expected = AttemptExpectation {
            tenant: files.scope_id.clone(),
            epoch,
        };
        control.wait_attempt(&expected, deadline)?;
        control.continue_attempt()?;
        let port = writer.wait_listening(deadline)?;
        writer.wait_event(deadline, "writer_archive_baseline_confirmed", |_| true)?;
        writer.wait_event(deadline, "writer_archive_initial_base_published", |_| true)?;
        for (id, vector) in SEED_RECORDS {
            let path = format!("/v1/vectors/{id}");
            let put = port.call(
                &RequestSpec::put_json(&path, &json!({ "vector": vector })),
                deadline,
            )?;
            check_answer(&format!("PUT {path}"), &put, 204, None, epoch).map_err(failed)?;
            // The first trigger's cycle starts after the record's commit; the
            // second is taken only once that cycle ended.
            control.archive_trigger(deadline)?;
            control.archive_trigger(deadline)?;
        }
        match writer.terminate(TERM_GRACE, KILL_GRACE)? {
            Termination::AfterTerm(_) => {}
            other => {
                return Err(failed(format!(
                    "it did not stop on TERM: {}",
                    other.describe()
                )));
            }
        }
        let serving = self.show(&format!("{label}-seed-serving"), files)?;
        let head = check_serving(&bootstrap.recovering, &serving)
            .and_then(|head| check_seed_head(bootstrap.base(), &head).map(|()| head))
            .map_err(|why| protocol("the seeded record", why))?;
        let key = index_key(&target_prefix(files)?, &head)
            .ok_or_else(|| protocol("H_seed", "it names no index".into()))?;
        let object = self.get_blob(self.containers().data(), &key)?;
        let index = check_seed_index(&head, &key, &object.bytes, SEED_RECORDS.len())
            .map_err(|why| protocol("H_seed's index", why))?;
        let transfer = self.prepare_transfer(&format!("{label}-seed-transfer"), files, &serving)?;
        let recovering = self.show(&format!("{label}-seed-recovering"), files)?;
        check_transferred(&serving, &transfer, &recovering)
            .map_err(|why| protocol("the seeded transfer", why))?;
        Ok(Seeded {
            bootstrap,
            serving,
            index,
            transfer,
            recovering,
        })
    }
}
