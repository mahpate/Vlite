use super::*;

#[test]
fn resolved_plan_preserves_the_prepared_checkpoint_across_restart() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
    let route = held.route().clone();
    let digest = held.plan_digest().unwrap();
    let checkpoint = held.checkpoint().to_owned();
    let resolved = held.finish(&fake, &fake, &env.sets, &verified).unwrap();
    assert_eq!(resolved.route(), &route);
    assert_eq!(resolved.plan_digest(), digest);
    assert_eq!(resolved.prepared_checkpoint(), checkpoint);
    assert_ne!(resolved.digest(), checkpoint);
    let Resumed::Closed(restarted) =
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Closed")
    };
    assert_eq!(restarted.route(), &route);
    assert_eq!(restarted.plan_digest(), digest);
    assert_eq!(restarted.prepared_checkpoint(), checkpoint);
}

#[test]
fn unindexed_closed_payload_is_not_a_resolution_capability() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let proof = close(&fake, &env.sets, &verified);
    fake.entries.borrow_mut().clear();
    assert!(reresolve(&fake, &env.sets, &verified, &binding, proof.digest()).is_err());
    assert!(matches!(
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap(),
        Resumed::NotStarted
    ));
}

#[test]
fn exact_hold_content_and_new_owner_takeover_are_required() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let old_owner = fake.owner.borrow().clone();
    begin(&fake, &env.sets, &verified, &binding).unwrap();
    let reference = fake.held.borrow().values().next().unwrap().clone();
    assert!(
        fake.hold(&reference.id, &reference.closure, "foreign")
            .is_err()
    );
    fake.owner.borrow_mut().fence += 1;
    fake.owner.borrow_mut().owner_digest = "b".repeat(64);
    assert!(fake.release(&reference, &binding, &old_owner).is_err());
    let owner = fake.owner.borrow().clone();
    let Resumed::Prepared(held) =
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Prepared")
    };
    held.finish(&fake, &fake, &env.sets, &verified).unwrap();
}

#[test]
fn prepared_index_crash_adopts_holds_without_duplicates() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    *fake.fail_append.borrow_mut() = true;
    assert!(begin(&fake, &env.sets, &verified, &binding).is_err());
    let held = fake.held.borrow().clone();
    assert!(!held.is_empty());
    assert!(fake.entries.borrow().is_empty());
    assert!(matches!(
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap(),
        Resumed::NotStarted
    ));
    *fake.fail_append.borrow_mut() = false;
    begin(&fake, &env.sets, &verified, &binding).unwrap();
    assert_eq!(*fake.held.borrow(), held);
}

#[test]
fn drained_partial_releases_and_unknown_outcomes_settle_exactly() {
    for released in 0..=3 {
        let (env, verified, fake) = fixture_with_old_closures(3);
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
        let pins = fake.pins.borrow().clone();
        let replacement: Vec<_> = fake
            .held
            .borrow()
            .values()
            .filter(|h| h.closure.head.epoch != 1)
            .cloned()
            .collect();
        *fake.fail_release_after.borrow_mut() = Some(released);
        *fake.lose_release_ack.borrow_mut() = released == 3;
        assert!(held.finish(&fake, &fake, &env.sets, &verified).is_err());
        *fake.fail_release_after.borrow_mut() = None;
        *fake.lose_release_ack.borrow_mut() = false;
        match resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap() {
            Resumed::Drained(resolved) => assert!(!resolved.digest().is_empty()),
            _ => panic!("not Drained"),
        }
        assert_eq!(*fake.pins.borrow(), pins);
        for h in replacement {
            assert_eq!(fake.held(&h.id).unwrap(), Some(h));
        }
        assert_eq!(
            fake.events
                .borrow()
                .iter()
                .filter(|e| e.starts_with("release:"))
                .count(),
            3
        );
    }
}

