//! DD-009 E7 item 0 amendment 3: the trusted invocation (lane I). These
//! pin P1's invariants in `TrustedInvocation::new` and `claimed`, that the
//! views share one context (P0), and the scaffold's refusals: `connect` and
//! K's ABSENT plan inputs refuse until item 8 (`dd009-e7-scope.md`,
//! section 4, "Item 0 amendment 3").

use super::*;
use crate::server::{
    cloud_backup::fake::Memory,
    failover::operations::phase_two::lifecycle::suffix::qualification,
    tenant_provisioning::{DataDisposition, landed_fixture::Landed, transfer},
};
use serde_json::{Value, json};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_700_000_000_123;
const ARCHIVE_TARGET: &[u8] = br#"{"account":"target","container":"data","prefix":"authority/"}"#;

fn store_scope(container: &str, prefix: &str) -> Value {
    json!({
        "resolver_id": "vlite.trusted-store/1",
        "endpoint": "https://target.example",
        "account": "target",
        "container": container,
        "prefix": prefix,
    })
}

fn scope(container: &str, prefix: &str) -> TrustedStoreScope {
    serde_json::from_value(store_scope(container, prefix)).unwrap()
}

/// G's candidate binding over the landed fixture: its tenant, its authority
/// (`https://target.example/container` under `authority/`, whose record has
/// the binding's installation, scope and lineage) and its operation
/// records' root `ops/`. `edit` changes the JSON first.
fn binding(edit: fn(&mut Value)) -> CampaignBinding {
    let mut binding = qualification::tests::candidate()["binding"].clone();
    binding["scope"]["tenant_id"] = TENANT.into();
    binding["scope"]["authority"] = store_scope("container", "authority/");
    binding["scope"]["operations"] = store_scope("control", "ops/");
    binding["archive"] = store_scope("data", "authority/");
    edit(&mut binding);
    serde_json::from_value(binding).unwrap()
}

fn c4() -> C4Refs {
    let candidate = qualification::tests::candidate();
    let artifact = |value: &Value| serde_json::from_value(value.clone()).unwrap();
    C4Refs::for_test(
        artifact(&candidate["c4"]["foundation"]),
        artifact(&candidate["archive_target"]),
    )
}

fn refused<T>(result: Result<T, ApiError>) -> ApiError {
    match result {
        Ok(_) => panic!("accepted"),
        Err(error) => error,
    }
}

/// What `connect` connected, before `TrustedInvocation::new` checks it.
struct Connected {
    sets: Sets,
    authority: StorePair,
    operations: StorePair,
    archive: StorePair,
    evidence: StorePair,
}

/// A landed transfer, and the authority, archive and evidence stores an
/// invocation connects beside its operation records.
struct World {
    lab: Landed,
    authority: Arc<dyn ObjectStore>,
    archive: Arc<dyn ObjectStore>,
    evidence: Arc<dyn ObjectStore>,
}

impl World {
    fn new() -> Self {
        Self {
            lab: Landed::new(),
            authority: Arc::new(Memory::default()),
            archive: Arc::new(Memory::default()),
            evidence: Arc::new(Memory::default()),
        }
    }

    /// The operation records' own store.
    fn records(&self) -> Arc<dyn ObjectStore> {
        self.lab.memory().clone()
    }

    /// Each pair over the store and the scope `binding` names. The evidence
    /// store is a container of its own in the archive's account.
    fn connected(&self, binding: &CampaignBinding) -> Connected {
        Connected {
            sets: Sets::new(
                self.authority.clone(),
                self.archive.clone(),
                false,
                binding.scope.authority.prefix.clone(),
            ),
            authority: StorePair::for_test(self.authority.clone(), binding.scope.authority.clone()),
            operations: StorePair::for_test(self.records(), binding.scope.operations.clone()),
            archive: StorePair::for_test(self.archive.clone(), binding.archive.clone()),
            evidence: StorePair::for_test(
                self.evidence.clone(),
                TrustedStoreScope {
                    container: "evidence".into(),
                    prefix: "c4/".into(),
                    ..binding.archive.clone()
                },
            ),
        }
    }

