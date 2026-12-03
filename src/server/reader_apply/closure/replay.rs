use super::*;

pub(in crate::server) enum Resumed {
    NotStarted,
    Prepared(ParentHeld),
    Drained(ResolvedClosure),
    Closed(ResolvedClosure),
}

pub(in crate::server) fn resume(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
    owner: &Owner,
) -> Result<Resumed> {
    let history = journal::load(port, index, expected, owner)?;
    let Some(receipt) = history.receipt else {
        return Ok(Resumed::NotStarted);
    };
    check_sources(port, sets, verified, &receipt)?;
    match receipt.phase {
        Phase::Prepared => {
            for held in receipt.old_holds.iter().chain(&receipt.replacement_holds) {
                require_held(port, held)?;
            }
            journal::check_owner(index, expected, owner)?;
            Ok(Resumed::Prepared(ParentHeld {
                receipt: Box::new(receipt),
                owner: owner.clone(),
                checkpoint: history
                    .digest
                    .ok_or(ClosureError::Invalid("checkpoint absent"))?,
                superseded: history.superseded,
            }))
        }
        Phase::Drained => Ok(Resumed::Drained(finish_drained(
            port, index, sets, verified, expected, owner,
        )?)),
        Phase::Closed => {
            let resolved = reresolve(
                port,
                index,
                sets,
                verified,
                expected,
                owner,
                &history
                    .digest
                    .ok_or(ClosureError::Invalid("checkpoint absent"))?,
            )?;
            journal::check_owner(index, expected, owner)?;
            Ok(Resumed::Closed(resolved))
        }
    }
}

pub(super) fn finish_drained(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
    owner: &Owner,
) -> Result<ResolvedClosure> {
    let mut history = journal::load(port, index, expected, owner)?;
    let mut receipt = history
        .receipt
        .take()
        .ok_or(ClosureError::Invalid("missing Drained"))?;
    if receipt.phase != Phase::Drained {
        return Err(ClosureError::Invalid("expected Drained"));
    }
    let drained = history
        .digest
        .ok_or(ClosureError::Invalid("missing Drained digest"))?;
    // Preflight *all* old holds before any effect: unexplained disappearance
    // must not allow release of an earlier, otherwise healthy protection.
    for held in &receipt.old_holds {
        match port.held(&held.id)? {
            Some(actual) if actual == *held && !history.settled.contains(&held.id) => {}
            None if history.intents.contains(&held.id) => {}
            _ => return Err(ClosureError::Changed("unexplained old hold")),
        }
    }
    check_sources(port, sets, verified, &receipt)?;
    check_readback(port, &receipt)?;
    for replacement in &receipt.replacement_holds {
        require_held(port, replacement)?;
    }
    for held in &receipt.old_holds {
        if history.settled.contains(&held.id) {
            continue;
        }
        check_sources(port, sets, verified, &receipt)?;
        check_readback(port, &receipt)?;
        for replacement in &receipt.replacement_holds {
            require_held(port, replacement)?;
        }
        if !history.intents.contains(&held.id) {
            require_held(port, held)?;
            history.entries = journal::append(
                index,
                expected,
                owner,
                &history.entries,
                Event::ReleaseIntent {
                    hold: held.id.clone(),
                    drained: drained.clone(),
                },
            )?;
        }
        match port.held(&held.id)? {
            Some(actual) if actual == *held => {
                journal::check_owner(index, expected, owner)?;
                let outcome = port.release(held, expected, owner);
                if port.held(&held.id)?.is_some() {
                    return Err(outcome
                        .err()
                        .unwrap_or(ClosureError::Changed("old reference release")));
                }
            }
            None => {}
            _ => return Err(ClosureError::Changed("release hold content")),
        }
        history.entries = journal::append(
            index,
            expected,
            owner,
            &history.entries,
            Event::ReleaseSettled {
                hold: held.id.clone(),
                drained: drained.clone(),
            },
        )?;
    }
    receipt.phase = Phase::Closed;
    let digest = journal::checkpoint(port, index, owner, &history.entries, &receipt)?;
    let resolved = reresolve(port, index, sets, verified, expected, owner, &digest)?;
    journal::check_owner(index, expected, owner)?;
    Ok(resolved)
}
