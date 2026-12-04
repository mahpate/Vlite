//! DD-009 slice E, E6: the seal and the release of a completed transfer
//! suffix ([`super`]), over a real landed T. The reservation, the binding,
//! T and its handoff run through the transfer verbs' own functions, the
//! suffix's claim and log through E1's, and the route through E4's
//! `transfer_route`. E5's driver is not here yet, so the completion is
//! committed the way its step 10 will commit it ([`commit_completion`]).
use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef, WriterProfile},
    cloud_backup::fake::{Fault, Memory, Op},
    credentials,
    tenant_provisioning::guard::{Guards, State},
    tenants,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
/// The operation that reserves the tenant after the transfer.
const NEXT: &str = "fedcba9876543210fedcba9876543210";
const CONTROL: &str = "control/state.json";
const PREFIX: &str = "ops";
const AUTHORITY: &str = "authority/";
const NOW: u64 = 1_700_000_000_000;
const LATER: u64 = NOW + 60_000;

/// A named edit of a completion, of the control state's JSON, or of a
/// manifest; a control-state edit may name the code it is refused with.
type CompletionEdit = (&'static str, fn(&mut contract::SuffixCompletion));
type StateEdit = (&'static str, fn(&mut Value));
type ManifestEdit = (&'static str, fn(&mut Manifest));
type RefusedEdit = (&'static str, fn(&mut Value), &'static str);

/// Evidence a suffix step resolved, retained under `name`.
fn evidence(name: &str) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator: format!("evidence/{name}"),
        digest: sha256_hex(name.as_bytes()),
        revision: "\"1\"".into(),
    }
}

/// The identity of the suffix `owned` of the transfer `intent`, whose T is
/// `landed`.
fn identity(
    intent: &Intent,
    owned: &SuffixOwned,
    landed: &TransferLanded,
) -> contract::SuffixIdentity {
    let Payload::Transfer { target, .. } = &intent.payload else {
        unreachable!("a transfer")
    };
    contract::SuffixIdentity {
        tenant: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        phase_two_id: landed.phase_two_id().into(),
        request_digest: intent.request_digest.clone(),
        target_digest: sha256_hex(&serde_json::to_vec(target).unwrap()),
        authority_store_id: target.authority_store_id.clone(),
        authority_prefix: target.authority_prefix.clone(),
        lifecycle_generation: owned.lifecycle_generation(),
        attempt: owned.attempt().into(),
        fence: owned.fence_generation(),
        reservation_id: landed.phase_two_id().into(),
        reservation_generation: 1,
        transfer_receipt: owned.transfer_receipt().into(),
        context_digest: "d".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

/// The completion E5's driver resolves for the suffix `owned` of `intent`
/// over `receipt`, its slot's route receipt, named the way the frozen
/// route binding names it: one volume round and its quarantine.
pub(in crate::server::tenant_provisioning) fn completion(
    intent: &Intent,
    owned: &SuffixOwned,
    landed: &TransferLanded,
    receipt: &Receipt,
) -> contract::SuffixCompletion {
    contract::SuffixCompletion {
        schema: "vlite.transfer-suffix.completion.v1".into(),
        identity: identity(intent, owned, landed),
        startup: contract::StartupBinding {
            claim: evidence("claim"),
            epoch: receipt.epoch,
            writer: "writer-next".into(),
            nonce: "nonce-1".into(),
            first_head: Some(evidence("first-head")),
        },
        admission: evidence("admission"),
        route: contract::RouteBinding {
            receipt: contract::ReceiptRef {
                locator: format!("control-state/lifecycle/{}", intent.tenant_id),
                digest: sha256_hex(&serde_json::to_vec(receipt).unwrap()),
                revision: receipt.generation.to_string(),
            },
            generation: receipt.generation,
            route_digest: receipt.route_digest.clone(),
            plan_digest: "b".repeat(64),
        },
        reader_closed: evidence("closed"),
        rounds: vec![contract::VolumeRoundRef {
            volume: "volume-1".into(),
            round: "round-1".into(),
            roster_revision: "roster-etag".into(),
            inventory_revision: "inventory-etag".into(),
            dependencies: vec![evidence("dependency")],
        }],
        quarantines: vec![evidence("quarantine-1")],
    }
}

/// What the driver returns for `completion`: its digest.
fn resolved(completion: &contract::SuffixCompletion) -> ResolvedSuffixCompletion {
    ResolvedSuffixCompletion::for_test(sha256_hex(&serde_json::to_vec(completion).unwrap()))
}

/// Commits `completion` as the suffix's step 10 (`CompletionResolved`) and
/// returns what the driver would.
pub(in crate::server::tenant_provisioning) fn commit_completion(
    ops: &Operations,
    owned: &SuffixOwned,
    completion: &contract::SuffixCompletion,
) -> ResolvedSuffixCompletion {
    ops.append_suffix_event(
        owned,
        &contract::SuffixEvent::CompletionResolved {
            identity: completion.identity.clone(),
            completion: Box::new(completion.clone()),
        },
    )
    .unwrap();
    resolved(completion)
}

fn dump(memory: &Memory) -> Vec<(String, Vec<u8>)> {
    memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect()
}

/// A managed target whose old writer published a head at E=1, for a known
/// tenant that was never routed, transferred to E=2: reserved, bound, T
/// landed and handed over (the guard write-enabled) by the attempt
/// `prefix`, and journaled.
struct Lab {
    memory: Arc<Memory>,
    target: Arc<Memory>,
    ops: Operations,
    objects: Objects,
    authority: transfer::Authority,
    intent: Intent,
    landed: TransferLanded,
}

impl Lab {
    fn new() -> Self {
        let memory = Arc::new(Memory::default());
        let deployments = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let objects = Objects::new(memory.clone(), CONTROL);
        let ops = Operations::new(memory.clone(), PREFIX);
        let (credentials, _) = credentials::tests::issued(&[], 0x77);
        let known = tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)]);
        objects
            .create(Snapshot::import(&credentials, Some(&known)).unwrap(), NOW)
            .unwrap();
        let target = Arc::new(Memory::default());
        let store = AuthorityStore::new(target.clone(), AUTHORITY.into());
        let created = store
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (claim, claimed) = store.claim(&created, 42).unwrap();
        store
            .advance_head(
                &claim,
                &claimed,
                HeadRef {
                    epoch: 1,
                    set_id: "20261118T000000Z-0123456789abcdef".into(),
                    manifest_sha256: "c".repeat(64),
                    index_sha256: Some("d".repeat(64)),
                    sequence: 10,
                    chain_sha256: "e".repeat(64),
                },
            )
            .unwrap();
        let authority = transfer::Authority::new(
            target.clone(),
            AUTHORITY,
            "https://target.example/container",
        );
        let report = transfer::report(&objects, &authority, TENANT).unwrap();
        let mut binding = report["target"].clone();
        binding["target_id"] = "dedicated".into();
        binding["app_resource_id"] =
            "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer"
                .into();
        binding["environment_resource_id"] =
            "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env"
                .into();
        binding["route_receipt_digest"] = "a".repeat(64).into();
        let payload = Payload::Transfer {
            tenant_id: TENANT.into(),
            target: serde_json::from_value(binding).unwrap(),
            acknowledgement: TransferAcknowledgement {
                report_id: report["report"]["report_id"].as_str().unwrap().into(),
                expected_epoch: DecimalU64::from(report["report"]["epoch"].as_u64().unwrap()),
                expected_revision: report["report"]["revision"].as_str().unwrap().into(),
            },
        };
        let intent = ops
            .accept("admin", "transfer", &payload, &[], NOW)
            .unwrap()
            .intent;
        let Payload::Transfer { target: bound, .. } = &intent.payload else {
            unreachable!("a transfer")
        };
        let marked = transfer::check(&authority, TENANT, bound).unwrap();
        transfer::reserve(&ops, &objects, &intent, &marked, NOW).unwrap();
        transfer::bind(&ops, &objects, &authority, &intent).unwrap();
        let transferred =
            transfer::work(deployments.slots(), &ops, &authority, &intent, "prefix").unwrap();
        transfer::record(&ops, &intent, &transferred).unwrap();
        let landed = transfer::landed(&ops, &intent).unwrap().unwrap();
        assert!(!landed.headless(), "T moved a head");
        Self {
            memory,
            target,
            ops,
            objects,
            authority,
            intent,
            landed,
        }
    }

    fn op(&self) -> &str {
        &self.intent.operation_id
    }

    fn claim(&self, attempt: &str) -> SuffixOwned {
        let predecessor = self.ops.suffix_predecessor(self.op()).unwrap();
        self.ops
            .claim_suffix(
                &self.objects,
                &self.intent,
                attempt,
                &self.landed,
                &predecessor,
            )
            .unwrap()
    }

    /// The successor's route at E+1, with a reader endpoint or none
    /// (decision 32).
    fn route(&self, reader: bool) -> Route {
        let mut route = Route::dedicated_for_test(TENANT, self.landed.epoch());
        if !reader {
            route.reader = None;
        }
        route
    }

    /// E4: publishes `route` and its receipt at the next generation,
    /// anchored on `expected` (`None`: the bootstrap of a tenant never
    /// routed); the slot's receipt.
    fn publish(
        &self,
        owned: &SuffixOwned,
        expected: Option<&str>,
        route: &Route,
    ) -> Result<Receipt, ApiError> {
        let published = self.objects.update(NOW, |s| {
            s.transfer_route(
                TENANT,
                self.op(),
                owned.lifecycle_generation(),
                expected,
                route,
                s.generation() + 1,
                &"7".repeat(64),
            )
        })?;
        match &published.lifecycle(TENANT).unwrap().slot {
            Slot::Reserved {
                receipt: Some(receipt),
                ..
            } => Ok(receipt.clone()),
            slot => panic!("no receipt: {slot:?}"),
        }
    }

    fn completion(&self, owned: &SuffixOwned, receipt: &Receipt) -> contract::SuffixCompletion {
        completion(&self.intent, owned, &self.landed, receipt)
    }

    fn resolve(
        &self,
        owned: &SuffixOwned,
        completion: &contract::SuffixCompletion,
    ) -> ResolvedSuffixCompletion {
        commit_completion(&self.ops, owned, completion)
    }

    /// Steps 1-10 done by the attempt `suffix-a`, over a successor route
    /// with a reader endpoint or none.
    fn completed(&self, reader: bool) -> (SuffixOwned, Receipt, ResolvedSuffixCompletion) {
        let owned = self.claim("suffix-a");
        let receipt = self.publish(&owned, None, &self.route(reader)).unwrap();
        let completion = self.resolve(&owned, &self.completion(&owned, &receipt));
        (owned, receipt, completion)
    }

    fn end(
        &self,
        owned: &SuffixOwned,
        completion: &ResolvedSuffixCompletion,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        transfer::end_suffix(
            &self.ops,
            &self.objects,
            &self.authority,
            &self.intent,
            owned,
            completion,
            now,
        )
    }

    fn finish(&self, now: u64) -> Result<Sealed, ApiError> {
        transfer::finish_suffix(&self.ops, &self.objects, &self.authority, &self.intent, now)
    }

    fn slot(&self) -> Slot {
        self.objects
            .read()
            .unwrap()
            .0
            .lifecycle(TENANT)
            .unwrap()
            .slot
            .clone()
    }

    /// The guard's state and holder.
    fn guard(&self) -> (State, String) {
        let guard = Guards::new(self.target.clone(), AUTHORITY)
            .current()
            .unwrap()
            .unwrap();
        (guard.state, guard.operation_id)
    }

    fn terminal(&self) -> Option<Vec<u8>> {
        self.memory.raw(&self.ops.name(self.op(), "terminal.json"))
    }

    /// The kinds of the suffix's committed events, in order.
    fn events(&self) -> Vec<String> {
        self.ops
            .read_suffix_events(self.op())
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

    /// Every object of both stores, bytes included.
    fn stores(&self) -> [Vec<(String, Vec<u8>)>; 2] {
        [dump(&self.memory), dump(&self.target)]
    }

    /// Rewrites the published control state raw: new bytes, a new version.
    fn edit_control(&self, edit: impl FnOnce(&mut Value)) {
        let mut state: Value = serde_json::from_slice(&self.memory.raw(CONTROL).unwrap()).unwrap();
        edit(&mut state);
        self.memory
            .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
    }

    /// Rewrites the operation's journal raw: new bytes, a new version.
    fn edit_journal(&self, edit: impl FnOnce(&mut Value)) {
        let name = self.ops.name(self.op(), "journal.json");
        let mut journal: Value = serde_json::from_slice(&self.memory.raw(&name).unwrap()).unwrap();
        edit(&mut journal);
        self.memory
            .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
    }

    /// Rewrites the suffix's last committed event raw (E1 appends only its
    /// owner's own events), indexed again under its new digest; its new
    /// payload.
    fn rewrite_last_event(&self, edit: impl FnOnce(&mut Value)) -> contract::EventPayload {
        let event = |digest: &str| {
            self.ops
                .name(self.op(), &format!("suffix-events/{digest}.json"))
        };
        let mut bytes = Vec::new();
        self.edit_journal(|journal| {
            let last = journal["suffix"]["events"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            let old = event(last["digest"].as_str().unwrap());
            let mut payload: Value =
                serde_json::from_slice(&self.memory.raw(&old).unwrap()).unwrap();
            edit(&mut payload);
            bytes = serde_json::to_vec(&payload).unwrap();
            let digest = sha256_hex(&bytes);
            self.memory.set_raw(&event(&digest), &bytes);
            last["digest"] = json!(digest);
        });
        contract::EventPayload::decode(&bytes).unwrap()
    }

    /// A manifest the seal would write for `owned`'s `completion` over
    /// `receipt`, edited by `forge`, written where its digest addresses it
    /// and named by a committed `SealPrepared`.
    fn forge(
        &self,
        owned: &SuffixOwned,
        completion: &ResolvedSuffixCompletion,
        receipt: &Receipt,
        forge: impl FnOnce(&mut Manifest),
    ) -> contract::EventRef {
        let committed = self.completion(owned, receipt);
        let mut manifest = Manifest {
            schema: MANIFEST_SCHEMA.into(),
            operation_id: self.op().into(),
            tenant_id: TENANT.into(),
            request_digest: self.intent.request_digest.clone(),
            lifecycle_generation: owned.lifecycle_generation(),
            phase_two_id: self.landed.phase_two_id().into(),
            transfer_receipt: self.landed.receipt().into(),
            completion_digest: completion.digest().into(),
            completion: committed.clone(),
            route_receipt: receipt.clone(),
            sealed_unix_ms: NOW,
            terminal_digest: String::new(),
        }
        .at(NOW)
        .unwrap();
        forge(&mut manifest);
        let reference = self.ops.write_manifest(&manifest).unwrap();
        self.ops
            .append_suffix_event(
                owned,
                &contract::SuffixEvent::SealPrepared {
                    identity: committed.identity,
                    receipt: reference,
                },
            )
            .unwrap()
    }
}

/// DD-009 slice E6 (rulings D4 and D8; decision 32): a completed suffix
/// seals `Succeeded` with its slot's final route receipt. Its completion
/// manifest binds the route receipt, the completion (K3's `Closed` and S6's
/// receipts), T's receipt, L and the terminal's exact bytes; `SealPrepared`
/// names it, the suffix closes with the completion's digest, and only then
/// is the terminal written. The guard is released, then the slot. A
/// successor with a reader endpoint and one with none (decision 32) end
/// alike. Running it again, by its owner or by any attempt, writes nothing,
/// and the next operation reserves after it.
#[test]
fn dd009_e6_a_completed_suffix_seals_then_releases_the_guard_then_the_slot() {
    for reader in [true, false] {
        let lab = Lab::new();
        let (owned, receipt, completion) = lab.completed(reader);
        assert_eq!(lab.guard(), (State::WriteEnabled, lab.op().to_owned()));
        let sealed = lab.end(&owned, &completion, NOW).unwrap();
        assert_eq!(
            sealed.outcome(),
            &TerminalOutcome::Succeeded {
                receipt: receipt.clone()
            }
        );
        let terminal = lab.terminal().unwrap();
        assert_eq!(sha256_hex(&terminal), sealed.digest());
        let stored: Value = serde_json::from_slice(&terminal).unwrap();
        assert_eq!(stored["sealed_unix_ms"], NOW);
        assert_eq!(
            stored["outcome"],
            json!({"state": "succeeded", "receipt": receipt})
        );
        let events = lab.events();
        assert_eq!(
            events[events.len() - 2..],
            ["CompletionResolved", "SealPrepared"]
        );
        let log = lab.ops.read_suffix_events(lab.op()).unwrap();
        let contract::SuffixEvent::SealPrepared {
            receipt: prepared, ..
        } = &log.events.last().unwrap().event
        else {
            panic!("SealPrepared")
        };
        let bytes = lab.memory.raw(&prepared.locator).unwrap();
        assert_eq!(sha256_hex(&bytes), prepared.digest);
        let manifest: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            manifest,
            json!({
                "schema": "vlite.tenant-deployment.transfer-completion.v1",
                "operation_id": lab.op(),
                "tenant_id": TENANT,
                "request_digest": lab.intent.request_digest,
                "lifecycle_generation": owned.lifecycle_generation(),
                "phase_two_id": lab.landed.phase_two_id(),
                "transfer_receipt": lab.landed.receipt(),
                "completion_digest": completion.digest(),
                "completion": lab.completion(&owned, &receipt),
                "route_receipt": receipt,
                "sealed_unix_ms": NOW,
                "terminal_digest": sealed.digest(),
            })
        );
        let journal = lab.ops.journal(lab.op()).unwrap();
        assert!(journal.closed);
        assert_eq!(
            journal.suffix.unwrap().completion_digest.as_deref(),
            Some(completion.digest())
        );
        assert_eq!(lab.guard(), (State::Released, lab.op().to_owned()));
        assert_eq!(
            lab.slot(),
            Slot::Released {
                operation_id: lab.op().into(),
                terminal_digest: sealed.digest().into(),
            }
        );
        let route = lab.route(reader);
        assert_eq!(
            lab.objects.read().unwrap().0.record_for(TENANT),
            Some(&route)
        );
        let before = lab.stores();
        assert_eq!(
            lab.end(&owned, &completion, LATER).unwrap().digest(),
            sealed.digest()
        );
        assert_eq!(lab.finish(LATER).unwrap().digest(), sealed.digest());
        let other = ResolvedSuffixCompletion::for_test("f".repeat(64));
        assert_eq!(
            lab.end(&owned, &other, LATER).unwrap_err().code,
            "suffix_completion_mismatch",
            "a closed suffix takes only the completion it closed with"
        );
        assert_eq!(
            lab.stores(),
            before,
            "an end that already ran writes nothing"
        );
        let anchor = control_state::route_digest(&route);
        lab.objects
            .update(LATER, |s| {
                s.reserve_after(
                    TENANT,
                    NEXT,
                    Kind::SetReaders,
                    &"9".repeat(64),
                    (lab.op(), sealed.digest()),
                    &anchor,
                )
            })
            .unwrap();
    }
}

/// DD-009 slice E6 (ruling D8; design report 8e76c355, 3.5): a step that
/// fails leaves the earlier steps done and the later ones undone, the slot
/// held, and a retry finishes with the terminal the seal froze at its first
/// run. The close fails after `SealPrepared`: the owner's later retry
/// reuses it (one `SealPrepared`). The terminal's write fails after the
/// close: any attempt recreates its frozen bytes, with no claim. The
/// guard's release fails: the slot stays held. The slot's release fails:
/// the guard stays released. A slot release whose acknowledgement is lost
/// is read back.
#[test]
fn dd009_e6_an_interrupted_end_finishes_with_the_terminal_its_seal_froze() {
    struct Case {
        name: &'static str,
        target: bool,
        needle: &'static str,
        fault: Fault,
        skip: usize,
        /// After the failure: the suffix closed, the terminal written, and
        /// the guard's state. `None`: the run did not fail.
        after: Option<(bool, bool, State)>,
    }
    let cases = [
        Case {
            name: "the close",
            target: false,
            needle: "journal.json",
            fault: Fault::Refuse,
            skip: 1,
            after: Some((false, false, State::WriteEnabled)),
        },
        Case {
            name: "the terminal",
            target: false,
            needle: "terminal.json",
            fault: Fault::Refuse,
            skip: 0,
            after: Some((true, false, State::WriteEnabled)),
        },
        Case {
            name: "the guard",
            target: true,
            needle: "lifecycle-guard",
            fault: Fault::Refuse,
            skip: 0,
            after: Some((true, true, State::WriteEnabled)),
        },
        Case {
            name: "the slot",
            target: false,
            needle: CONTROL,
            fault: Fault::Refuse,
            skip: 0,
            after: Some((true, true, State::Released)),
        },
        Case {
            name: "the slot's acknowledgement",
            target: false,
            needle: CONTROL,
            fault: Fault::After,
            skip: 0,
            after: None,
        },
    ];
    for case in cases {
        let name = case.name;
        let lab = Lab::new();
        let (owned, _, completion) = lab.completed(true);
        let store = if case.target {
            &lab.target
        } else {
            &lab.memory
        };
        store.fault(Op::Put, case.needle, case.fault, case.skip, 1);
        let first = lab.end(&owned, &completion, NOW);
        match case.after {
            Some((closed, terminal, guard)) => {
                assert!(first.is_err(), "{name}: {first:?}");
                assert_eq!(lab.ops.journal(lab.op()).unwrap().closed, closed, "{name}");
                assert_eq!(lab.terminal().is_some(), terminal, "{name}");
                assert_eq!(lab.guard().0, guard, "{name}");
                assert!(
                    matches!(
                        lab.slot(),
                        Slot::Reserved {
                            receipt: Some(_),
                            ..
                        }
                    ),
                    "{name}: the slot stays held"
                );
                if closed {
                    lab.finish(LATER).unwrap();
                } else {
                    lab.end(&owned, &completion, LATER).unwrap();
                }
            }
            None => {
                first.unwrap();
            }
        }
        let stored: Value = serde_json::from_slice(&lab.terminal().unwrap()).unwrap();
        assert_eq!(stored["sealed_unix_ms"], NOW, "{name}: the frozen terminal");
        assert_eq!(
            lab.events()
                .iter()
                .filter(|kind| *kind == "SealPrepared")
                .count(),
            1,
            "{name}"
        );
        assert_eq!(
            lab.guard(),
            (State::Released, lab.op().to_owned()),
            "{name}"
        );
        assert!(
            matches!(lab.slot(), Slot::Released { operation_id, .. } if operation_id == lab.op()),
            "{name}"
        );
    }
}

/// DD-009 slice E6: the seal takes only the completion the suffix's log
/// committed last, under its own owner (attempt and fence), naming the
/// route receipt its slot holds, with nothing but `SealPrepared` after it.
/// Otherwise it refuses before writing anything: no manifest, no
/// `SealPrepared`, no close, no terminal, and the slot and the guard as
/// they were. A next owner that resolved its own completion after an
/// earlier owner's seals with its own.
#[test]
fn dd009_e6_the_seal_takes_only_its_owners_completion_of_the_published_route() {
    let refused = |lab: &Lab,
                   owned: &SuffixOwned,
                   completion: &ResolvedSuffixCompletion,
                   code: &str,
                   name: &str| {
        let before = lab.stores();
        let error = lab.end(owned, completion, NOW).unwrap_err();
        assert_eq!(error.code, code, "{name}: {error:?}");
        assert_eq!(lab.stores(), before, "{name}: nothing written");
    };
    let mismatch = "suffix_completion_mismatch";

    let lab = Lab::new();
    let (owned, receipt, _) = lab.completed(true);
    let other = ResolvedSuffixCompletion::for_test("f".repeat(64));
    refused(&lab, &owned, &other, mismatch, "another completion");
    // The completion's route binding, field by field.
    let edits: [CompletionEdit; 6] = [
        ("the receipt's locator", |c| {
            c.route.receipt.locator = "control-state/lifecycle/other".into()
        }),
        ("the receipt's digest", |c| {
            c.route.receipt.digest = "0".repeat(64)
        }),
        ("the receipt's revision", |c| {
            c.route.receipt.revision = "1".into()
        }),
        ("the route generation", |c| c.route.generation += 1),
        ("the route digest", |c| {
            c.route.route_digest = "0".repeat(64)
        }),
        ("the startup epoch", |c| c.startup.epoch += 1),
    ];
    for (name, edit) in edits {
        let mut completion = lab.completion(&owned, &receipt);
        edit(&mut completion);
        let completion = lab.resolve(&owned, &completion);
        refused(&lab, &owned, &completion, mismatch, name);
    }
    // An event after the completion.
    let completion = lab.resolve(&owned, &lab.completion(&owned, &receipt));
    lab.ops
        .append_suffix_event(
            &owned,
            &contract::SuffixEvent::RoundClosed {
                identity: lab.completion(&owned, &receipt).identity,
                round: lab.completion(&owned, &receipt).rounds.remove(0),
            },
        )
        .unwrap();
    refused(&lab, &owned, &completion, mismatch, "an event after it");

    // No completion committed at all.
    let lab = Lab::new();
    let owned = lab.claim("suffix-a");
    let receipt = lab.publish(&owned, None, &lab.route(true)).unwrap();
    let uncommitted = resolved(&lab.completion(&owned, &receipt));
    refused(&lab, &owned, &uncommitted, mismatch, "no completion");

    // The route republished after the completion (its reader removed, a
    // second receipt): the completion names the first.
    let lab = Lab::new();
    let (owned, receipt, completion) = lab.completed(true);
    lab.publish(&owned, Some(&receipt.route_digest), &lab.route(false))
        .unwrap();
    refused(&lab, &owned, &completion, mismatch, "a later route");

    // An earlier owner's completion, sealed by the next owner; and by the
    // earlier owner, whose fence is stale.
    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    let next = lab.claim("suffix-b");
    refused(
        &lab,
        &next,
        &completion,
        mismatch,
        "an earlier owner's completion",
    );
    refused(
        &lab,
        &owned,
        &completion,
        "actuator_fence_stale",
        "a stale owner",
    );

    // The next owner resolves its own completion after the earlier owner's:
    // it seals with its own, the last one committed.
    let lab = Lab::new();
    let (_, receipt, _) = lab.completed(true);
    let next = lab.claim("suffix-b");
    let own = lab.resolve(&next, &lab.completion(&next, &receipt));
    lab.end(&next, &own, NOW).unwrap();
    assert!(matches!(lab.slot(), Slot::Released { .. }));

    // The same attempt, claimed again after another owner: the completion
    // it resolved at its earlier fence is not this owner's.
    let lab = Lab::new();
    let (_, _, completion) = lab.completed(true);
    lab.claim("suffix-b");
    let again = lab.claim("suffix-a");
    refused(
        &lab,
        &again,
        &completion,
        mismatch,
        "the same attempt at a later fence",
    );

    // A completion committed under this owner's fence by another attempt,
    // written raw (E1 appends only the owner's own).
    let lab = Lab::new();
    let (owned, _, _) = lab.completed(true);
    let forged = lab.rewrite_last_event(|payload| {
        payload["event"]["identity"]["attempt"] = json!("suffix-x");
        payload["event"]["completion"]["identity"]["attempt"] = json!("suffix-x");
    });
    let contract::SuffixEvent::CompletionResolved { completion, .. } = forged.event else {
        panic!("CompletionResolved")
    };
    refused(
        &lab,
        &owned,
        &resolved(&completion),
        mismatch,
        "another attempt at this owner's fence",
    );

    // No route published yet.
    let lab = Lab::new();
    let owned = lab.claim("suffix-a");
    let unpublished = Receipt {
        operation_id: lab.op().into(),
        request_digest: lab.intent.request_digest.clone(),
        generation: 99,
        route_digest: "c".repeat(64),
        lineage: 0x1234,
        epoch: lab.landed.epoch(),
        proof_digest: "7".repeat(64),
    };
    let completion = lab.resolve(&owned, &lab.completion(&owned, &unpublished));
    refused(
        &lab,
        &owned,
        &completion,
        "operation_not_terminal",
        "no route",
    );

    // The slot as the seal reads it: at another lifecycle generation, or
    // reserved for another request (its receipt with it, as a parsed
    // control state requires). A receipt that does not describe the
    // published route, or one beside a cancellation flag, is never parsed
    // (`valid_slot`).
    let rows: [StateEdit; 3] = [
        ("the slot at another L", |state| {
            let generation = state["lifecycle"][0]["generation"].as_u64().unwrap();
            state["lifecycle"][0]["generation"] = json!(generation + 1);
        }),
        ("the slot for another request", |state| {
            let slot = &mut state["lifecycle"][0]["slot"];
            slot["request_digest"] = json!("0".repeat(64));
            slot["receipt"]["request_digest"] = json!("0".repeat(64));
        }),
        (
            "the slot for another operation, with the same request",
            |state| {
                let slot = &mut state["lifecycle"][0]["slot"];
                slot["operation_id"] = json!(NEXT);
                slot["receipt"]["operation_id"] = json!(NEXT);
            },
        ),
    ];
    for (name, edit) in rows {
        let lab = Lab::new();
        let (owned, _, completion) = lab.completed(true);
        lab.edit_control(edit);
        refused(&lab, &owned, &completion, "actuator_not_owner", name);
    }

    // A committed `SealPrepared` whose manifest is not the one this seal
    // would freeze (another route receipt) is never reused.
    let lab = Lab::new();
    let (owned, receipt, completion) = lab.completed(true);
    lab.forge(&owned, &completion, &receipt, |manifest| {
        manifest.route_receipt.generation += 1;
        *manifest = manifest.at(NOW).unwrap();
    });
    refused(&lab, &owned, &completion, mismatch, "a forged manifest");
}

/// DD-009 slice E6 (ruling D8): once the suffix closed, the terminal and the
/// release read their history again, each time.
/// - A manifest that differs in any field it binds (the operation, the
///   suffix, the completion and its digest, the route receipt), or whose
///   terminal digest is not its terminal's, refuses `operation_state_invalid`
///   with no terminal written.
/// - An open suffix is never sealed, even with a completion digest.
/// - A stored terminal other than the frozen bytes refuses
///   `operation_terminal_conflict`.
/// - The slot's release reads the slot again. At another lifecycle
///   generation, reserved for another request or another operation, or
///   already released with another terminal, it refuses
///   `actuator_not_owner`.
///
/// Nothing is written in any of these cases.
#[test]
fn dd009_e6_the_frozen_terminal_and_the_release_read_their_history_again() {
    let forgeries: [ManifestEdit; 11] = [
        ("another route receipt", |manifest| {
            manifest.route_receipt.generation += 1;
            *manifest = manifest.at(NOW).unwrap();
        }),
        ("another terminal digest", |manifest| {
            manifest.terminal_digest = "0".repeat(64)
        }),
        ("another schema", |manifest| {
            manifest.schema = "vlite.tenant-deployment.transfer-completion.v2".into()
        }),
        ("another operation", |manifest| {
            manifest.operation_id = NEXT.into();
            *manifest = manifest.at(NOW).unwrap();
        }),
        ("another tenant", |manifest| {
            manifest.tenant_id = "f".repeat(32);
            *manifest = manifest.at(NOW).unwrap();
        }),
        ("another request", |manifest| {
            manifest.request_digest = "0".repeat(64);
            *manifest = manifest.at(NOW).unwrap();
        }),
        ("another lifecycle generation", |manifest| {
            manifest.lifecycle_generation += 1
        }),
        ("another phase two", |manifest| {
            manifest.phase_two_id = "f".repeat(32)
        }),
        ("another transfer receipt", |manifest| {
            manifest.transfer_receipt = "0".repeat(64)
        }),
        ("another completion digest", |manifest| {
            manifest.completion_digest = "0".repeat(64)
        }),
        ("another completion", |manifest| {
            manifest.completion.admission.digest = "0".repeat(64)
        }),
    ];
    for (name, forge) in forgeries {
        let lab = Lab::new();
        let (owned, receipt, completion) = lab.completed(true);
        let sealed = lab.forge(&owned, &completion, &receipt, forge);
        lab.ops
            .close_transfer_suffix(&owned, &completion, &sealed)
            .unwrap();
        let before = lab.stores();
        assert_eq!(
            lab.finish(NOW).unwrap_err().code,
            "operation_state_invalid",
            "{name}"
        );
        assert_eq!(lab.stores(), before, "{name}: nothing written");
    }

    // After a seal whose close failed, the open suffix's journal is given
    // the completion's digest raw (E1 sets it only in the close that closes
    // the suffix): nothing seals the open suffix.
    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    lab.memory
        .fault(Op::Put, "journal.json", Fault::Refuse, 1, 1);
    lab.end(&owned, &completion, NOW).unwrap_err();
    lab.edit_journal(|journal| journal["suffix"]["completion_digest"] = json!(completion.digest()));
    let before = lab.stores();
    assert_eq!(lab.finish(NOW).unwrap_err().code, "operation_not_terminal");
    assert_eq!(lab.stores(), before, "an open suffix: nothing written");

    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    lab.memory
        .fault(Op::Put, "terminal.json", Fault::Refuse, 0, 1);
    lab.end(&owned, &completion, NOW).unwrap_err();
    let log = lab.ops.read_suffix_events(lab.op()).unwrap();
    let contract::SuffixEvent::SealPrepared {
        receipt: prepared, ..
    } = &log.events.last().unwrap().event
    else {
        panic!("SealPrepared")
    };
    let frozen: Manifest =
        serde_json::from_slice(&lab.memory.raw(&prepared.locator).unwrap()).unwrap();
    // The same terminal sealed at another time: not the frozen bytes.
    lab.memory.set_raw(
        &lab.ops.name(lab.op(), "terminal.json"),
        &frozen.at(LATER).unwrap().terminal().unwrap(),
    );
    let before = lab.stores();
    assert_eq!(
        lab.finish(NOW).unwrap_err().code,
        "operation_terminal_conflict"
    );
    assert_eq!(
        lab.stores(),
        before,
        "a conflicting terminal: nothing written"
    );

    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    lab.memory.fault(Op::Put, CONTROL, Fault::Refuse, 0, 1);
    lab.end(&owned, &completion, NOW).unwrap_err();
    assert_eq!(lab.guard().0, State::Released);
    let held = lab.memory.raw(CONTROL).unwrap();
    let rows: [RefusedEdit; 3] = [
        (
            "the slot at another L",
            |state| {
                let generation = state["lifecycle"][0]["generation"].as_u64().unwrap();
                state["lifecycle"][0]["generation"] = json!(generation + 1);
            },
            "actuator_not_owner",
        ),
        (
            "the slot for another request",
            |state| {
                let slot = &mut state["lifecycle"][0]["slot"];
                slot["request_digest"] = json!("0".repeat(64));
                slot["receipt"]["request_digest"] = json!("0".repeat(64));
            },
            "actuator_not_owner",
        ),
        (
            "the slot for another operation, with the same request",
            |state| {
                let slot = &mut state["lifecycle"][0]["slot"];
                slot["operation_id"] = json!(NEXT);
                slot["receipt"]["operation_id"] = json!(NEXT);
            },
            "actuator_not_owner",
        ),
    ];
    for (name, edit, code) in rows {
        lab.memory.set_raw(CONTROL, &held);
        lab.edit_control(edit);
        let before = lab.stores();
        assert_eq!(lab.finish(NOW).unwrap_err().code, code, "{name}");
        assert_eq!(lab.stores(), before, "{name}: nothing written");
        assert!(matches!(lab.slot(), Slot::Reserved { .. }), "{name}");
    }
    // A slot this operation already released, but with another terminal,
    // is not this release done.
    lab.memory.set_raw(CONTROL, &held);
    lab.edit_control(|state| {
        let operation = state["lifecycle"][0]["slot"]["operation_id"].clone();
        state["lifecycle"][0]["slot"] = json!({
            "state": "released",
            "operation_id": operation,
            "terminal_digest": "0".repeat(64),
        });
    });
    let before = lab.stores();
    assert_eq!(lab.finish(NOW).unwrap_err().code, "actuator_not_owner");
    assert_eq!(
        lab.stores(),
        before,
        "released with another terminal: nothing written"
    );
    lab.memory.set_raw(CONTROL, &held);
    lab.finish(NOW).unwrap();
    assert!(matches!(lab.slot(), Slot::Released { .. }));
}

/// DD-009 slice E6: only a closed suffix that holds its completion's digest
/// counts as closed (`suffix_closed`), so `work` finishes no other journal.
/// Not one without a suffix, not an open suffix, and not a closed one
/// without its completion (written raw: E1 closes the suffix with it).
#[test]
fn dd009_e6_only_a_closed_suffix_with_its_completion_counts_as_closed() {
    let lab = Lab::new();
    assert!(!lab.ops.suffix_closed(lab.op()).unwrap(), "no suffix");
    let _ = lab.completed(true);
    assert!(!lab.ops.suffix_closed(lab.op()).unwrap(), "an open suffix");
    lab.edit_journal(|journal| journal["closed"] = json!(true));
    assert!(
        !lab.ops.suffix_closed(lab.op()).unwrap(),
        "closed without its completion"
    );

    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    lab.end(&owned, &completion, NOW).unwrap();
    assert!(lab.ops.suffix_closed(lab.op()).unwrap());
}

/// DD-009 slice E6, E0 review A1 and ruling D5: a cancellation requested
/// while the suffix claims (after `request_cancel` read the journal, before
/// its compare-and-swap) sets its flag on a suffix-owned slot. That is D5's
/// accepted residual, and the transfer is never sealed. The grant claimed
/// before the flag still appends (it keeps the flag it read), but E4's
/// route and E6's seal read the slot and refuse `operation_cancelled`. A
/// later claim reads the flag, and its acting events refuse. The generic
/// seal refuses `operation_suffix_only` (A2), a command-line cancel
/// `transfer_dispatched`, a second cancellation `operation_suffix_only`
/// (A1) and a finish `operation_not_terminal`, writing nothing: no
/// terminal, and the slot stays held with its flag.
#[test]
fn dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed() {
    let lab = Rc::new(Lab::new());
    let claimed = Rc::new(RefCell::new(None));
    {
        let (lab, claimed) = (lab.clone(), claimed.clone());
        control_state::on_prepared_for_test(Some(Box::new(move || {
            *claimed.borrow_mut() = Some(lab.claim("suffix-a"));
        })));
    }
    request_cancel(&lab.ops, &lab.objects, &lab.intent, NOW).unwrap();
    let owned = claimed
        .borrow_mut()
        .take()
        .expect("the suffix claimed inside the cancellation's compare-and-swap");
    assert!(!owned.cancellation_requested(), "claimed before the flag");
    assert!(matches!(
        lab.slot(),
        Slot::Reserved {
            cancellation_requested: true,
            receipt: None,
            ..
        }
    ));
    assert_eq!(
        lab.publish(&owned, None, &lab.route(true))
            .unwrap_err()
            .code,
        "operation_cancelled"
    );
    let unpublished = Receipt {
        operation_id: lab.op().into(),
        request_digest: lab.intent.request_digest.clone(),
        generation: 99,
        route_digest: "c".repeat(64),
        lineage: 0x1234,
        epoch: lab.landed.epoch(),
        proof_digest: "7".repeat(64),
    };
    let completion = lab.resolve(&owned, &lab.completion(&owned, &unpublished));
    let before = lab.stores();
    assert_eq!(
        lab.end(&owned, &completion, NOW).unwrap_err().code,
        "operation_cancelled"
    );
    assert_eq!(lab.stores(), before);
    let later = lab.claim("suffix-b");
    assert!(later.cancellation_requested());
    let completion = lab.completion(&later, &unpublished);
    assert_eq!(
        lab.ops
            .append_suffix_event(
                &later,
                &contract::SuffixEvent::CompletionResolved {
                    identity: completion.identity.clone(),
                    completion: Box::new(completion),
                },
            )
            .unwrap_err()
            .code,
        "operation_cancelled"
    );
    let before = lab.stores();
    assert_eq!(
        lab.ops
            .release(&lab.objects, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(
        transfer::cancel(&lab.ops, &lab.objects, &lab.authority, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "transfer_dispatched"
    );
    assert_eq!(
        request_cancel(&lab.ops, &lab.objects, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(lab.finish(NOW).unwrap_err().code, "operation_not_terminal");
    assert_eq!(lab.stores(), before);
    assert!(lab.terminal().is_none());
    assert!(matches!(
        lab.slot(),
        Slot::Reserved {
            cancellation_requested: true,
            ..
        }
    ));
}

/// DD-009 slice E6, E0 review A2: the generic seal refuses a suffix-owned
/// transfer first. Before its route (a landed T with a head, where it used
/// to answer `operation_not_terminal`), and after E6 sealed it: replaying
/// that terminal generically would release the slot while the guard is
/// still write-enabled, skipping D8's guard step. Decision 28's end refuses
/// the same way. Nothing is written.
#[test]
fn dd009_e6_the_generic_seal_refuses_a_suffix_owned_transfer_first() {
    let lab = Lab::new();
    let owned = lab.claim("suffix-a");
    let before = lab.stores();
    assert_eq!(
        lab.ops
            .release(&lab.objects, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(
        transfer::end(&lab.ops, &lab.objects, &lab.authority, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(lab.stores(), before);
    let receipt = lab.publish(&owned, None, &lab.route(true)).unwrap();
    let completion = lab.resolve(&owned, &lab.completion(&owned, &receipt));
    lab.target
        .fault(Op::Put, "lifecycle-guard", Fault::Refuse, 0, 1);
    lab.end(&owned, &completion, NOW).unwrap_err();
    assert!(lab.terminal().is_some());
    let before = lab.stores();
    assert_eq!(
        lab.ops
            .release(&lab.objects, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(lab.stores(), before);
    assert_eq!(lab.guard().0, State::WriteEnabled);
    assert!(matches!(lab.slot(), Slot::Reserved { .. }));
}

/// DD-009 slice E6, E0 review A1: a generic cancellation of a transfer its
/// suffix owns refuses `operation_suffix_only` and writes nothing; it used
/// to set the flag on the suffix's slot.
#[test]
fn dd009_e6_a_generic_cancellation_refuses_a_suffix_owned_transfer() {
    let lab = Lab::new();
    lab.claim("suffix-a");
    let before = lab.stores();
    assert_eq!(
        request_cancel(&lab.ops, &lab.objects, &lab.intent, NOW)
            .unwrap_err()
            .code,
        "operation_suffix_only"
    );
    assert_eq!(lab.stores(), before);
}

/// DD-009 slice E6 (ruling D8; design report 8e76c355, 3.5): once the slot
/// is released and the next operation reserved the tenant, a stale end or
/// finish of the transfer refuses and changes nothing. With no guard held
/// by the next operation yet, the slot's release refuses
/// `actuator_not_owner`; once it holds the guard, the guard's release
/// refuses `lifecycle_guard_held`. The next operation's state is never
/// read as this transfer's release.
#[test]
fn dd009_e6_an_old_end_never_touches_the_next_operations_slot_or_guard() {
    let lab = Lab::new();
    let (owned, _, completion) = lab.completed(true);
    let sealed = lab.end(&owned, &completion, NOW).unwrap();
    let anchor = control_state::route_digest(&lab.route(true));
    lab.objects
        .update(LATER, |s| {
            s.reserve_after(
                TENANT,
                NEXT,
                Kind::SetReaders,
                &"9".repeat(64),
                (lab.op(), sealed.digest()),
                &anchor,
            )
        })
        .unwrap();
    let before = lab.stores();
    assert_eq!(lab.finish(LATER).unwrap_err().code, "actuator_not_owner");
    assert_eq!(
        lab.end(&owned, &completion, LATER).unwrap_err().code,
        "actuator_not_owner"
    );
    assert_eq!(lab.stores(), before);
    Guards::new(lab.target.clone(), AUTHORITY)
        .hold(TENANT, NEXT)
        .unwrap();
    let before = lab.stores();
    assert_eq!(lab.finish(LATER).unwrap_err().code, "lifecycle_guard_held");
    assert_eq!(
        lab.end(&owned, &completion, LATER).unwrap_err().code,
        "lifecycle_guard_held"
    );
    assert_eq!(lab.stores(), before);
}

/// The E7 entry requirement (E6 review 8323edf5 ruling 3): per-grant single
/// flight, enforced. The same grant commits a competing completion while
/// another of its calls seals: `rival` names another quarantine, so its
/// digest differs.
fn single_flight_lab() -> (
    Lab,
    Arc<SuffixOwned>,
    ResolvedSuffixCompletion,
    contract::SuffixCompletion,
) {
    let lab = Lab::new();
    let (owned, receipt, completion) = lab.completed(true);
    let mut rival = lab.completion(&owned, &receipt);
    rival.quarantines = vec![evidence("quarantine-2")];
    assert_ne!(resolved(&rival).digest(), completion.digest());
    (lab, Arc::new(owned), completion, rival)
}

/// What a seal that refused a tail it never validated must leave: the
/// suffix open, with its slot, guard and custody held and no terminal.
/// A suffix closed past such a tail could never seal: its last completion
/// is not the one its `SealPrepared` names.
fn assert_refused_and_held(
    lab: &Lab,
    owned: &SuffixOwned,
    refused: Result<Sealed, ApiError>,
    held: (Slot, (State, String)),
) {
    assert!(
        !lab.ops.suffix_closed(lab.op()).unwrap(),
        "never closed past a tail the seal did not validate"
    );
    assert_eq!(refused.unwrap_err().code, "suffix_tail_changed");
    assert_eq!((lab.slot(), lab.guard()), held);
    assert!(lab.terminal().is_none());
    lab.ops.suffix_holds(owned).unwrap();
}

/// [`assert_refused_and_held`], and the grant's latest completion then
/// still seals.
fn assert_refused_and_still_sealable(
    lab: &Lab,
    owned: &SuffixOwned,
    refused: Result<Sealed, ApiError>,
    rival: &contract::SuffixCompletion,
    held: (Slot, (State, String)),
) {
    assert_refused_and_held(lab, owned, refused, held);
    lab.end(owned, &resolved(rival), NOW).unwrap();
    assert!(lab.ops.suffix_closed(lab.op()).unwrap());
}

/// The competing completion lands after the seal validated the log and
/// before its `SealPrepared` (the manifest write sits between them): no
/// `SealPrepared` may follow it.
#[test]
fn dd009_e7_single_flight_the_seal_never_appends_past_an_unvalidated_tail() {
    let (lab, owned, completion, rival) = single_flight_lab();
    let (ops, grant, competing) = (lab.ops.clone(), owned.clone(), rival.clone());
    lab.memory.hook(Op::Put, "transfer-completion/", move || {
        commit_completion(&ops, &grant, &competing);
    });
    let held = (lab.slot(), lab.guard());
    let refused = lab.end(&owned, &completion, NOW);
    assert_refused_and_still_sealable(&lab, &owned, refused, &rival, held);
}

/// The competing completion lands once `SealPrepared` committed and before
/// the close reads the journal (chained hooks: the manifest write arms the
/// `SealPrepared` CAS, which arms the very next operation): the close must
/// not close over it.
#[test]
fn dd009_e7_single_flight_the_close_never_closes_past_an_unvalidated_tail() {
    let (lab, owned, completion, rival) = single_flight_lab();
    let (ops, grant, competing) = (lab.ops.clone(), owned.clone(), rival.clone());
    let memory = lab.memory.clone();
    lab.memory.hook(Op::Put, "transfer-completion/", move || {
        let next = memory.clone();
        memory.hook(Op::Put, "journal.json", move || {
            next.hook_nth(0, move || {
                commit_completion(&ops, &grant, &competing);
            });
        });
    });
    let held = (lab.slot(), lab.guard());
    let refused = lab.end(&owned, &completion, NOW);
    let log = lab.ops.read_suffix_events(lab.op()).unwrap();
    assert!(
        matches!(
            log.events.iter().rev().nth(1).map(|payload| &payload.event),
            Some(contract::SuffixEvent::SealPrepared { .. })
        ),
        "the competing completion follows the committed SealPrepared"
    );
    assert_refused_and_still_sealable(&lab, &owned, refused, &rival, held);
}

/// After the seal's `SealPrepared` committed, the same grant appends a
/// competing completion and then its own `SealPrepared` (through the
/// generic append, naming a manifest no seal wrote). The log's last event
/// is again this owner's `SealPrepared`, but not the one the seal
/// committed: the close only closes over that exact reference.
#[test]
fn dd009_e7_single_flight_the_close_closes_only_over_the_seal_it_committed() {
    let (lab, owned, completion, rival) = single_flight_lab();
    let (ops, grant, competing) = (lab.ops.clone(), owned.clone(), rival.clone());
    let memory = lab.memory.clone();
    lab.memory.hook(Op::Put, "transfer-completion/", move || {
        let next = memory.clone();
        memory.hook(Op::Put, "journal.json", move || {
            next.hook_nth(0, move || {
                commit_completion(&ops, &grant, &competing);
                ops.append_suffix_event(
                    &grant,
                    &contract::SuffixEvent::SealPrepared {
                        identity: competing.identity.clone(),
                        receipt: evidence("another-manifest"),
                    },
                )
                .unwrap();
            });
        });
    });
    let held = (lab.slot(), lab.guard());
    let refused = lab.end(&owned, &completion, NOW);
    assert_refused_and_held(&lab, &owned, refused, held);
}

/// While the seal appends its `SealPrepared` (its event object is being
/// written, before its journal compare-and-swap), the same grant appends a
/// competing completion and then an exact copy of that `SealPrepared`. The
/// seal's retry finds its own event last, but after another tail: it may
/// adopt a lost acknowledgement only as the direct successor of the tail it
/// validated.
#[test]
fn dd009_e7_single_flight_the_seal_adopts_only_its_validated_tails_successor() {
    let (lab, owned, completion, rival) = single_flight_lab();
    let (ops, grant, competing) = (lab.ops.clone(), owned.clone(), rival.clone());
    let memory = lab.memory.clone();
    lab.memory.hook(Op::Put, "suffix-events/", move || {
        let manifest = memory
            .names()
            .into_iter()
            .find(|name| name.contains("transfer-completion/"))
            .unwrap();
        let (bytes, etag) = ops.get(&manifest).unwrap().unwrap();
        commit_completion(&ops, &grant, &competing);
        ops.append_suffix_event(
            &grant,
            &contract::SuffixEvent::SealPrepared {
                identity: competing.identity.clone(),
                receipt: contract::ReceiptRef {
                    digest: sha256_hex(&bytes),
                    locator: manifest,
                    revision: etag,
                },
            },
        )
        .unwrap();
    });
    let held = (lab.slot(), lab.guard());
    let refused = lab.end(&owned, &completion, NOW);
    let log = lab.ops.read_suffix_events(lab.op()).unwrap();
    assert_eq!(
        log.events.len(),
        3,
        "C1, the competing C2 and the copy only"
    );
    assert_refused_and_held(&lab, &owned, refused, held);
}

/// The ruling's own schedule, a competing seal and release on the same
/// grant: once this seal validated the log (its manifest write is next), a
/// competing call commits another completion and runs its whole seal and
/// release. This seal then refuses, and changes nothing but its own
/// manifest, which no event names: one seal and one release, the
/// competitor's. A competitor that closes first was refused before the
/// entry requirement too; this pins the schedule, not a new refusal.
#[test]
fn dd009_e7_single_flight_a_competing_seal_and_release_wins_alone() {
    let (lab, owned, completion, rival) = single_flight_lab();
    let lab = Arc::new(lab);
    let won = Arc::new(std::sync::Mutex::new(None));
    let (competitor, grant, competing, record) =
        (lab.clone(), owned.clone(), rival.clone(), won.clone());
    lab.memory.hook(Op::Put, "transfer-completion/", move || {
        let resolved = commit_completion(&competitor.ops, &grant, &competing);
        let sealed = competitor.end(&grant, &resolved, NOW).unwrap();
        *record.lock().unwrap() = Some((sealed.digest().to_owned(), competitor.stores()));
    });
    let refused = lab.end(&owned, &completion, NOW);
    assert_eq!(refused.unwrap_err().code, "operation_terminal");
    let (digest, [ops, target]) = won.lock().unwrap().take().expect("the competitor sealed");
    let [ops_now, target_now] = lab.stores();
    assert_eq!(target_now, target, "the guard was released once");
    let added = ops_now
        .iter()
        .filter(|object| !ops.contains(object))
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert!(
        matches!(added.as_slice(), [name] if name.contains("transfer-completion/")),
        "only the refused seal's own manifest: {added:?}"
    );
    assert!(ops.iter().all(|object| ops_now.contains(object)));
    assert!(
        lab.ops
            .read_suffix_events(lab.op())
            .unwrap()
            .events
            .iter()
            .all(|payload| !serde_json::to_string(&payload.event)
                .unwrap()
                .contains(added[0])),
        "no event names the refused seal's manifest"
    );
    assert_eq!(lab.finish(LATER).unwrap().digest(), digest);
}