    fn invocation(
        &self,
        binding: CampaignBinding,
        edit: impl FnOnce(&Self, &mut Connected),
    ) -> Result<TrustedInvocation, ApiError> {
        let mut connected = self.connected(&binding);
        edit(self, &mut connected);
        let Connected {
            sets,
            authority,
            operations,
            archive,
            evidence,
        } = connected;
        TrustedInvocation::for_test(
            self.lab.operations(),
            NOW,
            binding,
            ARCHIVE_TARGET.to_vec(),
            sets,
            authority,
            operations,
            archive,
            evidence,
            c4(),
        )
    }

    /// An invocation over `binding`, bound to the landed transfer, its T
    /// and a fresh grant, after `edit` changes the held intent.
    fn claimed(
        &self,
        binding: CampaignBinding,
        edit: fn(&mut Intent),
    ) -> Result<ClaimedInvocation, ApiError> {
        let invocation = self.invocation(binding, |_, _| {}).unwrap();
        let mut intent = self.lab.intent().clone();
        edit(&mut intent);
        invocation.claimed(
            Objects::new(self.records(), "control/state.json"),
            intent,
            transfer::landed(self.lab.operations(), self.lab.intent())
                .unwrap()
                .unwrap(),
            self.lab.claim("attempt").unwrap(),
        )
    }
}

/// One P1 row: what it breaks, the binding edit, the connection edit, and
/// the refusal it must meet.
type InvocationRow = (
    &'static str,
    fn(&mut Value),
    fn(&World, &mut Connected),
    &'static str,
);

/// One claim row: what it breaks, the binding edit, the intent edit, and
/// the refusal it must meet.
type ClaimRow = (&'static str, fn(&mut Value), fn(&mut Intent), &'static str);

/// Item 0: only item 8's verb path connects an invocation.
#[test]
fn amendment3_connect_refuses_until_item_8() {
    let world = World::new();
    let file = std::path::Path::new("missing.json");
    let files = InvocationFiles {
        control_target: file,
        authority_target: file,
        authority_key: None,
        evidence_target: file,
        campaign_binding: file,
        c4_foundation: file,
        c4_live: file,
    };
    let error = refused(TrustedInvocation::connect(world.lab.operations(), &files));
    assert_eq!(error.code, "qualification_missing");
}

/// P0, P1: over the binding's own scopes, an invocation holds exactly what
/// was connected, and reads the trusted clock on each call.
#[test]
fn amendment3_an_invocation_holds_its_connected_pairs() {
    let world = World::new();
    let binding = binding(|_| {});
    let invocation = world.invocation(binding.clone(), |_, _| {}).unwrap();
    assert_eq!(invocation.binding(), &binding);
    assert_eq!(invocation.now_unix_ms().unwrap(), NOW);
    assert_eq!(invocation.archive_target_bytes(), ARCHIVE_TARGET);
    for (pair, store, scope) in [
        (
            invocation.authority(),
            &world.authority,
            &binding.scope.authority,
        ),
        (
            invocation.operations(),
            &world.records(),
            &binding.scope.operations,
        ),
        (invocation.archive(), &world.archive, &binding.archive),
        (
            invocation.evidence(),
            &world.evidence,
            &scope("evidence", "c4/"),
        ),
    ] {
        assert!(Arc::ptr_eq(pair.store(), store));
        assert_eq!(pair.scope(), scope);
    }
    let (coordination, prefix) = invocation.sets().coordination();
    assert!(Arc::ptr_eq(&coordination, &world.authority));
    assert_eq!(prefix, "authority/");
    assert_eq!(invocation.c4(), &c4());
}

