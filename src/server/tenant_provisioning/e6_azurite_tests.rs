//! DD-009 E7 item 9 (design report section 7, step 2; D2): E6's
//! owner-checked writes on the real emulator, each paused after its final
//! check and before its conditional request is sent, while another party's
//! write lands and reads back:
//! - the seal's `SealPrepared` append and its close: the operation
//!   journal's compare-and-swap. The terminal is written only from a closed
//!   suffix's frozen manifest, by any attempt, so these two writes are
//!   where a stale owner could reach it.
//! - D8's release of the guard and of the slot, which follow the seal by
//!   any attempt: a stale release must not touch the next operation's.
//!
//! The resource under test lives in Azurite, in the pre-created disposable
//! `VLITE_AZURITE_E7_CONTAINER` under a fresh prefix; the rest of the landed
//! transfer stays in the Memory fixture.
use super::*;
use crate::server::{
    cloud_backup::{Blob, Cond, StoreError},
    control_state::ResourceOwner,
    tenant_provisioning::{
        guard::{Guards, OBJECT, State},
        suffix_seal::tests::{commit_completion, completion},
    },
};
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};

const LATER: u64 = NOW + 60_000;
/// The operation that takes the target after the transfer.
const NEXT: &str = "fedcba9876543210fedcba9876543210";
const WAIT: Duration = Duration::from_secs(60);

type Hook = Box<dyn FnOnce() + Send>;

struct Pause {
    name: String,
    skip: usize,
    hook: Hook,
}

/// Names under `root` on the emulator under `prefix`, the rest in
/// `memory`. One armed pause holds the writer of one name at one write,
/// before that request reaches the emulator.
struct Split {
    memory: Arc<dyn ObjectStore>,
    azurite: Arc<dyn ObjectStore>,
    root: String,
    prefix: String,
    armed: Mutex<Option<Pause>>,
}

impl Split {
    fn new(memory: Arc<dyn ObjectStore>, root: &str) -> Arc<Self> {
        let (azurite, prefix) = Objects::suffix_azurite_for_test();
        Arc::new(Self {
            memory,
            azurite,
            root: root.into(),
            prefix,
            armed: Mutex::new(None),
        })
    }

    fn route(&self, name: &str) -> (&dyn ObjectStore, String) {
        if name.starts_with(&self.root) {
            (self.azurite.as_ref(), format!("{}{name}", self.prefix))
        } else {
            (self.memory.as_ref(), name.to_owned())
        }
    }

    /// Holds the writer of `name` at its write after the next `skip` ones,
    /// until `go`: the receiver hears that it is held.
    fn pause(&self, name: &str, skip: usize) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        *self.armed.lock().unwrap() = Some(Pause {
            name: name.into(),
            skip,
            hook: Box::new(move || {
                ready_tx.send(()).unwrap();
                go_rx.recv_timeout(WAIT).unwrap();
            }),
        });
        (ready_rx, go_tx)
    }

    /// `name`'s exact bytes and ETag, or None when it does not exist.
    fn object(&self, name: &str) -> Option<(Vec<u8>, String)> {
        match self.get(name, 1 << 20) {
            Ok(blob) => Some((blob.bytes, blob.etag)),
            Err(StoreError::NotFound) => None,
            Err(error) => panic!("{name}: {error:?}"),
        }
    }
}