#[test]
fn unexplained_absence_and_stale_owner_never_release() {
    for stale in [false, true] {
        let (env, verified, fake) = fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
        *fake.fail_release_after.borrow_mut() = Some(0);
        assert!(held.finish(&fake, &fake, &env.sets, &verified).is_err());
        if stale {
            fake.owner.borrow_mut().fence += 1;
        } else {
            // Remove the intent to model unexplained external disappearance.
            fake.entries
                .borrow_mut()
                .retain(|e| !matches!(e.event, Event::ReleaseIntent { .. }));
            let old = fake
                .held
                .borrow()
                .values()
                .find(|h| h.closure.head.epoch == 1)
                .unwrap()
                .id
                .clone();
            fake.held.borrow_mut().remove(&old);
        }
        let remaining = fake.held.borrow().clone();
        *fake.fail_release_after.borrow_mut() = None;
        assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
        assert_eq!(*fake.held.borrow(), remaining);
    }
}

#[test]
fn unexplained_later_absence_preflights_every_old_hold_before_release() {
    for missing in [1, 2] {
        let (env, verified, fake) = fixture_with_old_closures(3);
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
        *fake.fail_release_after.borrow_mut() = Some(0);
        assert!(held.finish(&fake, &fake, &env.sets, &verified).is_err());
        let history = journal::load(&fake, &fake, &binding, &owner).unwrap();
        let receipt = history.receipt.unwrap();
        assert_eq!(receipt.phase, Phase::Drained);
        assert_eq!(receipt.old_holds.len(), 3);
        assert!(history.settled.is_empty());
        assert!(
            !fake
                .events
                .borrow()
                .iter()
                .any(|event| event.starts_with("release:"))
        );
        let absent = &receipt.old_holds[missing];
        assert!(!history.intents.contains(&absent.id));
        assert_eq!(
            fake.held.borrow_mut().remove(&absent.id),
            Some(absent.clone())
        );
        let holds = fake.held.borrow().clone();
        let entries = fake.entries.borrow().clone();
        let events = fake.events.borrow().clone();
        let journal = fake.journal.borrow().clone();
        let pins = fake.pins.borrow().clone();
        *fake.fail_release_after.borrow_mut() = None;

        assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
        assert_eq!(*fake.held.borrow(), holds, "missing position {missing}");
        assert_eq!(
            *fake.entries.borrow(),
            entries,
            "missing position {missing}"
        );
        assert_eq!(*fake.events.borrow(), events);
        assert_eq!(*fake.journal.borrow(), journal);
        assert_eq!(*fake.pins.borrow(), pins);
    }
}

#[test]
fn closed_history_requires_every_release_settled_even_with_a_valid_chain() {
    for remove_intent in [false, true] {
        let (env, verified, fake) = fixture_with_old_closures(3);
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let proof = close(&fake, &env.sets, &verified);
        let history = journal::load(&fake, &fake, &binding, &owner).unwrap();
        let receipt = history.receipt.unwrap();
        assert_eq!(receipt.phase, Phase::Closed);
        assert_eq!(history.settled.len(), receipt.old_holds.len());
        let last = &receipt.old_holds.last().unwrap().id;
        for old in &receipt.old_holds {
            assert_eq!(fake.held(&old.id).unwrap(), None);
        }
        for replacement in &receipt.replacement_holds {
            assert_eq!(
                fake.held(&replacement.id).unwrap(),
                Some(replacement.clone())
            );
        }
        {
            let mut entries = fake.entries.borrow_mut();
            let original_len = entries.len();
            entries.retain(|entry| match &entry.event {
                Event::ReleaseSettled { hold, .. } => hold != last,
                Event::ReleaseIntent { hold, .. } => !remove_intent || hold != last,
                _ => true,
            });
            assert_eq!(
                original_len - entries.len(),
                if remove_intent { 2 } else { 1 }
            );
            // Re-link the retained Closed checkpoint so only release history is invalid.
            let mut previous = None;
            for entry in entries.iter_mut() {
                entry.previous = previous;
                previous = Some(cloud::sha_hex(&encode(entry).unwrap()));
            }
            assert!(matches!(
                &entries.last().unwrap().event,
                Event::Checkpoint { digest } if digest == proof.digest()
            ));
        }
        let holds = fake.held.borrow().clone();
        let entries = fake.entries.borrow().clone();
        let events = fake.events.borrow().clone();
        let journal = fake.journal.borrow().clone();
        let pins = fake.pins.borrow().clone();

        assert!(matches!(
            journal::load(&fake, &fake, &binding, &owner),
            Err(ClosureError::Changed("closed release history"))
        ));
        assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
        assert_eq!(*fake.held.borrow(), holds);
        assert_eq!(*fake.entries.borrow(), entries);
        assert_eq!(*fake.events.borrow(), events);
        assert_eq!(*fake.journal.borrow(), journal);
        assert_eq!(*fake.pins.borrow(), pins);
    }
}

