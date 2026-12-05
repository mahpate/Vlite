//! DD-009 E7 item 9, ruling 1: K3's resource ledger at its R1 seam, in
//! memory. `Backend::update` reads the ledger and its ETag, checks the
//! installed owner, and commits conditioned on that ETag. Its test hook
//! (`on_ledger_checked_for_test`) runs after that final check and before
//! the commit, and B's takeover lands there: a commit that read the ETag
//! again after its check would overwrite B's ledger. A pause inside the
//! store write (`takeover_rejects_paused_absent_append_at_store_cas`)
//! comes after such a read, so it cannot tell.
use super::*;
use std::{cell::RefCell, rc::Rc};

type Effect = Box<dyn Fn(&Backend<'_>) -> Result<()>>;

/// The ledger head's exact bytes and ETag.
fn stored(meta: &Memory, head: &str) -> (Vec<u8>, String) {
    let blob = meta.get(head, MAX_BYTES as u64).unwrap();
    (blob.bytes, blob.etag)
}

/// D2 at K3's index append and checkpoint admission: B takes over at
/// fence 2 after A's final owner check and before A's commit. A's commit
/// loses its compare-and-swap, B's ledger keeps its exact bytes and ETag,
/// and A's retry is refused with no effect.
#[test]
fn k3_takeover_after_the_final_owner_check_refuses_the_stale_commit() {
    for effect in ["index append", "checkpoint admission"] {
        let (env, verified, sources) = fixture();
        let verified = Rc::new(verified);
        let a = backend(&env.sets, &verified, &sources);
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
        let head = a.head_key();
        let installed = Rc::new(RefCell::new(None));
        on_ledger_checked_for_test(Some(Box::new({
            let (sets, verified, sources) = (env.sets.clone(), verified.clone(), sources.clone());
            let (meta, head, installed) = (env.meta.clone(), head.clone(), installed.clone());
            move || {
                // A passed its final owner check; its commit is not sent.
                let b = backend(&sets, &verified, &sources);
                b.take_over(&owner(2)).unwrap();
                assert_eq!(b.owner(&b.binding).unwrap(), owner(2));
                *installed.borrow_mut() = Some(stored(&meta, &head));
            }
        })));
        assert_eq!(
            run(&a),
            Err(ClosureError::Changed("closure resource CAS")),
            "stale {effect} committed"
        );
        let installed = installed
            .borrow_mut()
            .take()
            .expect("the hook ran: B took over between A's final owner check and its commit");
        assert_eq!(
            stored(&env.meta, &head),
            installed,
            "{effect}: A's write never landed"
        );
        let after = a.read().unwrap().unwrap().0;
        assert_eq!(after.owner, owner(2), "{effect}");
        assert_eq!(before.entries, after.entries, "{effect}");
        assert_eq!(before.journals, after.journals, "{effect}");
        assert_eq!(before.holds, after.holds, "{effect}");
        if let Some(digest) = &checkpoint {
            assert!(
                !after.journals.contains(digest),
                "A's payload stays unindexed evidence"
            );
        }
        assert_eq!(
            run(&a),
            Err(ClosureError::Changed("closure owner or fence")),
            "later stale {effect}"
        );
        assert_eq!(
            stored(&env.meta, &head),
            installed,
            "{effect}: no later effect"
        );
    }
}
