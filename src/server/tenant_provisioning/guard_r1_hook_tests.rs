//! DD-009 E7 item 9, ruling 1: the lifecycle guard at its R1 seam.
//! `Guards::move_to` reads the guard and its ETag, checks the holder and
//! the transition, and writes conditioned on that ETag. Its test hook
//! (`on_guard_checked_for_test`) runs after that final check and before
//! the write, and the operation's suffix owner takes the guard over and
//! hands it off there: a transition that read the ETag again after its
//! check would erase both. A pause inside the store write
//! (`writes_are_compare_and_swap`) comes after such a read, so it cannot
//! tell.
use super::tests::{OPERATION, TENANT};
use super::*;
use crate::server::cloud_backup::fake::Memory;
use crate::server::control_state::ResourceOwner;
use std::{cell::RefCell, rc::Rc};

const PREFIX: &str = "target/";

/// The guard's exact bytes and ETag.
fn stored(memory: &Memory) -> (Vec<u8>, String) {
    let blob = memory
        .get(&format!("{PREFIX}{OBJECT}"), MAX_GUARD_BYTES)
        .unwrap();
    (blob.bytes, blob.etag)
}

/// D2 at the holder's generic `enable_writes` and `release`: after the
/// holder's final check and before its write, the operation's suffix
/// owner installs itself (`take_over_suffix`) and makes its fenced
/// handoff (`handoff_suffix`, write-enabled). The stale transition loses
/// its compare-and-swap and the handed-off guard keeps its exact bytes
/// and ETag. A retried generic `enable_writes` is refused
/// `lifecycle_guard_suffix_owned` with no effect; a retried `release`
/// would be a new decision on the handed-off guard (owner review R-F1
/// keeps the terminal release), so it is not retried here.
#[test]
fn guard_suffix_handoff_after_the_final_check_refuses_the_stale_transition() {
    let suffix = ResourceOwner {
        operation_id: OPERATION.into(),
        lifecycle_generation: 1,
        attempt: "suffix-a".into(),
        fence: 1,
    };
    for to in [State::WriteEnabled, State::Released] {
        let memory = Arc::new(Memory::default());
        let guards = Guards::new(memory.clone(), PREFIX);
        guards.hold(TENANT, OPERATION).unwrap();
        let installed = Rc::new(RefCell::new(None));
        on_guard_checked_for_test(Some(Box::new({
            let (memory, suffix, installed) = (memory.clone(), suffix.clone(), installed.clone());
            move || {
                // The holder's check passed; its If-Match write is not sent.
                let b = Guards::new(memory.clone(), PREFIX);
                b.take_over_suffix(TENANT, &suffix, || Ok(())).unwrap();
                let (handed, _) = b.handoff_suffix(TENANT, &suffix, || Ok(())).unwrap();
                assert_eq!(handed.state, State::WriteEnabled);
                *installed.borrow_mut() = Some(stored(&memory));
            }
        })));
        let stale = match to {
            State::WriteEnabled => guards.enable_writes(TENANT, OPERATION),
            _ => guards.release(TENANT, OPERATION),
        };
        assert_eq!(
            stale.unwrap_err().code,
            "lifecycle_guard_conflict",
            "{to:?}"
        );
        let installed = installed.borrow_mut().take().expect(
            "the hook ran: the suffix owner acted between the holder's check and its write",
        );
        assert_eq!(
            stored(&memory),
            installed,
            "{to:?}: the stale write never landed"
        );
        let current = guards.current().unwrap().unwrap();
        assert_eq!(current.state, State::WriteEnabled, "{to:?}");
        assert_eq!(current.suffix_owner, Some(suffix.clone()), "{to:?}");
        if to == State::WriteEnabled {
            assert_eq!(
                guards.enable_writes(TENANT, OPERATION).unwrap_err().code,
                "lifecycle_guard_suffix_owned",
                "a later stale enable"
            );
        }
        assert_eq!(stored(&memory), installed, "{to:?}: no later effect");
    }
}