/// P1: each pair is the binding's, the sets read the authority pair, the
/// operations pair is the records' own store and root, and the archive and
/// the authority are one target's. Each row breaks one invariant and is
/// refused by its own check.
#[test]
fn amendment3_every_pair_must_be_the_bindings() {
    let world = World::new();
    let rows: [InvocationRow; 15] = [
        (
            "another authority scope",
            |_| {},
            |w, c| {
                c.authority = StorePair::for_test(w.authority.clone(), scope("other", "authority/"))
            },
            "the authority store is not the binding's authority scope",
        ),
        (
            "sets over another coordination store",
            |_| {},
            |w, c| {
                c.sets = Sets::new(
                    Arc::new(Memory::default()),
                    w.archive.clone(),
                    false,
                    "authority/".into(),
                )
            },
            "the archive sets do not read the authority pair's store and prefix",
        ),
        (
            "sets under another prefix",
            |_| {},
            |w, c| {
                c.sets = Sets::new(
                    w.authority.clone(),
                    w.archive.clone(),
                    false,
                    "other/".into(),
                )
            },
            "the archive sets do not read the authority pair's store and prefix",
        ),
        (
            "another operations scope",
            |_| {},
            |w, c| c.operations = StorePair::for_test(w.records(), scope("control", "other/")),
            "the operations store is not the binding's operations scope",
        ),
        (
            "operations over another store",
            |_| {},
            |_, c| {
                c.operations =
                    StorePair::for_test(Arc::new(Memory::default()), c.operations.scope().clone())
            },
            "the operations pair is not the operation records' own store and root",
        ),
        (
            "operations under another root",
            |b| b["scope"]["operations"]["prefix"] = "control/".into(),
            |_, _| {},
            "the operations pair is not the operation records' own store and root",
        ),
        (
            "another archive scope",
            |_| {},
            |w, c| c.archive = StorePair::for_test(w.archive.clone(), scope("other", "authority/")),
            "the archive store is not the binding's archive scope",
        ),
        (
            "an archive at another endpoint",
            |b| b["archive"]["endpoint"] = "https://other.example".into(),
            |_, _| {},
            "the archive and the authority are not one archive target's",
        ),
        (
            "an archive in another account",
            |b| b["archive"]["account"] = "other".into(),
            |_, _| {},
            "the archive and the authority are not one archive target's",
        ),
        (
            "an archive under another prefix",
            |b| b["archive"]["prefix"] = "other/".into(),
            |_, _| {},
            "the archive and the authority are not one archive target's",
        ),
        (
            "evidence in another account",
            |_| {},
            |w, c| {
                let mut evidence = scope("evidence", "c4/");
                evidence.account = "other".into();
                c.evidence = StorePair::for_test(w.evidence.clone(), evidence)
            },
            "the evidence store is not a container of its own in the archive's account",
        ),
        (
            "evidence at another endpoint",
            |_| {},
            |w, c| {
                let mut evidence = scope("evidence", "c4/");
                evidence.endpoint = "https://other.example".into();
                c.evidence = StorePair::for_test(w.evidence.clone(), evidence)
            },
            "the evidence store is not a container of its own in the archive's account",
        ),
        (
            "evidence in the archive's container",
            |_| {},
            |w, c| c.evidence = StorePair::for_test(w.evidence.clone(), scope("data", "c4/")),
            "the evidence store is not a container of its own in the archive's account",
        ),
        (
            "evidence in the authority's container",
            |_| {},
            |w, c| c.evidence = StorePair::for_test(w.evidence.clone(), scope("container", "c4/")),
            "the evidence store is not a container of its own in the archive's account",
        ),
        (
            "evidence in the operation records' container",
            |_| {},
            |w, c| c.evidence = StorePair::for_test(w.evidence.clone(), scope("control", "c4/")),
            "the evidence store is not a container of its own in the archive's account",
        ),
    ];
    for (name, edit_binding, edit_connected, message) in rows {
        let error = refused(world.invocation(binding(edit_binding), edit_connected));
        assert_eq!(error.code, "invocation_binding_mismatch", "{name}");
        assert!(error.message.contains(message), "{name}: {}", error.message);
    }
}

