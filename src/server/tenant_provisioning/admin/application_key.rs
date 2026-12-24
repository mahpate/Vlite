//! One application key per activated encrypted Create, independent of its
//! immutable Pending validator. The control CAS owns the generation, not
//! the best-effort completion record for the administrator's action.
use super::*;

pub(super) fn view(snapshot: &Snapshot, intent: &Intent) -> Value {
    match snapshot.application_key(&intent.tenant_id, &intent.operation_id) {
        Some((generation, id)) => json!({"generation":generation, "credential_id":id}),
        None => Value::Null,
    }
}

fn stale() -> ApiError {
    conflict(
        "application_key_stale",
        "read the current application key; replace an existing key explicitly if its token was lost",
    )
}

fn released(
    ops: &Operations,
    snapshot: &Snapshot,
    intent: &Intent,
    actor: &str,
    request: &ActionRequest,
) -> Result<u64, ApiError> {
    let op = &intent.operation_id;
    if actor != intent.principal
        || !matches!(&intent.payload, Payload::Create { archive_target: Some(target), .. } if target.deployment_id.is_some())
    {
        return Err(aca::application_unavailable());
    }
    let journal = ops.journal(op)?;
    let terminal = ops.terminal(op)?.ok_or_else(aca::application_unavailable)?;
    let current = tokens(intent, snapshot, &journal, Some(&terminal));
    let TerminalOutcome::Succeeded { receipt } = terminal.outcome else {
        return Err(aca::application_unavailable());
    };
    if terminal.tenant_id != intent.tenant_id
        || terminal.request_digest != intent.request_digest
        || current.operation_generation != request.expected_operation_generation
        || current.lifecycle_generation != request.expected_lifecycle_generation
        || current.receipt != request.expected_receipt
        || recorded_seed(&journal).is_none_or(|seed| seed.lineage != receipt.lineage)
    {
        return Err(aca::application_unavailable());
    }
    let validator = ops.delivered(op)?;
    if !snapshot.records_publication(
        &intent.tenant_id,
        op,
        validator.generation,
        &validator.credential_id,
        &validator.revoked,
    ) {
        return Err(aca::application_unavailable());
    }
    aca::application_writer(ops, snapshot, intent, &receipt)?;
    Ok(receipt.lineage)
}

fn expected(request: &ActionRequest) -> Option<(u64, &str)> {
    request
        .delivery_generation
        .zip(request.credential_id.as_deref())
}

pub(super) fn check(
    ops: &Operations,
    snapshot: &Snapshot,
    intent: &Intent,
    actor: &str,
    request: &ActionRequest,
) -> Result<u64, ApiError> {
    let lineage = released(ops, snapshot, intent, actor, request)?;
    if snapshot.application_key(&intent.tenant_id, &intent.operation_id) != expected(request) {
        return Err(stale());
    }
    Ok(lineage)
}

pub(super) struct Minted {
    candidate: credentials::Candidate,
    token: String,
    generation: u64,
}

pub(super) fn publish(
    d: &Deployments,
    intent: &Intent,
    actor: &str,
    request: &ActionRequest,
    at: u64,
) -> Result<Minted, ApiError> {
    let grant = request.grant.as_ref().ok_or_else(state_invalid)?;
    let (snapshot, _) = d.objects.read()?;
    let lineage = check(&d.ops, &snapshot, intent, actor, request)?;
    let (candidate, token) = credentials::candidate(
        &intent.tenant_id,
        lineage,
        &grant.name,
        &grant.operations,
        grant.graphs.as_deref(),
        grant.expires_unix_ms,
        at,
    )?;
    let generation = request
        .delivery_generation
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(stale)?;
    d.objects.update(at, |current| {
        // Recheck even an unfinished action and every lost ETag race. Only
        // one attempt can consume this exact predecessor (or initial absence).
        if check(&d.ops, current, intent, actor, request)? != lineage {
            return Err(aca::application_unavailable());
        }
        current.with_application_key(
            &intent.tenant_id,
            &intent.operation_id,
            expected(request),
            &candidate,
            now(),
        )
    })?;
    Ok(Minted {
        candidate,
        token,
        generation,
    })
}

impl Minted {
    pub(super) fn deliver(
        self,
        d: &Deployments,
        intent: &Intent,
        actor: &str,
        request: &ActionRequest,
        observed: &Value,
    ) -> Result<String, ApiError> {
        let (snapshot, _) = d.objects.read()?;
        released(&d.ops, &snapshot, intent, actor, request)?;
        if !snapshot.publishes_application_key(
            &intent.tenant_id,
            &intent.operation_id,
            self.generation,
            &self.candidate,
            now(),
        ) || *observed != view(&snapshot, intent)
        {
            return Err(stale());
        }
        Ok(self.token)
    }
}
