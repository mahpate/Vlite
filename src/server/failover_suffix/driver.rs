//! Ordered, restartable suffix orchestration. Production adapters remain gated by D9.
#![cfg_attr(not(test), allow(dead_code))]

use super::{ResolvedSuffixCompletion, SuffixPending, SuffixResult, contract};
use crate::server::{
    ApiError, cloud_backup as cloud, control_state,
    reader_apply::closure,
    tenant_provisioning::{Operations, SuffixOwned, TransferLanded},
};

pub(in crate::server) enum PortError {
    Pending(contract::PendingReason),
    Unresolved(contract::ReceiptRef),
    Refused(ApiError),
}

pub(in crate::server) struct IdentityContext {
    pub reservation_id: String,
    pub reservation_generation: u64,
    pub context_digest: String,
    pub measurement_profile: String,
}

pub(in crate::server) trait HandoffPort {
    /// Read first; adopt an applied handoff. Fence a new effect at its resource.
    fn hand_over(&self, landed: &TransferLanded) -> Result<contract::ReceiptRef, PortError>;
}
pub(in crate::server) trait StartupPort {
    fn claim(&self, landed: &TransferLanded) -> Result<contract::StartupBinding, PortError>;
}
pub(in crate::server) trait AdmissionPort {
    fn first_head(
        &self,
        landed: &TransferLanded,
        startup: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, PortError>;
    fn admitted(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<contract::ReceiptRef, PortError>;
}
pub(in crate::server) struct RoutePlan {
    pub tenant: String,
    pub operation_id: String,
    pub lifecycle_generation: u64,
    pub expected_route: Option<String>,
    pub route: control_state::Route,
    pub route_generation: u64,
    pub proof_digest: String,
}
pub(in crate::server) struct RouteTarget {
    pub expected_route: Option<String>,
    pub route: control_state::Route,
}
pub(in crate::server) trait RoutePort {
    /// Adapters re-read the slot/resource version and check the suffix owner at
    /// the final CAS; a retry must repeat both checks (D2).
    fn target(
        &self,
        landed: &TransferLanded,
        startup: &contract::StartupBinding,
        planned: &closure::Route,
    ) -> Result<RouteTarget, PortError>;
    fn publish(&self, plan: &RoutePlan) -> Result<contract::RouteBinding, PortError>;
    fn read(&self, plan: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError>;
}
pub(in crate::server) trait ClosureReplayPort {
    /// Install the supplied owner through fenced takeover before replay.
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        startup: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError>;
    fn resume(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::Resumed, PortError>;
    fn begin(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError>;
    fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError>;
    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError>;
    fn reresolve(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, PortError>;
}
pub(in crate::server) enum VolumeOutcome {
    Committed(contract::ReceiptRef),
    Pending(Vec<contract::PendingReason>),
}
pub(in crate::server) trait ClassificationPort {
    /// Return the complete closed roster in its native order.
    fn rounds(
        &self,
        identity: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError>;
    fn assess(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError>;
}
pub(in crate::server) trait SuffixPorts {
    type Handoff: HandoffPort;
    type Startup: StartupPort;
    type Admission: AdmissionPort;
    type Route: RoutePort;
    type Closure: ClosureReplayPort;
    type Classification: ClassificationPort;
    fn handoff(&self) -> &Self::Handoff;
    fn startup(&self) -> &Self::Startup;
    fn admission(&self) -> &Self::Admission;
    fn route(&self) -> &Self::Route;
    fn closure(&self) -> &Self::Closure;
    fn classification(&self) -> &Self::Classification;
}

pub(in crate::server) fn run_suffix(
    ops: &Operations,
    owned: &SuffixOwned,
    landed: &TransferLanded,
    context: &IdentityContext,
    ports: &impl SuffixPorts,
) -> Result<SuffixResult, ApiError> {
    let mut run = Run::new(ops, owned, landed, context)?;
    match run.drive(landed, ports) {
        Ok(()) => resolve_completion(ops, owned, landed, context, ports),
        Err(error) => outcome(error),
    }
}

pub(in crate::server) fn resolve_completion(
    ops: &Operations,
    owned: &SuffixOwned,
    landed: &TransferLanded,
    context: &IdentityContext,
    ports: &impl SuffixPorts,
) -> Result<SuffixResult, ApiError> {
    let mut run = Run::new(ops, owned, landed, context)?;
    let completion = match run.completion(landed, ports) {
        Ok(completion) => completion,
        Err(error) => return outcome(error),
    };
    let digest = hash(&completion).map_err(|error| match error {
        PortError::Refused(error) => error,
        _ => unreachable!("encoding errors are refusals"),
    })?;
    let event = contract::SuffixEvent::CompletionResolved {
        identity: run.identity.clone(),
        completion: Box::new(completion),
    };
    if let Err(error) = run.acting().and_then(|()| run.record(event, None)) {
        return outcome(error);
    }
    Ok(SuffixResult::Complete(ResolvedSuffixCompletion {
        _resolved: (),
        digest,
    }))
}

fn outcome(error: PortError) -> Result<SuffixResult, ApiError> {
    let reason = match error {
        PortError::Refused(error) => return Err(error),
        // S3's review L5: an `Invalid` Pending is definitive (waiting
        // cannot make it valid), so it is visible at warn while custody is
        // kept; every other Pending is a wait.
        PortError::Pending(reason) if reason.category == "Invalid" => {
            log::warn!(
                "suffix Pending, custody kept ({}): {}",
                reason.category,
                reason.subject
            );
            "suffix evidence pending"
        }
        PortError::Pending(reason) => {
            log::debug!("suffix Pending ({}): {}", reason.category, reason.subject);
            "suffix evidence pending"
        }
        PortError::Unresolved(receipt) => {
            log::warn!(
                "suffix outcome unresolved: {} at {}",
                receipt.locator,
                receipt.revision
            );
            "suffix effect unresolved"
        }
    };
    Ok(SuffixResult::Pending(SuffixPending { reason }))
}

fn pending(category: &str, subject: &str) -> PortError {
    PortError::Pending(contract::PendingReason {
        category: category.into(),
        subject: subject.into(),
    })
}

fn changed(subject: &str) -> PortError {
    pending("Changed", subject)
}

/// Startup evidence counts only at the epoch T moved to. T writes its
/// successor at E+1 with no writer (`AuthorityStore::transfer_exact`), the
/// successor's one claim takes that record's epoch unchanged
/// (`AuthorityStore::claim`), and every `TransferLanded` carries the epoch
/// of T's sealed candidate (`failover_lifecycle::sealed`). Evidence at any
/// other epoch, even one above every floor E4 checks, is never acted on.
/// `completion` needs no second check: it requires the events recorded
/// after this one.
fn at_t(landed: &TransferLanded, startup: &contract::StartupBinding) -> Result<(), PortError> {
    if startup.epoch == landed.epoch() {
        Ok(())
    } else {
        Err(changed("startup evidence is not at T's epoch"))
    }
}

fn hash(value: &impl serde::Serialize) -> Result<String, PortError> {
    serde_json::to_vec(value)
        .map(|bytes| cloud::sha_hex(&bytes))
        .map_err(|_| {
            PortError::Refused(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "operation_state_invalid",
                "suffix evidence encoding failed",
            ))
        })
}

fn checkpoint(binding: &closure::Binding, digest: &str) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator: format!("reader-closure/{}", binding.operation),
        digest: digest.into(),
        revision: digest.into(),
    }
}

fn owner(
    identity: &contract::SuffixIdentity,
    owned: &SuffixOwned,
) -> Result<closure::Owner, PortError> {
    Ok(closure::Owner {
        owner_digest: hash(&(&identity.operation_id, &identity.attempt))?,
        fence: owned.fence_generation(),
    })
}

struct Run<'a> {
    ops: &'a Operations,
    owned: &'a SuffixOwned,
    identity: contract::SuffixIdentity,
    log: contract::SuffixLog,
}

impl<'a> Run<'a> {
    fn new(
        ops: &'a Operations,
        owned: &'a SuffixOwned,
        landed: &TransferLanded,
        context: &IdentityContext,
    ) -> Result<Self, ApiError> {
        let identity = owned.identity(landed, context)?;
        let log = ops.read_suffix_events(owned.operation_id())?;
        Ok(Self {
            ops,
            owned,
            identity,
            log,
        })
    }

    fn acting(&self) -> Result<(), PortError> {
        if self.owned.cancellation_requested() {
            return Err(changed("operation cancelled"));
        }
        self.ops
            .suffix_holds(self.owned)
            .map_err(PortError::Refused)
    }

    // A quarantine's step key is its preceding closed round, not its receipt's locator.
    fn prior(
        &self,
        event: &contract::SuffixEvent,
        volume: Option<&str>,
    ) -> Option<&contract::SuffixEvent> {
        let mut round = None;
        let mut found = None;
        for payload in &self.log.events {
            let old = &payload.event;
            if old.identity() != &self.identity {
                continue;
            }
            if let contract::SuffixEvent::RoundClosed { round: closed, .. } = old {
                round = Some(closed.volume.as_str());
            }
            let same = match (event, old) {
                (
                    contract::SuffixEvent::RoundClosed { round: next, .. },
                    contract::SuffixEvent::RoundClosed { round: old, .. },
                ) => next.volume == old.volume,
                (
                    contract::SuffixEvent::QuarantineCommitted { .. },
                    contract::SuffixEvent::QuarantineCommitted { .. },
                ) => round == volume,
                _ => std::mem::discriminant(old) == std::mem::discriminant(event),
            };
            if same {
                found = Some(old);
            }
        }
        found
    }

    fn require(
        &self,
        event: &contract::SuffixEvent,
        volume: Option<&str>,
    ) -> Result<(), PortError> {
        if self.prior(event, volume) == Some(event) {
            Ok(())
        } else {
            Err(changed("fresh suffix evidence differs from its event"))
        }
    }

    fn record(
        &mut self,
        event: contract::SuffixEvent,
        volume: Option<&str>,
    ) -> Result<(), PortError> {
        let completed = self.log.events.iter().rposition(|payload| {
            matches!(&payload.event, contract::SuffixEvent::CompletionResolved { identity, .. }
                if identity == &self.identity)
        });
        if matches!(event, contract::SuffixEvent::CompletionResolved { .. })
            && completed.is_some_and(|position| {
                self.log.events[position + 1..].iter().any(|payload| {
                    !matches!(&payload.event, contract::SuffixEvent::SealPrepared { identity, .. }
                        if identity == &self.identity)
                })
            })
        {
            return Err(changed("completion is followed by non-seal evidence"));
        }
        if let Some(prior) = self.prior(&event, volume) {
            return if prior == &event {
                Ok(())
            } else if matches!(event, contract::SuffixEvent::PendingClassification { .. })
                && completed.is_none()
            {
                self.append(event)
            } else {
                Err(changed("fresh suffix evidence differs from its event"))
            };
        }
        if completed.is_some() {
            return Err(changed("completed suffix evidence changed"));
        }
        self.append(event)
    }

    fn append(&mut self, event: contract::SuffixEvent) -> Result<(), PortError> {
        if !event.settling() {
            self.acting()?;
        }
        let result = self.ops.append_suffix_event(self.owned, &event);
        // F1: absolutely no intervening store operation after an ambiguous append.
        let fresh = self.ops.read_suffix_events(self.owned.operation_id());
        match fresh {
            Ok(log)
                if log.events.last().is_some_and(|tail| {
                    tail.event == event && tail.event.identity() == &self.identity
                }) =>
            {
                self.log = log;
                Ok(())
            }
            _ => {
                if let Err(error) = result {
                    log::warn!("suffix append unconfirmed: {}", error.message);
                }
                Err(PortError::Unresolved(contract::ReceiptRef {
                    locator: format!("operations/{}/journal.json", self.identity.operation_id),
                    digest: hash(&event)?,
                    revision: (self.log.events.len() + 1).to_string(),
                }))
            }
        }
    }

    fn prepared(&mut self, binding: &closure::Binding, digest: &str) -> Result<(), PortError> {
        if self.owned.cancellation_requested() {
            return Ok(());
        }
        self.record(
            contract::SuffixEvent::ReaderPlanPrepared {
                identity: self.identity.clone(),
                receipt: checkpoint(binding, digest),
            },
            None,
        )
    }

    /// E5 driver review F1: K3 can durably supersede the plan this identity
    /// recorded and the run stop before E1 records the successor. A replay
    /// adopts K3's resumed checkpoint only as exactly that one step: K3
    /// validated and chained it from the checkpoint this identity recorded
    /// last, under this binding (the recorded receipt names both), this
    /// owner appended it, and `resume` re-proved every hold. Anything else,
    /// including any evidence recorded after the old plan, keeps `record`'s
    /// refusal.
    fn held_prepared(
        &mut self,
        binding: &closure::Binding,
        held: &closure::ParentHeld,
        owner: &closure::Owner,
    ) -> Result<(), PortError> {
        if self.owned.cancellation_requested() {
            return Ok(());
        }
        let last = self
            .log
            .events
            .iter()
            .rev()
            .map(|payload| &payload.event)
            .find(|event| event.identity() == &self.identity);
        let adopt = held.superseded().is_some_and(|step| {
            step.owner() == owner
                && matches!(last, Some(contract::SuffixEvent::ReaderPlanPrepared { receipt, .. })
                    if *receipt == checkpoint(binding, step.predecessor()))
        });
        if adopt {
            return self.append(contract::SuffixEvent::ReaderPlanPrepared {
                identity: self.identity.clone(),
                receipt: checkpoint(binding, held.checkpoint()),
            });
        }
        self.prepared(binding, held.checkpoint())
    }

    fn route_plan(
        &self,
        landed: &TransferLanded,
        ports: &impl SuffixPorts,
        startup: &contract::StartupBinding,
        admission: &contract::ReceiptRef,
        planned: &closure::Route,
        prepared: &str,
    ) -> Result<RoutePlan, PortError> {
        let target = ports.route().target(landed, startup, planned)?;
        if control_state::route_digest(&target.route) != planned.sha256
            || target.route.tenant != self.identity.tenant
            || target.route.epoch != Some(startup.epoch)
            || target.route.binding_generation != planned.binding_generation
        {
            return Err(changed("route target differs from the reader plan"));
        }
        Ok(RoutePlan {
            tenant: self.identity.tenant.clone(),
            operation_id: self.identity.operation_id.clone(),
            lifecycle_generation: self.identity.lifecycle_generation,
            expected_route: target.expected_route,
            route: target.route,
            route_generation: planned.generation,
            proof_digest: hash(&(startup, admission, prepared))?,
        })
    }

    fn route_binding(
        &self,
        plan: &RoutePlan,
        plan_digest: &str,
        actual: &contract::RouteBinding,
    ) -> Result<(), PortError> {
        let receipt = control_state::Receipt {
            operation_id: self.identity.operation_id.clone(),
            request_digest: self.identity.request_digest.clone(),
            generation: plan.route_generation,
            route_digest: control_state::route_digest(&plan.route),
            lineage: plan.route.lineage,
            epoch: plan
                .route
                .epoch
                .ok_or_else(|| changed("route epoch absent"))?,
            proof_digest: plan.proof_digest.clone(),
        };
        let expected = contract::RouteBinding {
            receipt: contract::ReceiptRef {
                locator: format!("control-state/lifecycle/{}", self.identity.tenant),
                digest: hash(&receipt)?,
                revision: plan.route_generation.to_string(),
            },
            generation: plan.route_generation,
            route_digest: receipt.route_digest,
            plan_digest: plan_digest.into(),
        };
        if *actual == expected {
            Ok(())
        } else {
            Err(changed("route receipt differs from the reader plan"))
        }
    }

    fn observe_route(
        &mut self,
        plan: &RoutePlan,
        digest: &str,
        route: contract::RouteBinding,
    ) -> Result<(), PortError> {
        self.route_binding(plan, digest, &route)?;
        self.record(
            contract::SuffixEvent::RouteObserved {
                identity: self.identity.clone(),
                route,
            },
            None,
        )
    }

    fn drive(
        &mut self,
        landed: &TransferLanded,
        ports: &impl SuffixPorts,
    ) -> Result<(), PortError> {
        self.record(
            contract::SuffixEvent::LandedBound {
                identity: self.identity.clone(),
                receipt: contract::ReceiptRef {
                    locator: format!("operations/{}/transfer", landed.phase_two_id()),
                    digest: landed.receipt().into(),
                    revision: landed.phase_two_id().into(),
                },
            },
            None,
        )?;
        // The frozen handoff port has no observation-only verb. Under cancellation
        // do not dispatch it; the remaining read-only/settling ports may still run.
        if !self.owned.cancellation_requested() {
            self.acting()?;
            let receipt = ports.handoff().hand_over(landed)?;
            self.record(
                contract::SuffixEvent::HandoffConfirmed {
                    identity: self.identity.clone(),
                    receipt,
                },
                None,
            )?;
        }
        let claim = ports.startup().claim(landed)?;
        at_t(landed, &claim)?;
        self.record(
            contract::SuffixEvent::ClaimObserved {
                identity: self.identity.clone(),
                startup: claim.clone(),
            },
            None,
        )?;
        let startup = ports.admission().first_head(landed, &claim)?;
        at_t(landed, &startup)?;
        self.record(
            contract::SuffixEvent::FirstHeadObserved {
                identity: self.identity.clone(),
                startup: startup.clone(),
            },
            None,
        )?;
        let admission = ports.admission().admitted(&startup)?;
        self.record(
            contract::SuffixEvent::AdmissionConfirmed {
                identity: self.identity.clone(),
                receipt: admission.clone(),
            },
            None,
        )?;
        let binding = ports.closure().binding(&self.identity, &startup)?;
        let owner = owner(&self.identity, self.owned)?;
        let resumed = ports.closure().resume(&binding, &owner)?;
        let mut state = match resumed {
            closure::Resumed::NotStarted => {
                self.acting()?;
                closure::Resumed::Prepared(ports.closure().begin(&binding, &owner)?)
            }
            resumed => resumed,
        };
        // A conflict may create one new chained plan in this run. A second conflict
        // is also superseded, but left for the next run rather than spinning.
        let mut superseded = false;
        let readers = loop {
            match state {
                closure::Resumed::Prepared(held) => {
                    self.held_prepared(&binding, &held, &owner)?;
                    let plan_digest = held
                        .plan_digest()
                        .map_err(|_| changed("reader plan encoding"))?;
                    let plan = self.route_plan(
                        landed,
                        ports,
                        &startup,
                        &admission,
                        held.route(),
                        held.checkpoint(),
                    )?;
                    let route = match ports.route().read(&plan)? {
                        Some(route) => route,
                        None => {
                            self.acting()?;
                            match ports.route().publish(&plan) {
                                Ok(published) => {
                                    let readback = ports.route().read(&plan)?.ok_or_else(|| {
                                        PortError::Unresolved(published.receipt.clone())
                                    })?;
                                    if readback != published {
                                        return Err(PortError::Unresolved(published.receipt));
                                    }
                                    readback
                                }
                                Err(PortError::Refused(error))
                                    if error.code == "control_state_generation_mismatch" =>
                                {
                                    self.acting()?;
                                    let next = ports.closure().supersede(held)?;
                                    self.append(contract::SuffixEvent::ReaderPlanPrepared {
                                        identity: self.identity.clone(),
                                        receipt: checkpoint(&binding, next.checkpoint()),
                                    })?;
                                    if superseded {
                                        return Err(changed("route plan superseded"));
                                    }
                                    superseded = true;
                                    state = closure::Resumed::Prepared(next);
                                    continue;
                                }
                                Err(error) => return Err(error),
                            }
                        }
                    };
                    self.observe_route(&plan, &plan_digest, route)?;
                    break ports.closure().finish(held)?;
                }
                closure::Resumed::Closed(readers) | closure::Resumed::Drained(readers) => {
                    self.prepared(&binding, readers.prepared_checkpoint())?;
                    let plan = self.route_plan(
                        landed,
                        ports,
                        &startup,
                        &admission,
                        readers.route(),
                        readers.prepared_checkpoint(),
                    )?;
                    let route = ports
                        .route()
                        .read(&plan)?
                        .ok_or_else(|| changed("published route absent"))?;
                    self.observe_route(&plan, readers.plan_digest(), route)?;
                    break readers;
                }
                closure::Resumed::NotStarted => unreachable!("NotStarted handled before routing"),
            }
        };
        let closed = checkpoint(&binding, readers.digest());
        self.record(
            contract::SuffixEvent::ReaderClosed {
                identity: self.identity.clone(),
                receipt: closed.clone(),
            },
            None,
        )?;
        let rounds = ports.classification().rounds(&self.identity)?;
        validate_rounds(&rounds)?;
        for round in rounds {
            self.record(
                contract::SuffixEvent::RoundClosed {
                    identity: self.identity.clone(),
                    round: round.clone(),
                },
                None,
            )?;
            if self.owned.cancellation_requested() {
                return self.classification_pending(
                    &round,
                    vec![contract::PendingReason {
                        category: "Changed".into(),
                        subject: "operation cancelled".into(),
                    }],
                    &closed,
                );
            }
            self.acting()?;
            let assessment = match ports
                .classification()
                .assess(&self.identity, &round, &readers)
            {
                Ok(assessment) => assessment,
                Err(PortError::Pending(reason)) => VolumeOutcome::Pending(vec![reason]),
                Err(error) => return Err(error),
            };
            match assessment {
                VolumeOutcome::Committed(receipt) => self.record(
                    contract::SuffixEvent::QuarantineCommitted {
                        identity: self.identity.clone(),
                        receipt,
                    },
                    Some(&round.volume),
                )?,
                VolumeOutcome::Pending(reasons) => {
                    return self.classification_pending(&round, reasons, &closed);
                }
            }
        }
        Ok(())
    }

    fn classification_pending(
        &mut self,
        round: &contract::VolumeRoundRef,
        reasons: Vec<contract::PendingReason>,
        closed: &contract::ReceiptRef,
    ) -> Result<(), PortError> {
        self.record(
            contract::SuffixEvent::PendingClassification {
                identity: self.identity.clone(),
                pending: contract::PendingClassification {
                    rounds: vec![round.clone()],
                    reasons,
                    evidence: round.dependencies.clone(),
                    unresolved_actions: vec![],
                    checkpoint: closed.clone(),
                },
            },
            None,
        )?;
        Err(pending("Missing", "volume classification pending"))
    }

    fn completion(
        &self,
        landed: &TransferLanded,
        ports: &impl SuffixPorts,
    ) -> Result<contract::SuffixCompletion, PortError> {
        self.acting()?;
        let claim = ports.startup().claim(landed)?;
        self.require(
            &contract::SuffixEvent::ClaimObserved {
                identity: self.identity.clone(),
                startup: claim.clone(),
            },
            None,
        )?;
        let startup = ports.admission().first_head(landed, &claim)?;
        self.require(
            &contract::SuffixEvent::FirstHeadObserved {
                identity: self.identity.clone(),
                startup: startup.clone(),
            },
            None,
        )?;
        let admission = ports.admission().admitted(&startup)?;
        self.require(
            &contract::SuffixEvent::AdmissionConfirmed {
                identity: self.identity.clone(),
                receipt: admission.clone(),
            },
            None,
        )?;
        let binding = ports.closure().binding(&self.identity, &startup)?;
        let closed = self
            .log
            .events
            .iter()
            .rev()
            .find_map(|payload| match &payload.event {
                contract::SuffixEvent::ReaderClosed { identity, receipt }
                    if identity == &self.identity =>
                {
                    Some(receipt)
                }
                _ => None,
            })
            .ok_or_else(|| pending("Missing", "reader Closed event absent"))?;
        let readers = ports.closure().reresolve(
            &binding,
            &owner(&self.identity, self.owned)?,
            &closed.digest,
        )?;
        let reader_closed = checkpoint(&binding, readers.digest());
        self.require(
            &contract::SuffixEvent::ReaderClosed {
                identity: self.identity.clone(),
                receipt: reader_closed.clone(),
            },
            None,
        )?;
        self.require(
            &contract::SuffixEvent::ReaderPlanPrepared {
                identity: self.identity.clone(),
                receipt: checkpoint(&binding, readers.prepared_checkpoint()),
            },
            None,
        )?;
        let plan = self.route_plan(
            landed,
            ports,
            &startup,
            &admission,
            readers.route(),
            readers.prepared_checkpoint(),
        )?;
        let route = ports
            .route()
            .read(&plan)?
            .ok_or_else(|| pending("Missing", "route receipt absent"))?;
        self.route_binding(&plan, readers.plan_digest(), &route)?;
        self.require(
            &contract::SuffixEvent::RouteObserved {
                identity: self.identity.clone(),
                route: route.clone(),
            },
            None,
        )?;
        let rounds = ports.classification().rounds(&self.identity)?;
        validate_rounds(&rounds)?;
        // Comparing the entire roster also detects removed volumes, not just changed ones.
        let recorded: Vec<_> = self
            .log
            .events
            .iter()
            .filter_map(|payload| match &payload.event {
                contract::SuffixEvent::RoundClosed { identity, round }
                    if identity == &self.identity =>
                {
                    Some(round.clone())
                }
                _ => None,
            })
            .collect();
        if rounds != recorded {
            return Err(changed("closed volume roster differs from its events"));
        }
        let mut quarantines = Vec::new();
        for round in &rounds {
            self.require(
                &contract::SuffixEvent::RoundClosed {
                    identity: self.identity.clone(),
                    round: round.clone(),
                },
                None,
            )?;
            self.acting()?;
            let receipt = match ports
                .classification()
                .assess(&self.identity, round, &readers)?
            {
                VolumeOutcome::Committed(receipt) => receipt,
                VolumeOutcome::Pending(_) => {
                    return Err(pending("Missing", "classification is not committed"));
                }
            };
            self.require(
                &contract::SuffixEvent::QuarantineCommitted {
                    identity: self.identity.clone(),
                    receipt: receipt.clone(),
                },
                Some(&round.volume),
            )?;
            quarantines.push(receipt);
        }
        let completion = contract::SuffixCompletion {
            schema: "vlite.transfer-suffix.completion.v1".into(),
            identity: self.identity.clone(),
            startup,
            admission,
            route,
            reader_closed,
            rounds,
            quarantines,
        };
        if !completion.valid() {
            return Err(pending("Invalid", "invalid suffix completion"));
        }
        self.acting()?;
        Ok(completion)
    }
}

fn validate_rounds(rounds: &[contract::VolumeRoundRef]) -> Result<(), PortError> {
    let mut volumes = std::collections::BTreeSet::new();
    if rounds.is_empty()
        || rounds.len() > 128
        || rounds.iter().any(|round| !volumes.insert(&round.volume))
    {
        return Err(pending(
            "Invalid",
            "closed volume roster is empty, duplicate or unbounded",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