impl ObjectStore for Split {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        let (store, name) = self.route(name);
        store.get(&name, max)
    }

    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        let (store, name) = self.route(name);
        store.download(&name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        let hook = {
            let mut armed = self.armed.lock().unwrap();
            let fire = match armed.as_mut() {
                Some(pause) if pause.name == name => {
                    if pause.skip == 0 {
                        true
                    } else {
                        pause.skip -= 1;
                        false
                    }
                }
                _ => false,
            };
            if fire {
                armed.take().map(|pause| pause.hook)
            } else {
                None
            }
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
    ) -> Result<String, StoreError> {
        let (store, name) = self.route(name);
        store.put_file(&name, path, cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        let (store, name) = self.route(name);
        store.delete(&name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        if !prefix.starts_with(&self.root) {
            return self.memory.list(prefix);
        }
        self.azurite
            .list(&format!("{}{prefix}", self.prefix))?
            .into_iter()
            .map(|name| {
                name.strip_prefix(&self.prefix)
                    .map(str::to_owned)
                    .ok_or_else(|| StoreError::Failed("a foreign name".into()))
            })
            .collect()
    }
}

/// The operation's directory on the emulator: a copy of the landed
/// transfer's operation objects, and E1's operations over it.
fn journal_on_emulator(lab: &Landed) -> (Arc<Split>, Operations) {
    let root = lab.operations.name(&lab.intent.operation_id, "");
    let split = Split::new(lab.memory.clone(), &root);
    for name in lab.memory.names() {
        if name.starts_with(&root) {
            split
                .put(&name, &lab.memory.raw(&name).unwrap(), Cond::Create)
                .unwrap();
        }
    }
    let ops = Operations::new(split.clone(), lab.operations.prefix.clone());
    (split, ops)
}

fn claim(ops: &Operations, objects: &Objects, lab: &Landed, attempt: &str) -> SuffixOwned {
    let predecessor = ops.suffix_predecessor(&lab.intent.operation_id).unwrap();
    ops.claim_suffix(objects, &lab.intent, attempt, &lab.landed, &predecessor)
        .unwrap()
}

/// E4: the successor route at E+1, published over a tenant never routed,
/// and the slot's receipt.
fn publish(objects: &Objects, lab: &Landed, owned: &SuffixOwned) -> (Route, Receipt) {
    let route = Route::dedicated_for_test(TENANT, lab.landed.epoch());
    let published = objects
        .update(NOW, |s| {
            s.transfer_route(
                TENANT,
                &lab.intent.operation_id,
                owned.lifecycle_generation(),
                None,
                &route,
                s.generation() + 1,
                &"7".repeat(64),
            )
        })
        .unwrap();
    let Slot::Reserved {
        receipt: Some(receipt),
        ..
    } = &published.lifecycle(TENANT).unwrap().slot
    else {
        panic!("no route receipt")
    };
    (route, receipt.clone())
}

/// The kinds of the suffix's committed events, in order.
fn kinds(ops: &Operations, operation_id: &str) -> Vec<String> {
    ops.read_suffix_events(operation_id)
        .unwrap()
        .events
        .iter()
        .map(|payload| {
            serde_json::to_value(&payload.event).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// D2 at the seal: old owner A resolved its completion and seals; it is
/// held at its `SealPrepared` append's, then at its close's, journal write,
/// after its final owner check (`suffix_owned`, inside the journal's
/// compare-and-swap). B's suffix claim lands and reads back. A's write
/// fails at the emulator, the journal keeps B's exact bytes and ETag, the
/// suffix stays open with no terminal, and A has no later effect.
#[test]
#[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
fn e6_seal_azurite_paused_after_final_owner_check() {
    for (write, skip) in [("SealPrepared append", 0), ("close", 1)] {
        let committed: &[&str] = if skip == 0 {
            &["CompletionResolved"]
        } else {
            &["CompletionResolved", "SealPrepared"]
        };
        let lab = Landed::new();
        let (split, ops) = journal_on_emulator(&lab);
        let operation = lab.intent.operation_id.clone();
        let a = claim(&ops, &lab.objects, &lab, "suffix-a");
        let (_, receipt) = publish(&lab.objects, &lab, &a);
        let resolved = commit_completion(
            &ops,
            &a,
            &completion(&lab.intent, &a, &lab.landed, &receipt),
        );
        let snapshot = lab.objects.read().unwrap().0;
        let journal = ops.name(&operation, "journal.json");
        let terminal = ops.name(&operation, "terminal.json");
        let (ready, go) = split.pause(&journal, skip);
        let installed = std::thread::scope(|scope| {
            let worker = scope
                .spawn(|| ops.seal_transfer_suffix(&lab.intent, &a, &resolved, &snapshot, NOW));
            ready.recv_timeout(WAIT).unwrap();
            // A passed its final owner check; its If-Match request is not sent.
            let b = claim(&ops, &lab.objects, &lab, "suffix-b");
            ops.suffix_holds(&b).unwrap();
            let installed = split.object(&journal).unwrap();
            go.send(()).unwrap();
            let refused = worker.join().unwrap().unwrap_err();
            assert_eq!(refused.code, "actuator_fence_stale", "{write}");
            installed
        });
        assert_eq!(
            split.object(&journal),
            Some(installed.clone()),
            "{write}: A's write never landed"
        );
        let state = ops.journal(&operation).unwrap();
        assert!(!state.closed, "{write}");
        assert_eq!(state.attempt.as_deref(), Some("suffix-b"), "{write}");
        assert_eq!(kinds(&ops, &operation), committed, "{write}");
        assert_eq!(split.object(&terminal), None, "{write}: no terminal");
        assert!(
            ops.seal_transfer_suffix(&lab.intent, &a, &resolved, &snapshot, LATER)
                .is_err(),
            "later stale {write}"
        );
        assert_eq!(
            split.object(&journal),
            Some(installed),
            "{write}: no later effect"
        );
        assert_eq!(split.object(&terminal), None, "{write}: no later terminal");
    }
}

/// D2 at D8's guard release: finisher A of the sealed transfer reads its
/// write-enabled, suffix-owned guard and is held at its release write.
/// Another finisher releases it and the next operation holds the target.
/// A's release fails at the emulator, the next operation's guard keeps its
/// exact bytes and ETag, and A's retry refuses with no effect.
#[test]
#[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
fn e6_guard_release_azurite_paused_after_final_owner_check() {
    let split = Split::new(Arc::new(Memory::default()), "");
    let guards = Guards::new(split.clone(), "");
    let operation = "1".repeat(32);
    let owner = ResourceOwner {
        operation_id: operation.clone(),
        lifecycle_generation: 1,
        attempt: "suffix-a".into(),
        fence: 1,
    };
    guards.hold(TENANT, &operation).unwrap();
    guards.take_over_suffix(TENANT, &owner, || Ok(())).unwrap();
    guards.handoff_suffix(TENANT, &owner, || Ok(())).unwrap();
    let (ready, go) = split.pause(OBJECT, 0);
    let installed = std::thread::scope(|scope| {
        let worker = scope.spawn(|| guards.release(TENANT, &operation));
        ready.recv_timeout(WAIT).unwrap();
        // A read the guard and passed its checks; its If-Match request is not sent.
        let b = Guards::new(split.clone(), "");
        assert_eq!(
            b.release(TENANT, &operation).unwrap().state,
            State::Released
        );
        let next = b.hold(TENANT, NEXT).unwrap();
        assert_eq!(
            (next.state, next.operation_id.as_str()),
            (State::Held, NEXT)
        );
        let installed = split.object(OBJECT).unwrap();
        go.send(()).unwrap();
        assert_eq!(
            worker.join().unwrap().unwrap_err().code,
            "lifecycle_guard_conflict"
        );
        installed
    });
    assert_eq!(
        split.object(OBJECT),
        Some(installed.clone()),
        "A's release never landed"
    );
    let current = guards.current().unwrap().unwrap();
    assert_eq!(
        (current.state, current.operation_id.as_str()),
        (State::Held, NEXT)
    );
    assert_eq!(
        guards.release(TENANT, &operation).unwrap_err().code,
        "lifecycle_guard_held",
        "a later stale release"
    );
    assert_eq!(split.object(OBJECT), Some(installed), "no later effect");
}

/// D2 at D8's slot release: finisher A of the sealed transfer checks the
/// slot (this transfer's, reserved at L, holding the receipt its terminal
/// sealed) in `Objects::update_guarded`. The control state's own test step
/// (`on_prepared_for_test`), which runs after that check and before the
/// version-conditioned write, lets another finisher release the slot and
/// the next operation reserve after it. A's release fails at the emulator,
/// the next operation's reservation keeps its exact bytes and ETag, and A's
/// retry refuses with no effect. Since nothing reads the control state
/// between that step and A's write, a release that read its version again
/// after its check would land here too.
#[test]
#[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
fn e6_slot_release_azurite_paused_after_final_owner_check() {
    let lab = Landed::new();
    let split = Split::new(lab.memory.clone(), "");
    let control = "control.json";
    let objects = Objects::new(split.clone(), control);
    let operation = lab.intent.operation_id.clone();
    let history = lab
        .objects
        .no_reader_route_history(TENANT, &operation, 1)
        .unwrap();
    split
        .put(
            &format!(
                "{control}.transfer-history/{}.json",
                history.reservation.digest
            ),
            &lab.memory.raw(&history.reservation.name).unwrap(),
            Cond::Create,
        )
        .unwrap();
    objects.create(lab.objects.read().unwrap().0, NOW).unwrap();
    let ops = &lab.operations;
    let a = claim(ops, &objects, &lab, "suffix-a");
    let (route, receipt) = publish(&objects, &lab, &a);
    let resolved = commit_completion(ops, &a, &completion(&lab.intent, &a, &lab.landed, &receipt));
    let sealed = ops
        .seal_transfer_suffix(&lab.intent, &a, &resolved, &objects.read().unwrap().0, NOW)
        .unwrap();
    let installed = Arc::new(Mutex::new(None));
    let step = {
        let split = split.clone();
        let finisher = Operations::new(lab.memory.clone(), lab.operations.prefix.clone());
        let intent = lab.intent.clone();
        let operation = operation.clone();
        let terminal = sealed.digest().to_owned();
        let anchor = control_state::route_digest(&route);
        let installed = installed.clone();
        move || {
            // A checked the slot; its If-Match request is not sent.
            let objects = Objects::new(split.clone(), control);
            let released = finisher.release_suffix(&objects, &intent, LATER).unwrap();
            assert_eq!(released.digest(), terminal);
            objects
                .update(LATER, |s| {
                    s.reserve_after(
                        TENANT,
                        NEXT,
                        Kind::SetReaders,
                        &"9".repeat(64),
                        (&operation, &terminal),
                        &anchor,
                    )
                })
                .unwrap();
            *installed.lock().unwrap() = split.object(control);
        }
    };
    control_state::on_prepared_for_test(Some(Box::new(step)));
    assert_eq!(
        ops.release_suffix(&objects, &lab.intent, LATER)
            .unwrap_err()
            .code,
        "actuator_not_owner"
    );
    let installed = installed
        .lock()
        .unwrap()
        .clone()
        .expect("the other finisher and the next operation wrote while A was held");
    assert_eq!(
        split.object(control),
        Some(installed.clone()),
        "A's release never landed"
    );
    assert!(matches!(
        &objects.read().unwrap().0.lifecycle(TENANT).unwrap().slot,
        Slot::Reserved { operation_id, .. } if operation_id == NEXT
    ));
    assert_eq!(
        ops.release_suffix(&objects, &lab.intent, LATER)
            .unwrap_err()
            .code,
        "actuator_not_owner",
        "a later stale release"
    );
    assert_eq!(split.object(control), Some(installed), "no later effect");
}
