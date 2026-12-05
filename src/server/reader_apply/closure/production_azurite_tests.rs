//! DD-009 E7 item 9 (design report section 7, step 2; D2): K3's resource
//! ledger on the real emulator. The ledger's head and checkpoint payloads
//! (every name under the backend's root) live in Azurite, in the
//! pre-created disposable `VLITE_AZURITE_E7_CONTAINER` under a fresh
//! prefix; the enrollment, the authorization object and the pins stay in
//! the Memory fixture. Old owner A pauses at its real conditional head
//! write, after `Backend::update`'s final owner check and before the
//! request is sent; B's takeover lands and reads back; A resumes.
//!
//! The production ledger names no hold (an ABSENT plan names no closure,
//! and the reader-enrollment branch is Unavailable), so neither a hold nor
//! a release has a store effect to interleave on this tree: its index
//! append and its checkpoint admission are the ledger's only owner-fenced
//! commits after takeover.
use super::*;
use crate::server::control_state::Objects;

type Hook = Box<dyn FnOnce() + Send>;

/// The ledger (names under `root`) on the emulator under `prefix`, the
/// rest in `memory`. One armed hook runs at the next write of `head`,
/// before that request reaches the emulator.
struct Split {
    memory: Arc<dyn ObjectStore>,
    azurite: Arc<dyn ObjectStore>,
    root: String,
    prefix: String,
    head: String,
    armed: Mutex<Option<Hook>>,
}

impl Split {
    fn route(&self, name: &str) -> (&dyn ObjectStore, String) {
        if name.starts_with(&self.root) {
            (self.azurite.as_ref(), format!("{}{name}", self.prefix))
        } else {
            (self.memory.as_ref(), name.to_owned())
        }
    }

    /// The head's exact bytes and ETag on the emulator.
    fn head(&self) -> (Vec<u8>, String) {
        let blob = self.get(&self.head, MAX_BYTES as u64).unwrap();
        (blob.bytes, blob.etag)
    }
}

impl ObjectStore for Split {
    fn get(&self, name: &str, max: u64) -> std::result::Result<cloud::Blob, StoreError> {
        let (store, name) = self.route(name);
        store.get(&name, max)
    }

    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> std::result::Result<u64, StoreError> {
        let (store, name) = self.route(name);
        store.download(&name, out, max)
    }

    fn put(
        &self,
        name: &str,
        bytes: &[u8],
        cond: Cond<'_>,
    ) -> std::result::Result<String, StoreError> {
        let hook = if name == self.head {
            self.armed.lock().unwrap().take()
        } else {
            None
        };
        if let Some(hook) = hook {
            hook();
        }
        let (store, name) = self.route(name);
        store.put(&name, bytes, cond)
    }

    fn put_file(
        &self,
        name: &str,
        path: &std::path::Path,
        cond: Cond<'_>,
    ) -> std::result::Result<String, StoreError> {
        let (store, name) = self.route(name);
        store.put_file(&name, path, cond)
    }

    fn delete(&self, name: &str) -> std::result::Result<(), StoreError> {
        let (store, name) = self.route(name);
        store.delete(&name)
    }

    fn list(&self, prefix: &str) -> std::result::Result<Vec<String>, StoreError> {
        assert!(
            !prefix.starts_with(&self.root),
            "the ledger is never listed"
        );
        self.memory.list(prefix)
    }

    fn list_page(
        &self,
        prefix: &str,
        marker: Option<&str>,
        count: usize,
    ) -> std::result::Result<cloud::ObjectPage, StoreError> {
        assert!(
            !prefix.starts_with(&self.root),
            "the ledger is never listed"
        );
        self.memory.list_page(prefix, marker, count)
    }
}

type Effect = Box<dyn Fn(&Backend<'_>) -> Result<()> + Send + Sync>;

/// D2 at K3's index append and checkpoint admission: A's stale commit
/// fails at the emulator's conditional write, B's installed ledger keeps
/// its exact bytes and ETag, and A has no later effect.
#[test]
#[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
fn k3_azurite_paused_after_final_owner_check() {
    for effect in ["index append", "checkpoint admission"] {
        let (env, verified, sources) = fixture();
        let (azurite, prefix) = Objects::suffix_azurite_for_test();
        let memory = backend(&env.sets, &verified, &sources);
        let split = Arc::new(Split {
            memory: memory.store.clone(),
            azurite,
            root: memory.root.clone(),
            prefix,
            head: memory.head_key(),
            armed: Mutex::new(None),
        });
        let on_emulator = || Backend {
            store: split.clone(),
            ..backend(&env.sets, &verified, &sources)
        };
        let a = on_emulator();
        let (run, checkpoint): (Effect, Option<String>) = if effect == "index append" {
            let receipt = drained(&a);
            let entries = a.entries(&a.binding).unwrap();
            let entry = Entry {
                schema: INDEX_SCHEMA.into(),
                binding: a.binding.clone(),
                owner: owner(1),
                previous: entries
                    .last()
                    .map(|entry| cloud::sha_hex(&encode(entry).unwrap())),
                event: Event::Checkpoint {
                    digest: cloud::sha_hex(&encode(&receipt).unwrap()),
                },
            };
            (Box::new(move |backend| backend.append(&entry)), None)
        } else {
            let mut receipt = *start(&a).receipt;
            receipt.phase = Phase::Drained;
            receipt.drain = a.drain().unwrap();
            let bytes = encode(&receipt).unwrap();
            let digest = cloud::sha_hex(&bytes);
            let admitted = digest.clone();
            (
                Box::new(move |backend| backend.journal(&admitted, &bytes)),
                Some(digest),
            )
        };
        let before = a.read().unwrap().unwrap().0;
        let b = on_emulator();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        *split.armed.lock().unwrap() = Some(Box::new(move || {
            ready_tx.send(()).unwrap();
            go_rx.recv_timeout(Duration::from_secs(60)).unwrap();
        }));
        let installed = std::thread::scope(|scope| {
            let worker = scope.spawn(|| run(&a));
            ready_rx.recv_timeout(Duration::from_secs(60)).unwrap();
            // A passed its final owner check; its If-Match request is not sent.
            b.take_over(&owner(2)).unwrap();
            assert_eq!(b.owner(&b.binding).unwrap(), owner(2), "{effect}");
            let installed = split.head();
            go_tx.send(()).unwrap();
            assert!(worker.join().unwrap().is_err(), "stale {effect} committed");
            installed
        });
        assert_eq!(split.head(), installed, "{effect}: A's write never landed");
        let after = b.read().unwrap().unwrap().0;
        assert_eq!(after.owner, owner(2), "{effect}");
        assert_eq!(before.entries, after.entries, "{effect}");
        assert_eq!(before.journals, after.journals, "{effect}");
        assert_eq!(before.holds, after.holds, "{effect}");
        if let Some(digest) = &checkpoint {
            assert_eq!(
                b.read_journal(digest),
                Err(ClosureError::Changed("unadmitted checkpoint")),
                "A's payload stays unindexed evidence"
            );
        }
        assert!(run(&a).is_err(), "later stale {effect}");
        assert_eq!(split.head(), installed, "{effect}: no later effect");
    }
}
