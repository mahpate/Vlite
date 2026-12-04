//! Hidden, loopback-only driver for the membership Azurite interleavings.

use std::{
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use super::*;
use crate::server::{
    cloud_backup::{Blob, Target, azure},
    image_quarantine::MeasurementProfile,
};

struct Owner;

impl MembershipOwnership for Owner {
    fn check(&self, _: &Seal) -> Evidence<()> {
        Ok(())
    }
}

struct PausedHead {
    inner: Arc<dyn ObjectStore>,
    once: AtomicBool,
    reached: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl ObjectStore for PausedHead {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.inner.get(name, max)
    }

    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        self.inner.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], condition: Cond<'_>) -> Result<String, StoreError> {
        if name.ends_with("/members/head.json") && self.once.swap(false, Ordering::SeqCst) {
            self.reached
                .send(())
                .map_err(|error| StoreError::Failed(error.to_string()))?;
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30))
                .map_err(|error| StoreError::Failed(error.to_string()))?;
        }
        self.inner.put(name, bytes, condition)
    }

    fn put_file(&self, name: &str, path: &Path, condition: Cond<'_>) -> Result<String, StoreError> {
        self.inner.put_file(name, path, condition)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.inner.delete(name)
    }

    fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
        Err(StoreError::Failed("membership must never list".into()))
    }
}

fn draft(prefix: &str, nonce: u64) -> MemberDraft {
    MemberDraft {
        nonce: format!("{nonce:032x}"),
        context: Context {
            writer_profile: "disposable-v1".into(),
            incarnation: "0123456789abcdef".into(),
            scope: "membership-azurite".into(),
            lineage: "00000000000000aa".into(),
            store_prefix: prefix.into(),
            measurement: Some(MeasurementProfile {
                measurement_profile_id: "membership-fixture.1".into(),
                capacity_profile_digest: "c".repeat(64),
            }),
        },
        volume: "f".repeat(32),
        provenance: Provenance {
            replica: None,
            process: Process::Unavailable,
            binary_sha256: "e".repeat(64),
        },
        expected: Expected {
            revision: "b".repeat(32),
            etag: "\"membership-fixture\"".into(),
            base: BaseRef {
                set_id: "20261202T000000Z-0123456789abcdef".into(),
                epoch: 1,
                sequence: 4,
                manifest_sha256: "c".repeat(64),
            },
        },
        registered_unix_ms: 1,
    }
}

fn seal(epoch: u64) -> Seal {
    Seal {
        operation_id: format!("membership-race-{epoch}"),
        lifecycle_generation: 1,
        fence: 1,
        transfer_digest: "d".repeat(64),
        successor_epoch: epoch + 1,
        sealed_unix_ms: 2,
    }
}

/// Exercises both orders of the registration/seal CAS at the real backend.
/// The caller owns a fresh disposable emulator container and its cleanup.
pub fn membership_azurite_race(target_json: &[u8], emulator_key: Vec<u8>) -> Result<(), String> {
    let target: Target = serde_json::from_slice(target_json).map_err(|error| error.to_string())?;
    if target.auth != crate::server::cloud_backup::AuthMode::EmulatorSharedKey {
        return Err("membership harness requires the loopback emulator".into());
    }
    let sets = azure::connect(&target, Some(emulator_key)).map_err(|error| format!("{error:?}"))?;
    let (store, prefix) = sets.coordination();
    for epoch in 1..=2 {
        let ledger = Membership::open(store.as_ref(), &prefix, epoch)?;
        ledger.register(draft(&prefix, 1))?;
        let (reached_tx, reached) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let paused = PausedHead {
            inner: store.clone(),
            once: AtomicBool::new(true),
            reached: reached_tx,
            release: Mutex::new(release_rx),
        };
        std::thread::scope(|scope| -> Result<(), String> {
            let prefix = &prefix;
            let pending = scope.spawn(move || {
                let ledger = Membership::open(&paused, prefix, epoch)?;
                if epoch == 1 {
                    ledger.register(draft(prefix, 2)).map(|_| ())
                } else {
                    ledger
                        .seal(seal(epoch), &Owner)
                        .map(|_| ())
                        .map_err(|error| format!("{error:?}"))
                }
            });
            reached
                .recv_timeout(Duration::from_secs(30))
                .map_err(|error| error.to_string())?;
            let competing = if epoch == 1 {
                ledger
                    .seal(seal(epoch), &Owner)
                    .map(|_| ())
                    .map_err(|error| format!("{error:?}"))
            } else {
                ledger.register(draft(prefix, 2)).map(|_| ())
            };
            release.send(()).map_err(|error| error.to_string())?;
            let pending = pending
                .join()
                .map_err(|_| "membership race thread panicked")?;
            competing?;
            if epoch == 1 {
                if pending != Err(sealed_refusal(epoch)) {
                    return Err(format!("late registration was not fenced: {pending:?}"));
                }
            } else {
                pending?;
            }
            Ok(())
        })?;
        let roster = ledger.sealed().map_err(|error| format!("{error:?}"))?;
        if roster.members.len() != epoch as usize {
            return Err(format!("wrong sealed membership in epoch {epoch}"));
        }
        let restarted = Membership::open(store.as_ref(), &prefix, epoch)?;
        if restarted.sealed() != Ok(roster.clone()) {
            return Err("membership changed after restart".into());
        }
        for member in &roster.members {
            if restarted.member(&roster, &member.nonce) != Ok(member.clone()) {
                return Err("membership resolver changed after restart".into());
            }
        }
    }
    Ok(())
}