/// P0: the claimed invocation holds the held Transfer, its T and its grant,
/// and the views share that one context. B's campaign is an owned
/// `Send + Sync + 'static` view.
#[test]
fn amendment3_claimed_binds_the_held_transfer_and_its_views_share_it() {
    let world = World::new();
    let claimed = world.claimed(binding(|_| {}), |_| {}).unwrap();
    let held = claimed.held();
    assert_eq!(held.intent(), world.lab.intent());
    assert_eq!(held.owned().operation_id(), world.lab.intent().operation_id);
    assert_eq!(held.owned().attempt(), "attempt");
    assert_eq!(held.landed().receipt(), world.lab.landed().receipt());
    let campaign = claimed.no_readers_campaign();
    let copy = campaign.clone();
    for view in [&campaign, &copy] {
        assert!(std::ptr::eq(view.invocation(), claimed.invocation()));
        assert!(std::ptr::eq(view.held(), claimed.held()));
    }
    fn owned<T: Send + Sync + 'static>(_: &T) {}
    owned(&campaign);
    owned(&claimed);
}

/// P0, P1: the held operation must be a transfer of the binding's tenant,
/// whose T and grant are its own, on the authority pair's store and prefix,
/// with the binding's installation, scope and lineage. Each row breaks one.
#[test]
fn amendment3_claimed_refuses_a_transfer_that_is_not_the_bindings() {
    let rows: [ClaimRow; 10] = [
        (
            "a retire",
            |_| {},
            |intent| {
                intent.payload = Payload::Retire {
                    tenant_id: TENANT.into(),
                    expected_receipt: "receipt".into(),
                    reason: "test".into(),
                    data_disposition: DataDisposition::Retain,
                }
            },
            "the held operation is not a transfer",
        ),
        (
            "another operation",
            |_| {},
            |intent| intent.operation_id = "f".repeat(32),
            "the grant or T is not the held transfer's",
        ),
        (
            "a payload of another tenant",
            |_| {},
            |intent| {
                if let Payload::Transfer { tenant_id, .. } = &mut intent.payload {
                    *tenant_id = "f".repeat(32);
                }
            },
            "the held transfer is not the binding's tenant",
        ),
        (
            "a binding of another tenant",
            |b| b["scope"]["tenant_id"] = "f".repeat(32).into(),
            |_| {},
            "the held transfer is not the binding's tenant",
        ),
        (
            "an authority in another container",
            |b| b["scope"]["authority"]["container"] = "other".into(),
            |_| {},
            "the held transfer's target is not the authority pair's store and prefix",
        ),
        (
            "an authority at another endpoint",
            |b| {
                b["scope"]["authority"]["endpoint"] = "https://other.example".into();
                b["archive"]["endpoint"] = "https://other.example".into();
            },
            |_| {},
            "the held transfer's target is not the authority pair's store and prefix",
        ),
        (
            "an authority under another prefix",
            |b| {
                b["scope"]["authority"]["prefix"] = "other/".into();
                b["archive"]["prefix"] = "other/".into();
            },
            |_| {},
            "the held transfer's target is not the authority pair's store and prefix",
        ),
        (
            "another installation",
            |b| b["scope"]["installation_id"] = "other".into(),
            |_| {},
            "the held transfer's target is not the binding's installation, scope and lineage",
        ),
        (
            "another scope",
            |b| b["scope"]["scope_id"] = "other".into(),
            |_| {},
            "the held transfer's target is not the binding's installation, scope and lineage",
        ),
        (
            "another lineage",
            |b| b["scope"]["lineage"] = "fedcba9876543210".into(),
            |_| {},
            "the held transfer's target is not the binding's installation, scope and lineage",
        ),
    ];
    for (name, edit_binding, edit_intent, message) in rows {
        let world = World::new();
        let error = refused(world.claimed(binding(edit_binding), edit_intent));
        assert_eq!(error.code, "invocation_binding_mismatch", "{name}");
        assert!(error.message.contains(message), "{name}: {}", error.message);
    }
}