#[test]
fn prepared_finish_replay_requires_applied_route() {
    for applied in [false, true] {
        let (env, verified, fake) = fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        begin(&fake, &env.sets, &verified, &binding).unwrap();
        *fake.fail_route.borrow_mut() = !applied;
        let Resumed::Prepared(held) =
            resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap()
        else {
            panic!("not Prepared")
        };
        let before = fake.held.borrow().clone();
        let result = held.finish(&fake, &fake, &env.sets, &verified);
        assert_eq!(result.is_ok(), applied);
        if !applied {
            assert_eq!(*fake.held.borrow(), before);
        }
    }
}

#[test]
fn restart_without_index_is_not_started() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    assert!(matches!(
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap(),
        Resumed::NotStarted
    ));
}

#[test]
fn prepared_restart_takes_no_new_holds_and_missing_hold_refuses() {
    for missing in [false, true] {
        let (env, verified, fake) = fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        begin(&fake, &env.sets, &verified, &binding).unwrap();
        let holds = fake.held.borrow().clone();
        let events = fake.events.borrow().len();
        if missing {
            let id = holds.keys().next().unwrap();
            fake.held.borrow_mut().remove(id);
        }
        let result = resume(&fake, &fake, &env.sets, &verified, &binding, &owner);
        if missing {
            assert!(result.is_err());
        } else {
            assert!(matches!(result.unwrap(), Resumed::Prepared(_)));
            assert_eq!(*fake.held.borrow(), holds);
            assert_eq!(events, fake.events.borrow().len());
        }
    }
}

#[test]
fn closed_restart_reresolves_and_route_loss_refuses() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let proof = close(&fake, &env.sets, &verified);
    match resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap() {
        Resumed::Closed(resolved) => assert_eq!(resolved.digest(), proof.digest()),
        _ => panic!("not Closed"),
    }
    *fake.fail_route.borrow_mut() = true;
    assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
}

#[test]
fn malformed_foreign_and_unsupported_checkpoints_retain_protection() {
    for corruption in [
        "syntax",
        "schema",
        "foreign",
        "unknown",
        "oversize",
        "duplicate",
    ] {
        let (env, verified, fake) = fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        begin(&fake, &env.sets, &verified, &binding).unwrap();
        let Event::Checkpoint { digest } = fake.entries.borrow()[0].event.clone() else {
            panic!("checkpoint missing")
        };
        let bytes = fake.read_journal(&digest).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let bytes = match corruption {
            "syntax" => b"{".to_vec(),
            "oversize" => vec![b' '; MAX_BYTES + 1],
            "duplicate" => {
                let text = String::from_utf8(bytes).unwrap();
                text.replacen("\"phase\":", "\"phase\":\"Prepared\",\"phase\":", 1)
                    .into_bytes()
            }
            _ => {
                match corruption {
                    "schema" => value["schema"] = "future/2".into(),
                    "foreign" => value["plan"]["binding"]["operation"] = "foreign".into(),
                    "unknown" => value["plan"]["inventory"]["unknown"] = true.into(),
                    _ => unreachable!(),
                }
                serde_json::to_vec(&value).unwrap()
            }
        };
        let digest = cloud::sha_hex(&bytes);
        fake.journal.borrow_mut().insert(digest.clone(), bytes);
        fake.entries.borrow_mut()[0].event = Event::Checkpoint { digest };
        let holds = fake.held.borrow().clone();
        assert!(
            resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err(),
            "{corruption}"
        );
        assert_eq!(*fake.held.borrow(), holds);
    }
}

