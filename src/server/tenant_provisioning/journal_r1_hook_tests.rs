//! DD-009 E7 item 9, ruling 1: the operation journal at its R1 seam.
//! `update_journal_at` reads the journal and its ETag (the fenced read),
//! runs `change`, and writes conditioned on that ETag. Its test hook
//! (`on_journal_checked_for_test`) runs after those final checks and
//! before the write, and another attempt's proven takeover lands there: a
//! fenced mutation that read the ETag again after its checks would
//! overwrite it. A pause inside the store write
//! (`concurrent_first_claims_have_one_owner`) comes after such a read, so
//! it cannot tell.
use super::*;
use std::{cell::RefCell, rc::Rc};

type Mutation = fn(&Operations, &str, &Fence) -> Result<(), ApiError>;

/// The journal's exact bytes and ETag.
fn stored(memory: &Memory, name: &str) -> (Vec<u8>, String) {
    let blob = memory.get(name, MAX_BYTES).unwrap();
    (blob.bytes, blob.etag)
}

/// D2 at each fenced journal mutation: worker-b's claim, proven against
/// worker-a's fence 1, lands after worker-a's final checks and before its
/// write. worker-a's write loses its compare-and-swap and the same call's
/// next attempt is refused `actuator_fence_stale`; worker-b's journal
/// keeps its exact bytes and ETag, and worker-a's retry is refused with no
/// effect.
#[test]
fn journal_takeover_after_the_final_fence_check_refuses_the_stale_mutation() {
    let cases: [(&str, Mutation); 3] = [
        ("record_fenced", |ops, id, held| {
            ops.record_fenced(id, held, &action("create_app", false))
                .map(drop)
        }),
        ("observe_fenced", |ops, id, held| {
            ops.observe_fenced(id, held, 1, "arm-op-1")
        }),
        ("settle_fenced", |ops, id, held| {
            ops.settle_fenced(id, held, 1, "revision-0001")
        }),
    ];
    for (verb, mutation) in cases {
        let w = world();
        let id = accepted_id(&w);
        let a = w.ops.claim(&id, "worker-a", None).unwrap();
        assert_eq!(a, fence("worker-a", 1));
        if verb != "record_fenced" {
            // Observing and settling act on a recorded step.
            assert_eq!(
                w.ops
                    .record_fenced(&id, &a, &action("create_app", false))
                    .unwrap(),
                Decision::Dispatch(1)
            );
        }
        let name = format!("{PREFIX}/operations/{id}/journal.json");
        let before = w.ops.journal(&id).unwrap();
        let installed = Rc::new(RefCell::new(None));
        on_journal_checked_for_test(Some(Box::new({
            let (racer, id, installed) = (w.ops.clone(), id.clone(), installed.clone());
            let (memory, name) = (w.memory.clone(), name.clone());
            move || {
                // worker-a's checks passed; its If-Match write is not sent.
                let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
                let b = racer.claim(&id, "worker-b", Some(&stopped)).unwrap();
                assert_eq!(b, fence("worker-b", 2));
                *installed.borrow_mut() = Some(stored(&memory, &name));
            }
        })));
        assert_eq!(
            mutation(&w.ops, &id, &a).unwrap_err().code,
            "actuator_fence_stale",
            "{verb}"
        );
        let installed = installed
            .borrow_mut()
            .take()
            .expect("the hook ran: worker-b claimed between worker-a's final checks and its write");
        assert_eq!(
            stored(&w.memory, &name),
            installed,
            "{verb}: worker-a's write never landed"
        );
        let after = w.ops.journal(&id).unwrap();
        assert_eq!(
            (after.attempt.as_deref(), after.fence),
            (Some("worker-b"), 2),
            "{verb}"
        );
        assert_eq!(after.steps, before.steps, "{verb}");
        assert_eq!(
            mutation(&w.ops, &id, &a).unwrap_err().code,
            "actuator_fence_stale",
            "later stale {verb}"
        );
        assert_eq!(
            stored(&w.memory, &name),
            installed,
            "{verb}: no later effect"
        );
    }
}