/// AB1: K's ABSENT plan inputs refuse until item 8 composes them from R and
/// B, so K3 keeps custody.
#[test]
fn amendment3_k_absent_plan_inputs_refuse_until_item_8() {
    let world = World::new();
    let inputs = world
        .claimed(binding(|_| {}), |_| {})
        .unwrap()
        .absent_plan_inputs();
    let unwired = |error: ClosureError| assert_eq!(error, ClosureError::Unavailable(UNWIRED));
    unwired(inputs.roster().unwrap_err());
    let startup = contract::StartupBinding {
        claim: contract::ReceiptRef {
            locator: "claim".into(),
            digest: "0".repeat(64),
            revision: "1".into(),
        },
        epoch: 2,
        writer: "writer".into(),
        nonce: "nonce".into(),
        first_head: None,
    };
    unwired(inputs.target_route(&startup).unwrap_err());
    unwired(inputs.control_generation().unwrap_err());
    unwired(inputs.live_route().unwrap_err());
}

/// Lane V request 2: V's custody view refuses until item 8 wires it, so
/// S6's ledger never appends on an unverified owner. (`expected_lifecycle`
/// needs a K3-resolved closure, which only `reresolve` makes.)
#[test]
fn amendment3_v_suffix_custody_refuses_until_item_8() {
    let world = World::new();
    let custody = world
        .claimed(binding(|_| {}), |_| {})
        .unwrap()
        .suffix_custody();
    let context = json!({
        "writer_profile": "disposable-v1",
        "incarnation": "installation",
        "scope": "scope",
        "lineage": "0123456789abcdef",
        "store_prefix": "authority/",
    });
    let nonce = [0u8; 16];
    let lifecycle: image_quarantine::Lifecycle = serde_json::from_value(json!({
        "context": context,
        "operation": world.lab.intent().operation_id,
        "generation": 1,
        "owner": "attempt",
        "fence": 1,
        "reservation": "reservation",
        "reservation_generation": 1,
        "transfer_digest": world.lab.landed().receipt(),
        "successor": {"context": context, "epoch": 2, "writer": "writer", "nonce": nonce},
        "successor_head": "0".repeat(64),
        "reader": {"NoReadersRequired": "0".repeat(64)},
        "round": "round",
    }))
    .unwrap();
    assert!(matches!(
        RecordOwnership::check(&*custody, &lifecycle),
        Err(Unknown::Missing(message)) if message == UNWIRED_CUSTODY
    ));
    // Decision 39: the same custody is the membership seal's ownership, as
    // `Membership::seal` takes it.
    let seal = Seal {
        operation_id: world.lab.intent().operation_id.clone(),
        lifecycle_generation: 1,
        fence: 1,
        transfer_digest: world.lab.landed().receipt().to_owned(),
        successor_epoch: 2,
        sealed_unix_ms: 1,
    };
    let ownership: &dyn MembershipOwnership = &*custody;
    assert!(matches!(
        ownership.check(&seal),
        Err(Unknown::Missing(message)) if message == UNWIRED_CUSTODY
    ));
}

/// AB1: the roster names two lower-case SHA-256 hex digests.
#[test]
fn amendment3_the_absent_roster_is_two_sha256_digests() {
    let (configuration, revision) = ("0123456789abcdef".repeat(4), "f".repeat(64));
    let roster = AbsentRoster::new(configuration.clone(), revision.clone()).unwrap();
    assert_eq!(
        (roster.configuration_sha256(), roster.revision()),
        (configuration.as_str(), revision.as_str())
    );
    for bad in [
        "0123456789ABCDEF".repeat(4),
        "0".repeat(63),
        "0".repeat(65),
        "g".repeat(64),
        String::new(),
    ] {
        for roster in [
            AbsentRoster::new(bad.clone(), revision.clone()),
            AbsentRoster::new(configuration.clone(), bad.clone()),
        ] {
            assert_eq!(
                roster,
                Err(ClosureError::Invalid("ABSENT roster digests")),
                "{bad}"
            );
        }
    }
}
