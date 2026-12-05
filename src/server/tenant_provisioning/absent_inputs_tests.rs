use super::*;
use crate::server::{
    authority::AuthorityStore,
    cloud_backup::{
        Sets,
        fake::{Fault, Memory, Op},
    },
    failover::operations::phase_two::lifecycle::suffix::{
        driver::IdentityContext,
        qualification::{self, CampaignBinding, TrustedStoreScope},
    },
    tenant_provisioning::{
        DecimalU64, Operations, Payload, guard,
        landed_fixture::Landed,
        seed::{self, no_readers_authorization as b1},
        trusted_invocation::{C4Refs, StorePair, TrustedInvocation},
    },
};
use serde_json::{Value, json};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_700_000_000_123;
const CONTROL: &str = "control/state.json";
const TARGET: &[u8] = br#"{"account":"target","container":"data","coordination_container":"container","prefix":"authority/"}"#;

struct World {
    lab: Landed,
    claimed: ClaimedInvocation,
    route: control_state::Route,
}

impl World {
    fn new() -> Self {
        let authority = Arc::new(Memory::default());
        let archive = Arc::new(Memory::default());
        let sets = Sets::new(
            authority.clone(),
            archive.clone(),
            false,
            "authority/".into(),
        );
        let authority_store = AuthorityStore::new(authority.clone(), "authority/".into());
        let guards = guard::Guards::new(authority.clone(), "authority/");
        let staging = tempfile::tempdir().unwrap();
        let config =
            seed::SeedConfig::new(3, seed::Encryption::None, br#"{"mode":"empty"}"#).unwrap();
        b1::approved_publish(
            &seed::bootstrap::Publish {
                authority: &authority_store,
                sets: &sets,
                guards: &guards,
                policy: &crate::server::cloud_backup::fake::policy_capture(),
                installation: "installation",
                scope: "scope",
                staging: staging.path(),
                seed_id: &"a".repeat(32),
                config: &config,
            },
            &b1::AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
            TARGET,
        )
        .unwrap();
        let lab = Landed::over(authority.clone(), "authority/");
        let Payload::Transfer { target, .. } = &lab.intent().payload else {
            unreachable!()
        };
        let scope = |container: &str, prefix: &str| -> TrustedStoreScope {
            serde_json::from_value(json!({
                "resolver_id": "vlite.trusted-store/1",
                "endpoint": "https://target.example",
                "account": "target",
                "container": container,
                "prefix": prefix,
            }))
            .unwrap()
        };
        let candidate = qualification::tests::candidate();
        let mut binding: CampaignBinding =
            serde_json::from_value(candidate["binding"].clone()).unwrap();
        binding.scope.tenant_id = TENANT.into();
        binding.scope.lineage = target.lineage.clone();
        binding.scope.authority = scope("container", "authority/");
        binding.scope.operations = scope("control", "ops/");
        binding.archive = scope("data", "authority/");
        let invocation = TrustedInvocation::for_test(
            lab.operations(),
            NOW,
            binding.clone(),
            TARGET.to_vec(),
            sets,
            StorePair::for_test(authority, binding.scope.authority.clone()),
            StorePair::for_test(lab.memory().clone(), binding.scope.operations.clone()),
            StorePair::for_test(archive, binding.archive.clone()),
            StorePair::for_test(Arc::new(Memory::default()), scope("evidence", "c4/")),
            C4Refs::for_test(
                serde_json::from_value(candidate["c4"]["foundation"].clone()).unwrap(),
                serde_json::from_value(candidate["archive_target"].clone()).unwrap(),
            ),
        )
        .unwrap();
        let owned = lab.claim("suffix").unwrap();
        let identity = owned
            .identity(
                lab.landed(),
                &IdentityContext {
                    reservation_id: lab.landed().phase_two_id().into(),
                    reservation_generation: 1,
                    context_digest: "d".repeat(64),
                    measurement_profile: "measurement-v1".into(),
                },
            )
            .unwrap();
        lab.operations()
            .append_suffix_event(
                &owned,
                &contract::SuffixEvent::LandedBound {
                    identity,
                    receipt: contract::ReceiptRef {
                        locator: "retained-transfer".into(),
                        digest: lab.landed().receipt().into(),
                        revision: "native-etag".into(),
                    },
                },
            )
            .unwrap();
        let claimed = invocation
            .claimed(
                control_state::Objects::new(lab.memory().clone(), CONTROL),
                lab.intent().clone(),
                crate::server::tenant_provisioning::transfer::landed(
                    lab.operations(),
                    lab.intent(),
                )
                .unwrap()
                .unwrap(),
                owned,
            )
            .unwrap();
        let mut route =
            control_state::Route::dedicated_for_test(TENANT, lab.landed().record().epoch);
        route.reader = None;
        route.read_routing = control_state::ReadRouting::WriterOnly;
        route.binding_generation = 17;
        Self {
            lab,
            claimed,
            route,
        }
    }

    fn inputs(&self) -> Arc<dyn AbsentPlanInputs> {
        absent_inputs(&self.claimed, self.route.clone())
    }

    fn edit(&self, edit: impl FnOnce(&mut Value)) {
        let mut value: Value =
            serde_json::from_slice(&self.lab.memory().raw(CONTROL).unwrap()).unwrap();
        edit(&mut value);
        self.lab
            .memory()
            .set_raw(CONTROL, &serde_json::to_vec(&value).unwrap());
    }

    fn publish(&self, route: &control_state::Route) -> closure::Route {
        let Payload::Transfer { target, .. } = &self.lab.intent().payload else {
            unreachable!()
        };
        let snapshot = self
            .lab
            .objects()
            .update(NOW, |snapshot| {
                let generation = snapshot.lifecycle(TENANT).unwrap().generation;
                assert_eq!(DecimalU64::from(generation), target.lifecycle_generation);
                snapshot.transfer_route(
                    TENANT,
                    &self.lab.intent().operation_id,
                    generation,
                    None,
                    route,
                    snapshot.generation() + 1,
                    &"f".repeat(64),
                )
            })
            .unwrap();
        closure::Route {
            generation: snapshot.generation(),
            sha256: control_state::route_digest(route),
            readers: vec![],
            binding_generation: route.binding_generation,
        }
    }
}

fn startup(epoch: u64) -> contract::StartupBinding {
    contract::StartupBinding {
        claim: contract::ReceiptRef {
            locator: "claim".into(),
            digest: "c".repeat(64),
            revision: "etag".into(),
        },
        epoch,
        writer: "writer".into(),
        nonce: "b".repeat(32),
        first_head: None,
    }
}

#[test]
fn roster_delegates_to_b_using_the_same_store_arc_and_root() {
    let world = World::new();
    let campaign = world.claimed.no_readers_campaign();
    let expected = world.lab.operations().no_reader_roster(&campaign).unwrap();
    assert_eq!(world.inputs().roster().unwrap(), expected);
    let equal_store = Arc::new(Memory::default());
    for name in world.lab.memory().names() {
        let bytes = world.lab.memory().raw(&name).unwrap();
        equal_store.set_raw(&name, &bytes);
        assert_eq!(equal_store.raw(&name).unwrap(), bytes);
    }
    let foreign = Operations::new(equal_store, "ops");
    assert_eq!(
        foreign.no_reader_roster(&campaign),
        Err(ClosureError::Invalid(
            "roster uses foreign operation records"
        ))
    );
    let own_reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = own_reads.clone();
    world.lab.memory().hook(Op::Get, "ops/", move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(world.inputs().roster().unwrap(), expected);
    assert_eq!(own_reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn roster_passes_b_errors_through() {
    let world = World::new();
    let inputs = world.inputs();
    inputs.roster().unwrap();
    world.edit(|value| value["lifecycle"][0]["slot"]["cancellation_requested"] = true.into());
    let expected = world
        .lab
        .operations()
        .no_reader_roster(&world.claimed.no_readers_campaign());
    assert!(expected.is_err());
    assert_eq!(inputs.roster(), expected);
}

#[test]
fn target_route_is_unchanged_at_the_observed_epoch() {
    let world = World::new();
    assert_eq!(
        world
            .inputs()
            .target_route(&startup(world.route.epoch.unwrap()))
            .unwrap(),
        world.route
    );
}

#[test]
fn target_route_refuses_epochs_above_below_and_absent() {
    let world = World::new();
    let epoch = world.route.epoch.unwrap();
    for other in [epoch - 1, epoch + 1] {
        assert!(matches!(
            world.inputs().target_route(&startup(other)),
            Err(ClosureError::Changed(_))
        ));
    }
    let mut route = world.route.clone();
    route.epoch = None;
    assert!(matches!(
        absent_inputs(&world.claimed, route).target_route(&startup(epoch)),
        Err(ClosureError::Changed(_))
    ));
}

#[test]
fn control_generation_is_live_and_ignores_requested_cancellation() {
    let world = World::new();
    let inputs = world.inputs();
    let before = world.lab.objects().read().unwrap().0.generation();
    assert_eq!(inputs.control_generation().unwrap(), before);
    let after = world
        .lab
        .objects()
        .update(NOW, |snapshot| {
            snapshot.request_cancel(TENANT, &world.lab.intent().operation_id, NOW)
        })
        .unwrap()
        .generation();
    assert_ne!(before, after);
    assert_eq!(inputs.control_generation().unwrap(), after);
}

fn change_slot(value: &mut Value, mutation: usize) {
    let entry = &mut value["lifecycle"][0];
    match mutation {
        0 => {
            entry["slot"] = json!({
                "state": "released",
                "operation_id": entry["slot"]["operation_id"],
                "terminal_digest": "d".repeat(64),
            });
        }
        1 => entry["slot"]["operation_id"] = "1".repeat(32).into(),
        2 => entry["slot"]["request_digest"] = "2".repeat(64).into(),
        3 => entry["generation"] = 999.into(),
        4 => entry["slot"]["kind"] = "create".into(),
        _ => value["lifecycle"] = json!([]),
    }
    if let Some(receipt) = entry_receipt(value) {
        match mutation {
            1 => receipt["operation_id"] = "1".repeat(32).into(),
            2 => receipt["request_digest"] = "2".repeat(64).into(),
            _ => {}
        }
    }
}

fn entry_receipt(value: &mut Value) -> Option<&mut Value> {
    value.pointer_mut("/lifecycle/0/slot/receipt")
}

#[test]
fn control_generation_refuses_each_slot_mismatch() {
    for mutation in 0..6 {
        let world = World::new();
        world.edit(|value| change_slot(value, mutation));
        world.lab.objects().read().expect("a valid changed slot");
        assert!(
            matches!(
                world.inputs().control_generation(),
                Err(ClosureError::Changed(_))
            ),
            "mutation {mutation}"
        );
    }
}

#[test]
fn control_generation_read_fault_is_unavailable() {
    let world = World::new();
    world
        .lab
        .memory()
        .fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
    assert!(matches!(
        world.inputs().control_generation(),
        Err(ClosureError::Unavailable(_))
    ));
}

#[test]
fn live_route_requires_a_receipt() {
    let world = World::new();
    assert!(matches!(
        world.inputs().live_route(),
        Err(ClosureError::Changed(_))
    ));
    world.publish(&world.route);
    world.edit(|value| {
        value["lifecycle"][0]["slot"]
            .as_object_mut()
            .unwrap()
            .remove("receipt");
    });
    world
        .lab
        .objects()
        .read()
        .expect("a route record alone does not require a receipt");
    assert!(matches!(
        world.inputs().live_route(),
        Err(ClosureError::Changed(_))
    ));
}

#[test]
fn live_route_returns_the_published_receipt_and_record_not_the_target() {
    let world = World::new();
    let inputs = world.inputs();
    assert!(matches!(inputs.live_route(), Err(ClosureError::Changed(_))));
    let mut published = world.route.clone();
    published.binding_generation += 1;
    let expected = world.publish(&published);
    assert_eq!(inputs.live_route().unwrap(), expected);
}

#[test]
fn live_route_refuses_each_slot_mismatch() {
    for mutation in 0..6 {
        let world = World::new();
        world.publish(&world.route);
        world.edit(|value| change_slot(value, mutation));
        world.lab.objects().read().expect("a valid changed slot");
        assert!(
            matches!(world.inputs().live_route(), Err(ClosureError::Changed(_))),
            "mutation {mutation}"
        );
    }
}

#[test]
fn live_route_refuses_a_reader_in_either_routing_mode() {
    for readers in [false, true] {
        let world = World::new();
        let mut published = world.route.clone();
        published.reader = Some("https://reader.internal".into());
        world.publish(&published);
        if readers {
            world.edit(|value| {
                value["directory"][0]["read_routing"] = "readers".into();
                let record = serde_json::from_value(value["directory"][0].clone()).unwrap();
                value["lifecycle"][0]["slot"]["receipt"]["route_digest"] =
                    control_state::route_digest(&record).into();
            });
        }
        world
            .lab
            .objects()
            .read()
            .expect("reader documents are valid");
        assert!(matches!(
            world.inputs().live_route(),
            Err(ClosureError::Changed(_))
        ));
    }
}

#[test]
fn live_route_rejected_receipt_documents_are_unavailable() {
    for mutation in 0..4 {
        let world = World::new();
        world.publish(&world.route);
        world.edit(|value| match mutation {
            0 => value["lifecycle"][0]["slot"]["receipt"]["route_digest"] = "0".repeat(64).into(),
            1 => value["directory"] = json!([]),
            2 => value["lifecycle"][0]["slot"]["receipt"]["operation_id"] = "1".repeat(32).into(),
            _ => value["lifecycle"][0]["slot"]["receipt"]["request_digest"] = "2".repeat(64).into(),
        });
        assert!(world.lab.objects().read().is_err());
        assert!(matches!(
            world.inputs().live_route(),
            Err(ClosureError::Unavailable(_))
        ));
    }
}

#[test]
fn live_route_read_fault_is_unavailable() {
    let world = World::new();
    world.publish(&world.route);
    world
        .lab
        .memory()
        .fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
    assert!(matches!(
        world.inputs().live_route(),
        Err(ClosureError::Unavailable(_))
    ));
}