#[test]
fn checkpoint_decoders_are_phase_specific_and_bounded() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    begin(&fake, &env.sets, &verified, &binding).unwrap();
    let prepared = fake.journal.borrow().values().next().unwrap().clone();
    assert!(ReaderReferenceClosureReceipt::decode_checkpoint(&prepared).is_ok());
    assert!(ReaderReferenceClosureReceipt::decode(&prepared).is_err());
    let owner = fake.owner.borrow().clone();
    let Resumed::Prepared(held) =
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Prepared")
    };
    let resolved = held.finish(&fake, &fake, &env.sets, &verified).unwrap();
    let closed = fake.read_journal(resolved.digest()).unwrap();
    assert!(ReaderReferenceClosureReceipt::decode_checkpoint(&closed).is_err());
    for bytes in fake.journal.borrow().values() {
        let raw: ReaderReferenceClosureReceipt = decode(bytes).unwrap();
        if raw.phase == Phase::Drained {
            assert!(ReaderReferenceClosureReceipt::decode_checkpoint(bytes).is_ok());
            assert!(ReaderReferenceClosureReceipt::decode(bytes).is_err());
        }
    }
    assert!(ReaderReferenceClosureReceipt::decode_checkpoint(&vec![b' '; MAX_BYTES + 1]).is_err());
}

#[test]
fn ambiguous_index_appends_require_exact_readback() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    *fake.lose_append_ack.borrow_mut() = true;
    let proof = close(&fake, &env.sets, &verified);
    assert!(
        ReaderReferenceClosureReceipt::decode(&fake.read_journal(proof.digest()).unwrap()).is_ok()
    );
    assert_eq!(
        fake.entries
            .borrow()
            .iter()
            .filter(|e| matches!(e.event, Event::Checkpoint { .. }))
            .count(),
        3
    );
    let entry = fake.entries.borrow().last().unwrap().clone();
    assert!(
        fake.append(&entry).is_err(),
        "previous entry CAS must refuse"
    );
    let owner = fake.owner.borrow().clone();
    fake.owner.borrow_mut().fence += 1;
    let mut stale = entry;
    stale.previous = Some(cloud::sha_hex(
        &encode(fake.entries.borrow().last().unwrap()).unwrap(),
    ));
    assert!(fake.append(&stale).is_err());
    assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
}

#[test]
fn stale_prepared_handle_and_owner_mismatch_cannot_release() {
    for mismatch in [false, true] {
        let (env, verified, fake) = fixture();
        let binding = fake.plan.borrow().binding.clone();
        let owner = fake.owner.borrow().clone();
        let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
        let holds = fake.held.borrow().clone();
        if mismatch {
            fake.owner.borrow_mut().owner_digest = "b".repeat(64);
        } else {
            fake.owner.borrow_mut().fence += 1;
        }
        assert!(held.finish(&fake, &fake, &env.sets, &verified).is_err());
        assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
        assert_eq!(*fake.held.borrow(), holds);
    }
}

#[test]
fn drained_route_loss_and_drop_preserve_every_remaining_hold() {
    let (env, verified, fake) = fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let held = begin(&fake, &env.sets, &verified, &binding).unwrap();
    let holds = fake.held.borrow().clone();
    drop(held);
    assert_eq!(*fake.held.borrow(), holds);
    let Resumed::Prepared(held) =
        resume(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Prepared")
    };
    *fake.fail_release_after.borrow_mut() = Some(0);
    assert!(held.finish(&fake, &fake, &env.sets, &verified).is_err());
    *fake.fail_release_after.borrow_mut() = None;
    *fake.fail_route.borrow_mut() = true;
    assert!(resume(&fake, &fake, &env.sets, &verified, &binding, &owner).is_err());
    assert_eq!(*fake.held.borrow(), holds);
}
