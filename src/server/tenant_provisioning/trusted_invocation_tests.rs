//! DD-009 E7 item 0 amendment 3: the trusted invocation (lane I). These
//! pin P1's invariants in `TrustedInvocation::new` and `claimed`, that the
//! views share one context (P0), and item 8's wiring: `connect`, the staged
//! runners, CR-I8-2's successor route and K's and V's views
//! (`dd009-e7-scope.md`, sections 4, 10, 14 and 15).

use super::*;
use crate::server::{
    authority::HeadRef,
    cloud_backup::fake::{Memory, Op},
    failover::operations::phase_two::{
        lifecycle::suffix::{
            SuffixPending, SuffixResult, driver::IdentityContext, production, qualification,
        },
        reservation_context::resolve_suffix_reservation,
    },
    image_quarantine::Unknown,
    reader_apply::no_readers::{Category, Code, Outcome},
    tenant_provisioning::{
        DataDisposition,
        d9_readers::policy::PolicyStatus,
        landed_fixture::Landed,
        no_reader_sources::{C4Stage, SuffixLiveStage, VerifiedCampaignC4},
        suffix_context::{self, QualifiedSuffixRunner, StagedC4, StagedSuffix, verify_stage},
        transfer,
    },
    writer_authority::image::membership::Seal,
};
use serde_json::{Value, json};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
pub(super) const NOW: u64 = 1_700_000_000_123;
const ARCHIVE_TARGET: &[u8] = br#"{"account":"target","container":"data","prefix":"authority/"}"#;
/// The evidence pair's prefix in [`World`]'s invocations. The owners' tests
/// read it (P5).
pub(super) const EVIDENCE_PREFIX: &str = "c4/";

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
pub(super) fn binding(edit: impl FnOnce(&mut Value)) -> CampaignBinding {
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
/// invocation connects beside its operation records. It is also P5's owner
/// fixture (`dd009-e7-scope.md`, section 17): the live readers' tests reach
/// it as `super::super::tests::World`.
pub(super) struct World {
    lab: Landed,
    pub(super) authority: Arc<dyn ObjectStore>,
    pub(super) archive: Arc<dyn ObjectStore>,
    pub(super) evidence: Arc<dyn ObjectStore>,
}

impl World {
    pub(super) fn new() -> Self {
        Self {
            lab: Landed::new(),
            authority: Arc::new(Memory::default()),
            archive: Arc::new(Memory::default()),
            evidence: Arc::new(Memory::default()),
        }
    }

    /// A landed transfer whose T moved this world's own authority
    /// (`Landed::over`): the authority pair an invocation connects holds
    /// T's record at E+1 and the lifecycle guard, as a production run
    /// finds them (section 16).
    fn over() -> Self {
        let authority = Arc::new(Memory::default());
        let store = AuthorityStore::new(authority.clone(), "authority/".into());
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
        Self {
            lab: Landed::over(authority.clone(), "authority/"),
            authority,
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
                    prefix: EVIDENCE_PREFIX.into(),
                    ..binding.archive.clone()
                },
            ),
        }
    }

    /// P5's owner fixture: an invocation over this world for `binding`,
    /// with each pair as [`Self::connected`] scopes it.
    pub(super) fn invoked(&self, binding: CampaignBinding) -> Result<TrustedInvocation, ApiError> {
        self.invocation(binding, |_, _| {})
    }

    /// P5's owner fixture: retains `bytes` create-only in this world's
    /// evidence store at their content address, under the evidence prefix,
    /// and returns their reference, with `media_type`.
    pub(super) fn retain(&self, bytes: &[u8], media_type: &str) -> ArtifactRef {
        let raw_sha256 = sha_hex(bytes);
        let name = format!("objects/{raw_sha256}");
        let retention_revision = self
            .evidence
            .put(
                &format!("{EVIDENCE_PREFIX}{name}"),
                bytes,
                crate::server::cloud_backup::Cond::Create,
            )
            .unwrap();
        ArtifactRef {
            name,
            raw_sha256,
            byte_length: bytes.len() as u64,
            media_type: media_type.into(),
            retention_revision,
        }
    }

    fn invocation(
        &self,
        binding: CampaignBinding,
        edit: impl FnOnce(&Self, &mut Connected),
    ) -> Result<TrustedInvocation, ApiError> {
        self.invocation_with(binding, c4(), edit)
    }

    /// [`Self::invocation`] with the C4 pair `c4`: W6's requested staged run
    /// takes its own from its request.
    fn invocation_with(
        &self,
        binding: CampaignBinding,
        c4: C4Refs,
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
            c4,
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

/// Loopback emulator targets on a closed port, with the run's containers:
/// connecting to them does no I/O, and nothing below reads a store.
const AUTHORITY_EMULATOR: &str = r#"{"account":"devstoreaccount1","container":"s8-data","coordination_container":"s8-authority","prefix":"seed/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#;
const CONTROL_EMULATOR: &str = r#"{"account":"devstoreaccount1","container":"s8-control-data","coordination_container":"s8-control","prefix":"control/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#;
const EVIDENCE_EMULATOR: &str = r#"{"account":"devstoreaccount1","container":"s8-evidence","prefix":"c4/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#;

/// Item 8: `connect` reads every file the verb was given, and resolves the
/// evidence store's one container, before it reads a key or connects. A
/// file it cannot read is 400 (`invalid_target` for a target file,
/// `invocation_file_invalid` for the binding and the C4 references), even
/// beside a missing key file, which would otherwise refuse 502
/// `invalid_shared_key`. It connects only with the explicit key files, the
/// control target's too, never an ambient one, then parses what it read: a
/// binding file that is not a binding is refused only after connecting,
/// which does no I/O here.
#[test]
fn item8_connect_reads_every_file_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let control = write("control.json", CONTROL_EMULATOR.as_bytes());
    let authority = write("authority.json", AUTHORITY_EMULATOR.as_bytes());
    let evidence = write("evidence.json", EVIDENCE_EMULATOR.as_bytes());
    let coordinated = write("coordinated.json", AUTHORITY_EMULATOR.as_bytes());
    let binding = write("binding.json", b"{}");
    let foundation = write("foundation.json", b"{}");
    let live = write("live.json", b"{}");
    let key = write("key", b"c2VjcmV0LWtleS1ub3QtZWNob2Vk");
    let missing = dir.path().join("missing.json");
    let no_key = dir.path().join("missing-key");
    let base = InvocationFiles {
        control_target: &control,
        control_key: Some(&key),
        object: "state.json",
        authority_target: &authority,
        authority_key: Some(&no_key),
        evidence_target: &evidence,
        evidence_key: Some(&key),
        campaign_binding: &binding,
        c4_foundation: &foundation,
        c4_live: &live,
    };
    let (bad, gateway) = (StatusCode::BAD_REQUEST, StatusCode::BAD_GATEWAY);
    let rows = [
        (
            "the control target",
            InvocationFiles {
                control_target: &missing,
                ..base
            },
            (bad, "invalid_target"),
            "could not be read",
        ),
        (
            "the authority target",
            InvocationFiles {
                authority_target: &missing,
                ..base
            },
            (bad, "invalid_target"),
            "could not be read",
        ),
        (
            "the evidence target",
            InvocationFiles {
                evidence_target: &missing,
                ..base
            },
            (bad, "invalid_target"),
            "could not be read",
        ),
        (
            "the campaign binding",
            InvocationFiles {
                campaign_binding: &missing,
                ..base
            },
            (bad, "invocation_file_invalid"),
            "could not be read",
        ),
        (
            "the C4 foundation reference",
            InvocationFiles {
                c4_foundation: &missing,
                ..base
            },
            (bad, "invocation_file_invalid"),
            "could not be read",
        ),
        (
            "the C4 live reference",
            InvocationFiles {
                c4_live: &missing,
                ..base
            },
            (bad, "invocation_file_invalid"),
            "could not be read",
        ),
        (
            "an evidence target with a coordination container",
            InvocationFiles {
                evidence_target: &coordinated,
                ..base
            },
            (bad, "invalid_target"),
            "one container",
        ),
        (
            "the control key",
            InvocationFiles {
                control_key: Some(&no_key),
                authority_key: Some(&key),
                ..base
            },
            (gateway, "invalid_shared_key"),
            "cannot read the shared key file",
        ),
        (
            "the authority key",
            InvocationFiles { ..base },
            (gateway, "invalid_shared_key"),
            "cannot read the shared key file",
        ),
        (
            "the evidence key",
            InvocationFiles {
                authority_key: Some(&key),
                evidence_key: Some(&no_key),
                ..base
            },
            (gateway, "invalid_shared_key"),
            "cannot read the shared key file",
        ),
        (
            "no evidence key file, and no ambient key",
            InvocationFiles {
                authority_key: Some(&key),
                evidence_key: None,
                ..base
            },
            (gateway, "invalid_input"),
            "needs a shared key file",
        ),
        (
            "no control key file, and no ambient key",
            InvocationFiles {
                control_key: None,
                authority_key: Some(&key),
                ..base
            },
            (gateway, "invalid_input"),
            "needs a shared key file",
        ),
        (
            "connected, then a binding file that is not a binding",
            InvocationFiles {
                authority_key: Some(&key),
                ..base
            },
            (bad, "invocation_file_invalid"),
            "is not a campaign binding",
        ),
    ];
    for (what, files, refusal, detail) in rows {
        let error = refused(TrustedInvocation::connect(&files));
        assert_eq!((error.status, error.code), refusal, "{what}");
        assert!(error.message.contains(detail), "{what}: {}", error.message);
    }
}

const LINEAGE: &str = "0123456789abcdef";
const OPERATIONS: &str = "control/tenant-operations";
const AUTHORITY_TARGET: &str = r#"{"account":"vhas8run","container":"s8-data","coordination_container":"s8-authority","prefix":"seed/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
const CONTROL_TARGET: &str = r#"{"account":"vhas8run","container":"s8-control-data","coordination_container":"s8-control","prefix":"control/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
const EVIDENCE_TARGET: &str = r#"{"account":"vhas8run","container":"s8-evidence","prefix":"c4/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;

/// What item 8's `connect` read and connected for one run: the six files'
/// bytes, and fake authority, archive and evidence stores beside the
/// operation records. The authority holds a record of `profile`, and the
/// binding file is G's candidate binding with the live product half.
struct Live {
    ops: Operations,
    authority: Arc<Memory>,
    archive: Arc<Memory>,
    evidence: Arc<Memory>,
    bytes: InvocationBytes,
}

impl Live {
    fn new() -> Self {
        Self::with(Some(WriterProfile::DisposableV1))
    }

    fn with(profile: Option<WriterProfile>) -> Self {
        use super::super::campaign_binding::{Authenticated, product_binding};
        let authority = Arc::new(Memory::default());
        AuthorityStore::new(authority.clone(), "seed/".into())
            .create_profiled("installation", "scope", LINEAGE, profile)
            .unwrap();
        let target = |text: &str| serde_json::from_str::<Target>(text).unwrap();
        let product = product_binding(&Authenticated {
            installation_id: "installation",
            scope_id: "scope",
            lineage: LINEAGE,
            tenant_id: TENANT,
            authority: &target(AUTHORITY_TARGET),
            authority_bytes: AUTHORITY_TARGET.as_bytes(),
            control: &target(CONTROL_TARGET),
            operations_prefix: OPERATIONS,
        })
        .unwrap();
        let mut binding = qualification::tests::candidate()["binding"].clone();
        binding["scope"] = serde_json::to_value(&product.scope).unwrap();
        binding["archive"] = serde_json::to_value(&product.archive).unwrap();
        binding["archive_target_digest"] =
            serde_json::to_value(&product.archive_target_digest).unwrap();
        let c4 = c4();
        Self {
            ops: Operations::new(Arc::new(Memory::default()), OPERATIONS),
            authority,
            archive: Arc::new(Memory::default()),
            evidence: Arc::new(Memory::default()),
            bytes: InvocationBytes {
                control_target: CONTROL_TARGET.into(),
                authority_target: AUTHORITY_TARGET.into(),
                evidence_target: EVIDENCE_TARGET.into(),
                campaign_binding: serde_json::to_vec(&binding).unwrap(),
                c4_foundation: serde_json::to_vec(c4.foundation()).unwrap(),
                c4_live: serde_json::to_vec(c4.live()).unwrap(),
            },
        }
    }

    fn binding(&self) -> CampaignBinding {
        serde_json::from_slice(&self.bytes.campaign_binding).unwrap()
    }

    /// The binding file after `edit` changes its JSON.
    fn edit_binding(&mut self, edit: fn(&mut Value)) {
        let mut binding: Value = serde_json::from_slice(&self.bytes.campaign_binding).unwrap();
        edit(&mut binding);
        self.bytes.campaign_binding = serde_json::to_vec(&binding).unwrap();
    }

    fn assemble(&self) -> Result<TrustedInvocation, ApiError> {
        TrustedInvocation::assemble(
            &self.ops,
            Arc::new(|| Ok(NOW)),
            &self.bytes,
            ConnectedStores {
                authority: self.authority.clone(),
                archive: self.archive.clone(),
                evidence: self.evidence.clone(),
            },
        )
    }
}

/// Item 8 (P0, P1): over what `connect` read and connected, the invocation
/// holds the binding file's binding, whose product half is the live one;
/// the authority target file's exact bytes; each pair at its live scope,
/// the operations pair over the operation records' own store; the sets
/// over the authority and archive stores; and the named C4 references.
#[test]
fn item8_connect_assembles_the_live_product_half_and_the_named_files() {
    let live = Live::new();
    let invocation = live.assemble().unwrap();
    let binding = live.binding();
    assert_eq!(invocation.binding(), &binding);
    assert_eq!(invocation.now_unix_ms().unwrap(), NOW);
    assert_eq!(
        invocation.archive_target_bytes(),
        AUTHORITY_TARGET.as_bytes()
    );
    let evidence = super::super::campaign_binding::evidence_scope(
        &serde_json::from_str(EVIDENCE_TARGET).unwrap(),
    )
    .unwrap();
    let stores: [Arc<dyn ObjectStore>; 4] = [
        live.authority.clone(),
        live.ops.store.clone(),
        live.archive.clone(),
        live.evidence.clone(),
    ];
    for ((pair, scope), store) in [
        (invocation.authority(), &binding.scope.authority),
        (invocation.operations(), &binding.scope.operations),
        (invocation.archive(), &binding.archive),
        (invocation.evidence(), &evidence),
    ]
    .into_iter()
    .zip(&stores)
    {
        assert!(Arc::ptr_eq(pair.store(), store), "{scope:?}");
        assert_eq!(pair.scope(), scope);
    }
    assert_eq!(
        (evidence.account.as_str(), evidence.container.as_str()),
        ("vhas8run", "s8-evidence")
    );
    let (coordination, prefix) = invocation.sets().coordination();
    assert!(Arc::ptr_eq(&coordination, &stores[0]));
    assert_eq!(prefix, "seed/");
    assert_eq!(invocation.c4(), &c4());
}

/// The archive is the authority target's data container alone: connected
/// as its own target, its one store is the archive scope's container.
#[test]
fn item8_the_archive_is_the_authority_targets_data_container() {
    use super::super::campaign_binding::{archive_scope, authority_scope};
    let authority: Target = serde_json::from_str(AUTHORITY_TARGET).unwrap();
    let archive = archive_target(&authority);
    assert_eq!(archive.coordination_container, None);
    assert_eq!(
        authority_scope(&archive).unwrap(),
        archive_scope(&authority).unwrap()
    );
    assert_eq!(
        Target {
            coordination_container: authority.coordination_container.clone(),
            ..archive
        },
        authority
    );
}

/// Item 8: `connect` connects exactly four stores, once each, from the
/// bytes it read and only the explicit key files: the control target with
/// its key, the authority target with its key, the authority target's data
/// container alone (the archive) with that key, and the evidence target
/// with its own. Through a connector that records each connection over the
/// live world's stores, it then holds those stores: `connect`'s success
/// path, offline. The control target's store holds the control state and
/// the operation records `work` runs over, named as `Deployments::connect`
/// names them, and is the invocation's operations pair.
#[test]
fn item8_connect_connects_the_authority_its_archive_and_the_evidence() {
    let live = Live::new();
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let control = write("control.json", &live.bytes.control_target);
    let authority = write("authority.json", &live.bytes.authority_target);
    let evidence = write("evidence.json", &live.bytes.evidence_target);
    let binding = write("binding.json", &live.bytes.campaign_binding);
    let foundation = write("foundation.json", &live.bytes.c4_foundation);
    let reference = write("live.json", &live.bytes.c4_live);
    let control_key = write("control-key", b"a2V5LWZvci10aGUtY29udHJvbA==");
    let authority_key = write("authority-key", b"a2V5LWZvci10aGUtYXV0aG9yaXR5");
    let evidence_key = write("evidence-key", b"a2V5LWZvci10aGUtZXZpZGVuY2U=");
    let files = InvocationFiles {
        control_target: &control,
        control_key: Some(&control_key),
        object: "state.json",
        authority_target: &authority,
        authority_key: Some(&authority_key),
        evidence_target: &evidence,
        evidence_key: Some(&evidence_key),
        campaign_binding: &binding,
        c4_foundation: &foundation,
        c4_live: &reference,
    };
    let stores: [Arc<dyn ObjectStore>; 4] = [
        live.ops.store.clone(),
        live.authority.clone(),
        live.archive.clone(),
        live.evidence.clone(),
    ];
    let connected = std::cell::RefCell::new(Vec::new());
    let (control, invocation) = TrustedInvocation::connect_with(&files, &|target, key| {
        connected.borrow_mut().push((target.clone(), key));
        Ok(stores[run_target(target)].clone())
    })
    .unwrap();
    let target = |text: &str| serde_json::from_str::<Target>(text).unwrap();
    let key = |path: &std::path::Path| Some(azure::read_shared_key(path).unwrap());
    assert_eq!(
        connected.into_inner(),
        [
            (target(CONTROL_TARGET), key(&control_key)),
            (target(AUTHORITY_TARGET), key(&authority_key)),
            (
                archive_target(&target(AUTHORITY_TARGET)),
                key(&authority_key)
            ),
            (target(EVIDENCE_TARGET), key(&evidence_key)),
        ]
    );
    for (pair, store) in [
        invocation.authority(),
        invocation.archive(),
        invocation.evidence(),
    ]
    .into_iter()
    .zip(&stores[1..])
    {
        assert!(Arc::ptr_eq(pair.store(), store));
    }
    assert!(Arc::ptr_eq(
        invocation.operations().store(),
        &live.ops.store
    ));
    let deployments = control.deployments();
    assert!(Arc::ptr_eq(&deployments.ops().store, &live.ops.store));
    assert_eq!(deployments.ops().prefix, OPERATIONS);
    assert_eq!(
        super::super::admin::Deployments::names("control/", "state.json"),
        ("control/state.json".to_owned(), OPERATIONS.to_owned())
    );
    assert_eq!(invocation.binding(), &live.binding());
    assert_eq!(
        invocation.archive_target_bytes(),
        AUTHORITY_TARGET.as_bytes()
    );
    assert_eq!(invocation.c4(), &c4());
}

/// Which of the run's four targets `target` is: the control target, the
/// authority target, its data container alone (the archive), or the
/// evidence target.
fn run_target(target: &Target) -> usize {
    match (
        target.container.as_str(),
        target.coordination_container.as_deref(),
    ) {
        ("s8-control-data", Some("s8-control")) => 0,
        ("s8-data", Some("s8-authority")) => 1,
        ("s8-data", None) => 2,
        ("s8-evidence", None) => 3,
        other => panic!("not one of the run's targets: {other:?}"),
    }
}

/// DD-009 decision 41 W6: a drv step's evidence pair (`evidence_pair`),
/// from one read of `--evidence-target-file` and only its explicit key
/// file. The connector gets exactly the target that read parsed, and the
/// pair's prefix is that target's scope prefix. A file that cannot be read,
/// or a target that is not one container, refuses before anything is
/// connected.
#[test]
fn w6_evidence_pair_connects_the_evidence_target_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("evidence.json");
    std::fs::write(&file, EVIDENCE_TARGET).unwrap();
    let store: Arc<dyn ObjectStore> = Arc::new(Memory::default());
    let connected = std::cell::RefCell::new(Vec::new());
    let connector = |target: &Target, key: Option<Vec<u8>>| {
        connected.borrow_mut().push((run_target(target), key));
        Ok(store.clone())
    };
    let (evidence, prefix) = evidence_pair_with(&file, None, &connector).unwrap();
    assert!(Arc::ptr_eq(&evidence, &store));
    assert_eq!(prefix, EVIDENCE_PREFIX);
    assert_eq!(*connected.borrow(), [(3, None)]);

    connected.borrow_mut().clear();
    let error = refused(evidence_pair_with(
        &dir.path().join("absent.json"),
        None,
        &connector,
    ));
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "invalid_target",
            "the evidence target file could not be read"
        )
    );
    std::fs::write(&file, CONTROL_TARGET).unwrap();
    let error = refused(evidence_pair_with(&file, None, &connector));
    assert_eq!(error.code, "invalid_target");
    assert!(
        error.message.contains("names one container"),
        "{}",
        error.message
    );
    assert!(connected.borrow().is_empty());
}

/// Item 8 (the slices 3-4 review's finding 4, G's root of trust): one read
/// of the control target names everything a staged run reads it for. The
/// control state (the object `--object` names) and operation records
/// `work` runs over, and the invocation's operations pair at the binding's
/// operations scope, are the one store `connect` connected from it. G
/// reads its acceptance there. Any other connection of the control
/// target, as from another read of its file, reaches a container that
/// holds a valid-looking acceptance: it is never made, so G refuses at the
/// read-back of the empty container, never further.
#[test]
fn item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target() {
    let mut live = Live::new();
    live.edit_binding(s8_campaign);
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let control = write("control.json", &live.bytes.control_target);
    let authority = write("authority.json", &live.bytes.authority_target);
    let evidence = write("evidence.json", &live.bytes.evidence_target);
    let binding = write("binding.json", &live.bytes.campaign_binding);
    let foundation = write("foundation.json", &live.bytes.c4_foundation);
    let reference = write("live.json", &live.bytes.c4_live);
    let files = InvocationFiles {
        control_target: &control,
        control_key: None,
        object: "deployments.json",
        authority_target: &authority,
        authority_key: None,
        evidence_target: &evidence,
        evidence_key: None,
        campaign_binding: &binding,
        c4_foundation: &foundation,
        c4_live: &reference,
    };
    let memory = Arc::new(Memory::default());
    memory.set_raw("control/deployments.json", b"not a control state");
    let named: Arc<dyn ObjectStore> = memory;
    let other = Arc::new(Memory::default());
    let scoped = live.binding();
    let root = scoped.scope.operations.prefix.clone();
    other.set_raw(
        &format!("{root}{}", qualification::acceptance_key(&scoped).unwrap()),
        &serde_json::to_vec(&qualification::tests::acceptance()).unwrap(),
    );
    let reread: Arc<dyn ObjectStore> = other.clone();
    let stores: [Arc<dyn ObjectStore>; 4] = [
        named.clone(),
        live.authority.clone(),
        live.archive.clone(),
        live.evidence.clone(),
    ];
    let controls = std::cell::Cell::new(0);
    let (control, invocation) = TrustedInvocation::connect_with(&files, &|target, _| {
        Ok(match run_target(target) {
            0 if controls.replace(controls.get() + 1) > 0 => reread.clone(),
            which => stores[which].clone(),
        })
    })
    .unwrap();
    assert_eq!(controls.get(), 1, "the control target is connected once");
    assert!(Arc::ptr_eq(&control.deployments().ops().store, &named));
    assert!(Arc::ptr_eq(invocation.operations().store(), &named));
    // The control state `work` reads is the object `--object` names there.
    for objects in [&control.objects(), control.deployments().objects()] {
        assert_eq!(
            objects.read_published().err().map(|error| error.code),
            Some("control_state_invalid")
        );
    }
    assert_eq!(invocation.operations().scope(), &scoped.scope.operations);
    let (store, at) = LiveBindings::operations_store(&invocation).unwrap();
    assert_eq!(at, root);
    let error = qualification::read_acceptance(store, at, invocation.binding()).unwrap_err();
    assert!(
        error
            .message
            .contains("acceptance read-back failed: NotFound"),
        "{}",
        error.message
    );
    let elsewhere =
        qualification::read_acceptance(other.as_ref(), at, invocation.binding()).unwrap_err();
    assert!(
        !elsewhere.message.contains("NotFound"),
        "the other container holds an acceptance: {}",
        elsewhere.message
    );
}

/// One `connect` row: what it breaks, its edit of what was read and
/// connected, and the refusal it must meet: its code, and its message too
/// where the row names one.
type ConnectRow = (&'static str, fn(&mut Live), &'static str);

/// The refusal of a binding file whose product half is not the live one.
const PRODUCT_HALF: &str = "invocation_binding_mismatch: DD-009 E7 amendment 3: the campaign binding file's product half is not the live one";
/// P1's refusal of an evidence store that is not a container of its own in
/// the archive's account.
const OWN_EVIDENCE: &str = "invocation_binding_mismatch: DD-009 E7 amendment 3: the evidence store is not a container of its own in the archive's account";

/// Item 8: a binding file whose product half is not the live one is
/// refused by that comparison, before any pair is built: its scope, its
/// archive, or its archive target digest, which is that of the authority
/// target file's exact bytes. Any P1 break is refused by P1's own check. A
/// file that is not what it names, operation records outside the control
/// target's prefix, or an authority that is not disposable-v1, is refused
/// by its own check.
#[test]
fn item8_connect_refuses_what_is_not_the_live_binding() {
    let rows: [ConnectRow; 18] = [
        (
            "another installation",
            |live| live.edit_binding(|b| b["scope"]["installation_id"] = "other".into()),
            PRODUCT_HALF,
        ),
        (
            "another scope",
            |live| live.edit_binding(|b| b["scope"]["scope_id"] = "other".into()),
            PRODUCT_HALF,
        ),
        (
            "another lineage",
            |live| live.edit_binding(|b| b["scope"]["lineage"] = "fedcba9876543210".into()),
            PRODUCT_HALF,
        ),
        (
            "another authority container",
            |live| live.edit_binding(|b| b["scope"]["authority"]["container"] = "other".into()),
            PRODUCT_HALF,
        ),
        (
            "another operations root",
            |live| {
                live.edit_binding(|b| b["scope"]["operations"]["prefix"] = "control/other/".into())
            },
            PRODUCT_HALF,
        ),
        (
            "another archive container",
            |live| live.edit_binding(|b| b["archive"]["container"] = "other".into()),
            PRODUCT_HALF,
        ),
        (
            "another archive target digest",
            |live| {
                live.edit_binding(|b| b["archive_target_digest"]["value"] = "0".repeat(64).into())
            },
            PRODUCT_HALF,
        ),
        (
            "an equal authority target, written differently",
            |live| live.bytes.authority_target = AUTHORITY_TARGET.replace(',', ", ").into_bytes(),
            PRODUCT_HALF,
        ),
        (
            "evidence in the archive's container",
            |live| {
                live.bytes.evidence_target = EVIDENCE_TARGET
                    .replace("s8-evidence", "s8-data")
                    .into_bytes()
            },
            OWN_EVIDENCE,
        ),
        (
            "evidence in another account",
            |live| {
                live.bytes.evidence_target = EVIDENCE_TARGET
                    .replace("vhas8run", "otheraccount")
                    .into_bytes()
            },
            OWN_EVIDENCE,
        ),
        (
            "an evidence target with a coordination container",
            |live| {
                live.bytes.evidence_target = AUTHORITY_TARGET
                    .replace("s8-data", "s8-evidence")
                    .into_bytes()
            },
            "invalid_target",
        ),
        (
            "a control target that is not a target",
            |live| live.bytes.control_target = b"{}".to_vec(),
            "invalid_target",
        ),
        (
            "operation records outside the control target's prefix",
            |live| {
                live.ops = Operations::new(Arc::new(Memory::default()), "other/tenant-operations")
            },
            "invalid_target",
        ),
        (
            "a binding file that is not a binding",
            |live| live.bytes.campaign_binding = b"{}".to_vec(),
            "invocation_file_invalid",
        ),
        (
            "a foundation file that is not a reference",
            |live| live.bytes.c4_foundation = b"{}".to_vec(),
            "invocation_file_invalid",
        ),
        (
            "a live file that is not a reference",
            |live| live.bytes.c4_live = b"[]".to_vec(),
            "invocation_file_invalid",
        ),
        (
            "a legacy authority",
            |live| *live = Live::with(None),
            "profile_unsupported",
        ),
        (
            "no authority record",
            |live| live.authority = Arc::new(Memory::default()),
            "writer_authority_missing",
        ),
    ];
    for (what, edit, refusal) in rows {
        let mut live = Live::new();
        edit(&mut live);
        let error = refused(live.assemble());
        let shown = format!("{}: {}", error.code, error.message);
        assert!(shown.starts_with(refusal), "{what}: {shown}");
    }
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

/// A startup at `epoch`, which no store holds: the views below only compare
/// it.
fn startup_at(epoch: u64) -> contract::StartupBinding {
    contract::StartupBinding {
        claim: contract::ReceiptRef {
            locator: "claim".into(),
            digest: "0".repeat(64),
            revision: "1".into(),
        },
        epoch,
        writer: "writer".into(),
        nonce: "nonce".into(),
        first_head: None,
    }
}

/// Item 8 (AB1, section 15): K's ABSENT plan inputs over a claimed
/// invocation are PB's `absent_inputs`, with the run's frozen successor
/// route: the route itself at its own epoch and `Changed` at another, the
/// control state's generation now while the slot holds, and `Changed` for
/// the live route before it is published.
#[test]
fn item8_k_absent_plan_inputs_are_the_claimed_invocations() {
    let world = World::new();
    let route = successor_route(&world);
    let epoch = route.epoch.unwrap();
    let inputs = world
        .claimed(binding(|_| {}), |_| {})
        .unwrap()
        .absent_plan_inputs(route.clone());
    assert_eq!(inputs.target_route(&startup_at(epoch)), Ok(route));
    assert!(matches!(
        inputs.target_route(&startup_at(epoch + 1)),
        Err(ClosureError::Changed(_))
    ));
    assert_eq!(
        inputs.control_generation(),
        Ok(world.lab.objects().read().unwrap().0.generation())
    );
    assert!(
        matches!(inputs.live_route(), Err(ClosureError::Changed(_))),
        "nothing is published yet"
    );
}

/// Item 8 (lane V request 2, section 15): V's custody over a claimed
/// invocation is PC's `held_custody`. It refuses a lifecycle it never
/// returned (`Changed`), so S6's ledger never appends on it. As the
/// membership seal's ownership (decision 39), it accepts exactly the held
/// grant's seal at T's epoch under live custody, and refuses another
/// epoch's.
#[test]
fn item8_v_suffix_custody_is_the_claimed_invocations() {
    let world = World::new();
    let claimed = world.claimed(binding(|_| {}), |_| {}).unwrap();
    let custody = claimed.suffix_custody(startup_at(world.lab.landed().epoch()));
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
        Err(Unknown::Changed)
    ));
    let owned = claimed.held().owned();
    let seal = Seal {
        operation_id: owned.operation_id().to_owned(),
        lifecycle_generation: owned.lifecycle_generation(),
        fence: owned.fence_generation(),
        transfer_digest: owned.transfer_receipt().to_owned(),
        successor_epoch: claimed.held().landed().epoch(),
        sealed_unix_ms: 1,
    };
    let ownership: &dyn MembershipOwnership = &*custody;
    assert!(
        matches!(ownership.check(&seal), Ok(())),
        "the held grant's seal"
    );
    let other = Seal {
        successor_epoch: seal.successor_epoch + 1,
        ..seal
    };
    assert!(matches!(ownership.check(&other), Err(Unknown::Changed)));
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

/// Retains `bytes` in `live`'s evidence store at their content address,
/// under the evidence prefix, and returns their reference.
fn retain(live: &Live, bytes: &[u8]) -> ArtifactRef {
    let raw_sha256 = sha_hex(bytes);
    let name = format!("objects/{raw_sha256}");
    let retention_revision = live
        .evidence
        .put(
            &format!("c4/{name}"),
            bytes,
            crate::server::cloud_backup::Cond::Create,
        )
        .unwrap();
    ArtifactRef {
        name,
        raw_sha256,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision,
    }
}

/// G's candidate, from G's own fixture.
fn candidate() -> D9Candidate {
    serde_json::from_value(qualification::tests::candidate()).unwrap()
}

/// Item 8, the G view (amendment 3): an invocation's `LiveBindings` read
/// its own trusted clock and binding, and its operations pair's store and
/// scope prefix, which is the binding's operations root.
#[test]
fn item8_g_reads_the_invocations_clock_binding_and_operations_pair() {
    let live = Live::new();
    let invocation = live.assemble().unwrap();
    let view: &dyn LiveBindings = &invocation;
    assert_eq!(view.now_unix_ms().unwrap(), NOW);
    assert_eq!(view.trusted_binding().unwrap(), live.binding());
    let (store, root) = view.operations_store().unwrap();
    assert!(std::ptr::addr_eq(store, live.ops.store.as_ref()));
    assert_eq!(root, live.binding().scope.operations.prefix);
    assert_eq!(root, format!("{OPERATIONS}/"));
}

/// Item 8, the G view: `artifact` reads only a bounded content address
/// (`objects/<raw SHA-256>`) through the evidence pair, under its prefix,
/// at the reference's retention revision, and only the exact bytes the
/// reference names. Each refusal names its own check: a retained object
/// at a name that is not its content address is not read, nor are the
/// same bytes outside the evidence prefix, and a rewrite moves the
/// revision.
#[test]
fn item8_g_reads_an_artifact_only_at_its_revision_and_digest() {
    let live = Live::new();
    let invocation = live.assemble().unwrap();
    let bytes = br#"{"retained":true}"#;
    let reference = retain(&live, bytes);
    assert_eq!(invocation.artifact(&reference).unwrap(), bytes);
    const ADDRESS: &str = "reference is not a bounded content address";
    const UNREAD: &str = "could not be read";
    const REVISION: &str = "is not at its retention revision";
    const BYTES: &str = "is not the bytes its reference names";
    // What one row breaks, its edit of the reference, and its refusal.
    type Row = (&'static str, fn(&mut ArtifactRef), &'static str);
    let rows: [Row; 6] = [
        (
            "another revision",
            |r| r.retention_revision = "other".into(),
            REVISION,
        ),
        (
            "a digest that is not a SHA-256",
            |r| {
                r.raw_sha256 = "x".into();
                r.name = "objects/x".into();
            },
            ADDRESS,
        ),
        (
            "another digest",
            |r| {
                r.raw_sha256 = "0".repeat(64);
                r.name = format!("objects/{}", "0".repeat(64));
            },
            UNREAD,
        ),
        ("another length", |r| r.byte_length += 1, BYTES),
        ("no bytes", |r| r.byte_length = 0, ADDRESS),
        (
            "more than G's bound",
            |r| r.byte_length = 1024 * 1024 + 1,
            ADDRESS,
        ),
    ];
    let refusal = |reference: &ArtifactRef| {
        let error = refused(invocation.artifact(reference));
        assert_eq!(error.code, "qualification_missing");
        error.message
    };
    for (what, edit, expected) in rows {
        let mut changed = reference.clone();
        edit(&mut changed);
        let message = refusal(&changed);
        assert!(message.contains(expected), "{what}: {message}");
    }
    let put = |name: &str, bytes: &[u8]| {
        live.evidence
            .put(name, bytes, crate::server::cloud_backup::Cond::Create)
            .unwrap()
    };
    let planted = ArtifactRef {
        name: "objects/planted".into(),
        retention_revision: put("c4/objects/planted", bytes),
        ..reference.clone()
    };
    let message = refusal(&planted);
    assert!(message.contains(ADDRESS), "a planted name: {message}");
    let outside = br#"{"outside":true}"#;
    let sha = sha_hex(outside);
    let message = refusal(&ArtifactRef {
        name: format!("objects/{sha}"),
        raw_sha256: sha.clone(),
        byte_length: outside.len() as u64,
        media_type: "application/json".into(),
        retention_revision: put(&format!("objects/{sha}"), outside),
    });
    assert!(message.contains(UNREAD), "outside the prefix: {message}");
    let address = format!("c4/{}", reference.name);
    live.evidence.set_raw(&address, bytes);
    let message = refusal(&reference);
    assert!(message.contains(REVISION), "a rewrite: {message}");
    let other = br#"{"retained":null}"#;
    assert_eq!(other.len(), bytes.len());
    live.evidence.set_raw(&address, &other[..]);
    let tampered = ArtifactRef {
        retention_revision: live.evidence.get(&address, 1024).unwrap().etag,
        ..reference.clone()
    };
    let message = refusal(&tampered);
    assert!(
        message.contains(BYTES),
        "other bytes at its address: {message}"
    );
}
/// Item 8, the G view: `verify_target` requires the retained archive
/// target to be the exact bytes `connect` read, whose digest is the
/// binding's: not an equal target written differently, not another
/// digest, and not an unretained one.
#[test]
fn item8_g_verifies_the_target_against_the_bytes_connect_read() {
    let live = Live::new();
    let invocation = live.assemble().unwrap();
    let mut candidate = candidate();
    candidate.archive_target = retain(&live, AUTHORITY_TARGET.as_bytes());
    candidate.archive_target_digest = live.binding().archive_target_digest;
    invocation.verify_target(&candidate).unwrap();
    let mut written_differently = candidate.clone();
    written_differently.archive_target =
        retain(&live, AUTHORITY_TARGET.replace(',', ", ").as_bytes());
    let mut another_digest = candidate.clone();
    another_digest.archive_target_digest.value = "0".repeat(64);
    let mut unretained = candidate.clone();
    unretained.archive_target.retention_revision = "other".into();
    for (what, changed) in [
        ("an equal target written differently", written_differently),
        ("another digest", another_digest),
        ("an unretained target", unretained),
    ] {
        let error = refused(invocation.verify_target(&changed));
        assert_eq!(error.code, "qualification_missing", "{what}");
    }
}

/// Item 8, the G view: every reader without an authentic accepted input
/// refuses `qualification_missing`, naming the input it lacks, so no
/// invocation qualifies a suffix yet (G's finalized contract). Each row
/// names its reader's own refusal (P5, section 17): every reader is wired,
/// and names what this fixture lacks.
/// - Lane I's `authorize` reads the candidate's retained policies first,
///   and this fixture retained none.
/// - S3's provenance derives the acceptance key, and this binding is
///   outside G's S8 domain. Its WP-B1 reader finds no seed authorization.
///   Its prerequisite reader is under the compiled W1b, but for `s2-c`,
///   this row's, S2's live member fact is read first, and it finds the
///   successor pending.
/// - S7's reader reads the candidate's retained W2 result, and this
///   fixture retained none.
/// - S2's `runtime` reads W7, and this fixture retained none. Its capacity
///   readers resolve the successor at `work`'s call point, and this
///   fixture's record has no claim at its epoch.
#[test]
fn item8_g_refuses_every_reader_without_an_authentic_input() {
    let live = Live::new();
    let invocation = live.assemble().unwrap();
    let candidate = candidate();
    let binding = live.binding();
    let acceptor = AuthenticatedAcceptor {
        principal: candidate.binding.principals.drv.principal.clone(),
        authentication_kind: "entra-managed-identity".into(),
    };
    let capacity = CapacityFile::parse(
        &serde_json::to_vec(&json!({
            "schema": crate::server::writer_authority::image::capacity::CAPACITY_SCHEMA,
            "writer_profile": "disposable-v1",
            "measurement_profile_id": "test-profile.1",
            "measurement_sha256": "a".repeat(64),
            "platform": {
                "os": std::env::consts::OS, "architecture": std::env::consts::ARCH,
                "filesystem": "test", "binary_sha256": "b".repeat(64)
            },
            "budget_bytes": 1000, "overhead_bytes": 10, "free_reserve_bytes": 20,
            "restore_envelope": {
                "max_database_bytes": 100, "max_bundle_bytes": 50,
                "max_replay_segment_bytes": 30, "max_restored_bytes": 130,
                "additional_peak_bytes": 1000000000, "additional_peak_inodes": 2
            }
        }))
        .unwrap(),
    )
    .unwrap();
    const UNCLAIMED: &str = "D9 successor: writer epoch 1 has no claim yet (pending)";
    let rows: [(&str, Result<(), ApiError>, &str); 8] = [
        (
            "runtime",
            invocation.runtime().map(drop),
            "D9 image receipt (W7) is not retained",
        ),
        (
            "capacity_file",
            invocation.capacity_file().map(drop),
            UNCLAIMED,
        ),
        (
            "acceptance_provenance",
            invocation.acceptance_provenance(&binding, "acceptance", b"{}", "etag"),
            "D9 unsupported domain, resource group or incomplete campaign scope",
        ),
        (
            "authorize",
            invocation.authorize(&candidate, &acceptor),
            "could not be read: NotFound (the candidate's acceptor_policy)",
        ),
        (
            "verify_prerequisite",
            invocation.verify_prerequisite(&binding, &candidate.prerequisites[0]),
            UNCLAIMED,
        ),
        (
            "verify_capacity",
            invocation.verify_capacity(&candidate, &capacity),
            UNCLAIMED,
        ),
        (
            "verify_s7",
            invocation.verify_s7(&binding, &candidate.s7),
            "the retained artifact could not be read: NotFound",
        ),
        (
            "verify_wp_b1",
            invocation.verify_wp_b1(&candidate),
            "D9 WP-B1 seed-origin chain refused (Refused(MissingAuthorization))",
        ),
    ];
    for (reader, result, expected) in rows {
        let error = refused(result);
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "qualification_missing"),
            "{reader}"
        );
        assert!(
            error.message.contains(expected),
            "{reader}: {}",
            error.message
        );
    }
}

/// A staged run of `stage-1` at fence 2, whose files `qualify` never reads.
fn staged_suffix() -> StagedSuffix {
    let path = std::path::PathBuf::from;
    StagedSuffix {
        claim: transfer::StagedClaim {
            attempt: "stage-1".into(),
            fence: 2,
        },
        control_target: path("control.json"),
        control_key: None,
        object: "state.json".into(),
        authority_target: path("authority.json"),
        authority_key: None,
        campaign_binding: path("binding.json"),
        evidence_target: path("evidence.json"),
        evidence_key: None,
        c4_foundation: path("foundation.json"),
        c4_live: path("live.json"),
        successor_route: path("route.json"),
    }
}

/// The successor route CR-I8-2's checks accept for the landed fixture: its
/// tenant at T's epoch, dedicated and writer-only, with no reader, the
/// binding's lineage, disposable-v1's binding generation, and a writer on
/// the transfer target's app (`containerApps/writer`).
fn successor_route(world: &World) -> control_state::Route {
    control_state::Route {
        tenant: TENANT.into(),
        kind: control_state::Kind::Dedicated,
        writer: "https://writer.example.azurecontainerapps.io".into(),
        reader: None,
        audience: "vlite-successor".into(),
        lineage: 0x0123_4567_89ab_cdef,
        epoch: Some(world.lab.landed().epoch()),
        authority_mode: None,
        binding_generation: 0,
        read_routing: control_state::ReadRouting::WriterOnly,
    }
}

/// G's fixture artifact, wherever a test needs some retained reference.
fn artifact() -> qualification::ArtifactRef {
    serde_json::from_value(qualification::tests::candidate()["archive_target"].clone()).unwrap()
}

/// A live stage of the transfer `operation`, at `attempt` and `fence`.
fn suffix_live(operation: &str, attempt: &str, fence: u64) -> C4Stage {
    C4Stage::SuffixLive(Box::new(SuffixLiveStage {
        operation_id: operation.into(),
        attempt_id: attempt.into(),
        fence,
        reservation: artifact(),
    }))
}

/// B's verification of C4 packets whose live packet bound `stage`.
fn verified_c4(stage: C4Stage) -> VerifiedCampaignC4 {
    let digest = qualification::TaggedDigest {
        algorithm: "sha256".into(),
        domain: "test-only-c4".into(),
        value: "c".repeat(64),
    };
    VerifiedCampaignC4::for_test(digest.clone(), digest.clone(), digest, artifact(), stage)
}

/// The landed fixture's control state, as a staged run's one read of its
/// control target names it.
fn control(world: &World) -> Control {
    Control::new(world.records(), "control/", "state.json")
}

/// Every object of `memory`, by name: what a refused run must leave as it
/// found it.
fn objects(memory: &Memory) -> Vec<(String, Option<Vec<u8>>)> {
    memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = memory.raw(&name);
            (name, bytes)
        })
        .collect()
}

/// The binding moved into the S8 campaign's subscription and resource
/// group, with its workload identities in it, as G's own scoped fixture
/// does.
fn s8_campaign(binding: &mut Value) {
    const RG: &str =
        "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";
    binding["resource_group_id"] = RG.into();
    binding["subscription_id"] = "82506e98-9fdb-41f5-ab67-031005041a26".into();
    for name in ["drv", "gw", "w0"] {
        binding["principals"][name]["resource_id"] =
            format!("{RG}/providers/microsoft.managedidentity/userassignedidentities/{name}")
                .into();
    }
}

/// [`s8_campaign`], with the stores in a Blob account, so G's binding
/// checks pass and G reads its acceptance back. The owners' tests use it
/// too (P5).
pub(super) fn s8_domain(binding: &mut Value) {
    s8_campaign(binding);
    let blob = |store: &mut Value| {
        store["account"] = "vlitetarget".into();
        store["endpoint"] = "https://vlitetarget.blob.core.windows.net".into();
    };
    blob(&mut binding["scope"]["authority"]);
    blob(&mut binding["scope"]["operations"]);
    blob(&mut binding["archive"]);
}

/// Item 8 (ruling (a) on S3's B4 review F1): a staged run reads its
/// transfer and its tenant's slot before B's C4 for the stage. Each run
/// that cannot act refuses with B never asked, so no C4 invocation is
/// consumed and nothing is claimed or written: another tenant's binding,
/// a transfer whose T has not landed (CR-I8-2's check needs T's epoch), an
/// unknown operation, an operation that is not a transfer, a transfer
/// sealed terminal (the window before its slot is released), a slot that
/// is not this transfer's reservation at its L, and a requested
/// cancellation. In the last, the attempt settling the cancellation keeps
/// the grant it holds.
#[test]
fn item8_a_staged_run_checks_its_transfer_before_b() {
    use super::super::{Fleet, Payload, SCHEMA, Terminal, TerminalOutcome};
    const CONTROL: &str = "control/state.json";
    let slot = |world: &World, edit: fn(&mut Value)| {
        let mut control: Value =
            serde_json::from_slice(&world.lab.memory().raw(CONTROL).unwrap()).unwrap();
        edit(&mut control["lifecycle"][0]);
        world
            .lab
            .memory()
            .set_raw(CONTROL, &serde_json::to_vec(&control).unwrap());
    };
    let transfer = |world: &World| world.lab.intent().operation_id.clone();
    type Row<'a> = (
        &'a str,
        fn(&mut Value),
        &'a dyn Fn(&World) -> String,
        StatusCode,
        &'a str,
    );
    let rows: [Row<'_>; 11] = [
        (
            "another tenant's binding",
            |b| b["scope"]["tenant_id"] = "f".repeat(32).into(),
            &transfer,
            StatusCode::CONFLICT,
            "invocation_binding_mismatch",
        ),
        (
            "T not landed",
            |_| {},
            &|world| {
                // The phase two's operation record gone: T reads as never
                // dispatched, with the slot still the transfer's.
                let record = format!(
                    "ops/failover/failover-operations/{}.json",
                    world.lab.landed().phase_two_id()
                );
                world.lab.memory().delete(&record).unwrap();
                transfer(world)
            },
            StatusCode::CONFLICT,
            "transfer_not_landed",
        ),
        (
            "an unknown operation",
            |_| {},
            &|_| "e".repeat(32),
            StatusCode::NOT_FOUND,
            "operation_not_found",
        ),
        (
            "not a transfer",
            |_| {},
            &|world| {
                let payload = Payload::SetReaders {
                    tenant_id: TENANT.into(),
                    fleet: Fleet::Absent {},
                };
                let accepted =
                    world
                        .lab
                        .operations()
                        .accept("admin", "readers", &payload, &[], NOW);
                accepted.unwrap().intent.operation_id
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_a_transfer",
        ),
        (
            "sealed terminal",
            |_| {},
            &|world| {
                let intent = world.lab.intent();
                let terminal = Terminal {
                    schema: SCHEMA.into(),
                    operation_id: intent.operation_id.clone(),
                    tenant_id: intent.tenant_id.clone(),
                    request_digest: intent.request_digest.clone(),
                    outcome: TerminalOutcome::Cancelled,
                    sealed_unix_ms: NOW,
                };
                let name = world
                    .lab
                    .operations()
                    .name(&intent.operation_id, "terminal.json");
                world
                    .lab
                    .memory()
                    .set_raw(&name, &serde_json::to_vec(&terminal).unwrap());
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "another operation's slot",
            |_| {},
            &|world| {
                slot(world, |e| e["slot"]["operation_id"] = "f".repeat(32).into());
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "another request's slot",
            |_| {},
            &|world| {
                slot(world, |e| {
                    e["slot"]["request_digest"] = "0".repeat(64).into()
                });
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "another kind's slot",
            |_| {},
            &|world| {
                slot(world, |e| e["slot"]["kind"] = "retire".into());
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "the slot at another L",
            |_| {},
            &|world| {
                slot(world, |e| e["generation"] = 99.into());
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "no slot",
            |_| {},
            &|world| {
                let mut control: Value =
                    serde_json::from_slice(&world.lab.memory().raw(CONTROL).unwrap()).unwrap();
                control["lifecycle"] = Value::Array(Vec::new());
                world
                    .lab
                    .memory()
                    .set_raw(CONTROL, &serde_json::to_vec(&control).unwrap());
                transfer(world)
            },
            StatusCode::CONFLICT,
            "operation_terminal",
        ),
        (
            "a requested cancellation",
            |_| {},
            &|world| {
                let operation = transfer(world);
                world
                    .lab
                    .objects()
                    .update(NOW, |snapshot| {
                        snapshot.request_cancel(TENANT, &operation, NOW)
                    })
                    .unwrap();
                operation
            },
            StatusCode::CONFLICT,
            "operation_cancelled",
        ),
    ];
    for (row, edit, operation, status, code) in rows {
        let world = World::new();
        // The attempt settling the transfer already holds the suffix's
        // grant (ruling D5 lets it claim under a cancellation).
        let settler = world.lab.claim("settler").unwrap();
        let operation = operation(&world);
        let invocation = world.invocation(binding(edit), |_, _| {}).unwrap();
        let asked = std::cell::Cell::new(0);
        let before = objects(world.lab.memory());
        let error = refused(staged_suffix().qualify(
            world.lab.operations(),
            world.lab.objects(),
            &operation,
            invocation,
            successor_route(&world),
            control(&world),
            &|_, _, _| {
                asked.set(asked.get() + 1);
                Err(Outcome::Unsupported {
                    reason: "B is not asked".into(),
                })
            },
        ));
        assert_eq!(
            (error.status, error.code),
            (status, code),
            "{row}: {}",
            error.message
        );
        assert_eq!(asked.get(), 0, "{row}: B is never asked");
        assert_eq!(
            objects(world.lab.memory()),
            before,
            "{row}: nothing written"
        );
        let transfer = &world.lab.intent().operation_id;
        assert_eq!(
            world.lab.operations().journal(transfer).unwrap().fence,
            settler.fence_generation(),
            "{row}: the settler's grant holds"
        );
    }
}

/// Item 8 (CR-I8-1): once its transfer checks pass, a stage is qualified
/// by B's C4 for exactly that stage, asked once, and then by G, before any
/// claim. Each B refusal refuses the run with nothing claimed. A stage B
/// verified that is not this run's (another transfer's, another attempt,
/// another fence, or no live stage) refuses before G (the slices 3-4
/// review's finding 1). When B verifies this run's stage, G runs through
/// its real `verify` and refuses at the read-back, for no acceptance was
/// published. B itself, reading the stage's packets through the
/// invocation's evidence pair, refuses an invocation whose packets are not
/// retained, before it consumes anything.
#[test]
fn item8_b_then_g_qualify_a_stage_before_any_claim() {
    let world = World::new();
    let staged = staged_suffix();
    let operation = world.lab.intent().operation_id.clone();
    let asked = std::cell::Cell::new(0);
    let qualify = |c4: StagedC4<'_>| {
        staged
            .qualify(
                world.lab.operations(),
                world.lab.objects(),
                &operation,
                world.invocation(binding(s8_domain), |_, _| {}).unwrap(),
                successor_route(&world),
                control(&world),
                c4,
            )
            .map(drop)
    };
    let before = objects(world.lab.memory());
    let reason = || "the reason".to_owned();
    let rows = [
        (
            Outcome::Refused {
                code: Code::InvalidHistory,
                reason: reason(),
            },
            StatusCode::CONFLICT,
            "qualification_missing",
            "is refused (InvalidHistory): the reason",
        ),
        (
            Outcome::Pending {
                category: Category::Changed,
                reason: reason(),
            },
            StatusCode::CONFLICT,
            "qualification_missing",
            "is pending (Changed): the reason",
        ),
        (
            Outcome::Pending {
                category: Category::Unreadable,
                reason: reason(),
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_store_unavailable",
            "could not be read: the reason",
        ),
        (
            Outcome::Unsupported { reason: reason() },
            StatusCode::CONFLICT,
            "qualification_missing",
            "is unsupported: the reason",
        ),
    ];
    for (outcome, status, code, detail) in rows {
        let error = refused(qualify(&|_, intent, claim| {
            asked.set(asked.get() + 1);
            assert_eq!(
                (intent.operation_id.as_str(), claim),
                (operation.as_str(), &staged.claim)
            );
            Err(outcome.clone())
        }));
        assert_eq!((error.status, error.code), (status, code), "{detail}");
        assert!(
            error.message.contains(detail) && error.message.ends_with("nothing was claimed"),
            "{}",
            error.message
        );
    }
    assert_eq!(asked.get(), 4, "B is asked once per run");
    for (row, stage) in [
        (
            "another transfer's stage",
            suffix_live(&"e".repeat(32), "stage-1", 2),
        ),
        ("another attempt", suffix_live(&operation, "stage-2", 2)),
        ("another fence", suffix_live(&operation, "stage-1", 3)),
        (
            "no live stage",
            C4Stage::SeedPreflight {
                seed_intent: artifact(),
                seed_receipt: artifact(),
            },
        ),
    ] {
        let error = refused(qualify(&|_, _, _| {
            asked.set(asked.get() + 1);
            Ok(verified_c4(stage.clone()))
        }));
        assert_eq!(
            error.code, "qualification_missing",
            "{row}: {}",
            error.message
        );
        assert!(
            error.message.contains("B's C4 verified another stage")
                && !error.message.contains("packet G"),
            "{row}, before G: {}",
            error.message
        );
    }
    assert_eq!(asked.get(), 8);
    let error = refused(qualify(&|_, intent, _| {
        asked.set(asked.get() + 1);
        Ok(verified_c4(suffix_live(&intent.operation_id, "stage-1", 2)))
    }));
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error.message.contains("packet G") && error.message.contains("acceptance read-back"),
        "G runs after B: {}",
        error.message
    );
    assert_eq!(asked.get(), 9);
    // B reads the stage's packets through the invocation's evidence pair.
    let evidence = Arc::new(Memory::default());
    let read = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = read.clone();
    evidence.hook(Op::Get, "", move || {
        flag.store(true, std::sync::atomic::Ordering::SeqCst)
    });
    let invocation = world
        .invocation(binding(s8_domain), |_, connected| {
            let scope = connected.evidence.scope().clone();
            connected.evidence = StorePair::for_test(evidence.clone(), scope);
        })
        .unwrap();
    let error = refused(staged.qualify(
        world.lab.operations(),
        world.lab.objects(),
        &operation,
        invocation,
        successor_route(&world),
        control(&world),
        &|invocation, intent, claim| {
            verify_stage(world.lab.operations(), invocation, intent, claim)
        },
    ));
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error
            .message
            .contains("is pending (Changed): retained evidence is missing or changed"),
        "{}",
        error.message
    );
    assert!(
        read.load(std::sync::atomic::Ordering::SeqCst),
        "B read the evidence pair"
    );
    assert_eq!(
        objects(world.lab.memory()),
        before,
        "nothing consumed or claimed"
    );
}

/// Item 8 (the slices 3-4 review's finding 2): a qualified run claims
/// exactly the stage B's C4 verified, at its attempt and fence, never as
/// the work's own attempt. A stage whose fence is not the journal's next
/// refuses (`actuator_fence_stale`) before anything is claimed. Once it is
/// claimed, `run` binds the invocation to the held transfer, its T and the
/// grant (`claimed_shared`), then runs the production suffix (section 16),
/// which waits Pending for the successor with custody held: the journal
/// names the stage, the mark is its fence, and the slot stays reserved. A
/// stage once claimed never claims again. An invocation that is not the
/// held transfer's (another installation) is refused by that binding,
/// after its claim.
#[test]
fn item8_a_qualified_run_claims_exactly_its_verified_stage() {
    let world = World::over();
    let (ops, state) = (world.lab.operations(), world.lab.objects());
    let intent = world.lab.intent().clone();
    let id = intent.operation_id.clone();
    let authority = transfer::Authority::new(
        world.authority.clone(),
        "authority/",
        "https://target.example/container",
    );
    let runner = |attempt: &str, fence: u64| {
        QualifiedSuffixRunner::new(
            qualification::VerifiedSuffixQualification::for_test(measured()),
            transfer::StagedClaim {
                attempt: attempt.into(),
                fence,
            },
            world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
            successor_route(&world),
            intent.clone(),
            control(&world),
        )
    };
    let work = |runner: &QualifiedSuffixRunner| {
        transfer::suffix(ops, state, &authority, &intent, "worker-1", runner, NOW)
    };
    let next = ops.suffix_predecessor(&id).unwrap().fence() + 1;
    for stale in [next - 1, next + 1] {
        let before = objects(world.lab.memory());
        let error = work(&runner("stage-1", stale)).unwrap_err();
        assert_eq!(
            error.code, "actuator_fence_stale",
            "{stale}: {}",
            error.message
        );
        assert_eq!(
            objects(world.lab.memory()),
            before,
            "{stale}: nothing claimed"
        );
    }
    assert_eq!(
        work(&runner("stage-1", next)).unwrap(),
        Some(transfer::SuffixRun::Pending("suffix evidence pending")),
        "the claimed stage runs E5, which waits for the successor"
    );
    let journal = ops.journal(&id).unwrap();
    assert_eq!(
        (journal.attempt.as_deref(), journal.fence, journal.closed),
        (Some("stage-1"), next, false)
    );
    assert_eq!(ops.read_mark(&id).unwrap().0, next);
    assert!(
        matches!(
            state.read().unwrap().0.lifecycle(TENANT).map(|entry| &entry.slot),
            Some(super::super::Slot::Reserved { operation_id, .. }) if *operation_id == id
        ),
        "custody: the slot stays reserved"
    );
    let before = objects(world.lab.memory());
    let error = work(&runner("stage-1", next)).unwrap_err();
    assert_eq!(error.code, "actuator_fence_stale", "{}", error.message);
    assert_eq!(
        objects(world.lab.memory()),
        before,
        "a claimed stage never claims again"
    );
    // `run` binds the grant it was given to its invocation: an invocation
    // of another installation is refused after the claim, custody held.
    let foreign = QualifiedSuffixRunner::new(
        qualification::VerifiedSuffixQualification::for_test(measured()),
        transfer::StagedClaim {
            attempt: "stage-2".into(),
            fence: next + 1,
        },
        world
            .invocation(
                binding(|b| b["scope"]["installation_id"] = "other".into()),
                |_, _| {},
            )
            .unwrap(),
        successor_route(&world),
        intent.clone(),
        control(&world),
    );
    let error = work(&foreign).unwrap_err();
    assert_eq!(
        (
            error.code,
            error
                .message
                .contains("not the binding's installation, scope and lineage")
        ),
        ("invocation_binding_mismatch", true),
        "{}",
        error.message
    );
    let journal = ops.journal(&id).unwrap();
    assert_eq!(
        (journal.attempt.as_deref(), journal.fence, journal.closed),
        (Some("stage-2"), next + 1, false)
    );
}

/// Item 8 (ruling (b) on S3's B4 review F1, end to end): a cancellation
/// requested after a staged run was qualified, between its staging and its
/// claim, refuses the staged claim (`operation_cancelled`) before the mark
/// is raised. Nothing is written, and the attempt settling the transfer
/// keeps the grant it holds.
#[test]
fn item8_a_cancellation_after_qualification_claims_nothing() {
    let world = World::new();
    let (ops, state) = (world.lab.operations(), world.lab.objects());
    let intent = world.lab.intent().clone();
    let id = intent.operation_id.clone();
    let authority = transfer::Authority::new(
        world.authority.clone(),
        "authority/",
        "https://target.example/container",
    );
    let settler = world.lab.claim("settler").unwrap();
    let next = ops.suffix_predecessor(&id).unwrap().fence() + 1;
    let runner = QualifiedSuffixRunner::new(
        qualification::VerifiedSuffixQualification::for_test(measured()),
        transfer::StagedClaim {
            attempt: "stage-1".into(),
            fence: next,
        },
        world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
        successor_route(&world),
        intent.clone(),
        control(&world),
    );
    state
        .update(NOW, |snapshot| snapshot.request_cancel(TENANT, &id, NOW))
        .unwrap();
    let before = objects(world.lab.memory());
    let error =
        transfer::suffix(ops, state, &authority, &intent, "worker-1", &runner, NOW).unwrap_err();
    assert_eq!(error.code, "operation_cancelled", "{}", error.message);
    assert_eq!(
        objects(world.lab.memory()),
        before,
        "nothing claimed or written"
    );
    assert_eq!(
        ops.journal(&id).unwrap().fence,
        settler.fence_generation(),
        "the settler's grant holds"
    );
    assert_eq!(
        ops.read_mark(&id).unwrap().0,
        settler.fence_generation(),
        "the mark is unchanged"
    );
}

/// The landed fixture's control-state object.
const CONTROL_STATE: &str = "control/state.json";

/// Edits the landed fixture's control state in place, as stored.
fn edit_control(world: &World, edit: impl FnOnce(&mut Value)) {
    let memory = world.lab.memory();
    let mut control: Value = serde_json::from_slice(&memory.raw(CONTROL_STATE).unwrap()).unwrap();
    edit(&mut control);
    memory.set_raw(CONTROL_STATE, &serde_json::to_vec(&control).unwrap());
}

/// Routes the fixture's tenant: `record` (if any) is its directory record,
/// and the transfer's slot anchors the route whose digest is `anchored`
/// (the slot's `expected_route`), as a transfer of a routed tenant does.
fn route_tenant(world: &World, record: Option<&control_state::Route>, anchored: &str) {
    edit_control(world, |control| {
        control["directory"] = json!(record.into_iter().collect::<Vec<_>>());
        control["lifecycle"][0]["slot"]["expected_route"] = anchored.into();
    });
}

/// The transfer published `route` (CR-I8-2's "published"): it is the
/// tenant's directory record, and the slot's receipt names it.
fn publish(world: &World, route: &control_state::Route) {
    edit_control(world, |control| {
        let slot = &control["lifecycle"][0]["slot"];
        let receipt = json!({
            "operation_id": slot["operation_id"],
            "request_digest": slot["request_digest"],
            "generation": control["generation"].as_u64().unwrap() + 1,
            "route_digest": control_state::route_digest(route),
            "lineage": route.lineage,
            "epoch": route.epoch,
            "proof_digest": "b".repeat(64),
        });
        control["lifecycle"][0]["slot"]["receipt"] = receipt;
        control["directory"] = json!([route]);
    });
}

/// One staged run of the landed transfer with `route`, from its transfer
/// checks through B, which refuses when asked: `Ok(())` if the run reached
/// B, else its refusal. B is asked at most once, nothing is written, and
/// the attempt settling the transfer keeps its grant.
fn staged_run(world: &World, route: control_state::Route) -> Result<(), ApiError> {
    let settler = world.lab.claim("settler").unwrap();
    let operation = world.lab.intent().operation_id.clone();
    let invocation = world.invocation(binding(|_| {}), |_, _| {}).unwrap();
    let asked = std::cell::Cell::new(0);
    let before = objects(world.lab.memory());
    let error = refused(staged_suffix().qualify(
        world.lab.operations(),
        world.lab.objects(),
        &operation,
        invocation,
        route,
        control(world),
        &|_, _, _| {
            asked.set(asked.get() + 1);
            Err(Outcome::Unsupported {
                reason: "B was asked".into(),
            })
        },
    ));
    assert_eq!(objects(world.lab.memory()), before, "nothing written");
    assert_eq!(
        world.lab.operations().journal(&operation).unwrap().fence,
        settler.fence_generation(),
        "the settler's grant holds"
    );
    match asked.get() {
        0 => Err(error),
        1 => {
            assert!(error.message.contains("B was asked"), "{}", error.message);
            Ok(())
        }
        asked => panic!("B asked {asked} times"),
    }
}

/// A refusal of CR-I8-2's `check`, which names it and never a value.
fn route_refused(row: &str, result: Result<(), ApiError>, check: &str) {
    let error = result.expect_err(row);
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "invocation_binding_mismatch"),
        "{row}: {}",
        error.message
    );
    assert!(
        error.message.contains("CR-I8-2") && error.message.contains(check),
        "{row}: {}",
        error.message
    );
}

/// CR-I8-2 (addition 4): a staged run checks its successor route, frozen
/// for the invocation, after its transfer checks and before B's C4 for the
/// stage. Each field the checks derive (the binding's tenant and lineage,
/// T's landed epoch, the target's app and disposable-v1's binding
/// generation), each fixed field and each URL rule refuses 409
/// `invocation_binding_mismatch`, naming the check, with B never asked,
/// nothing written and the settler's grant held. The fixture's route
/// reaches B, and so does the same route again: nothing was written, so the
/// same file twice is idempotent.
#[test]
fn cr_i8_2_a_staged_run_checks_its_successor_route_before_b() {
    type Edit = fn(&mut control_state::Route);
    let rows: [(&str, Edit, &str); 21] = [
        (
            "another tenant",
            |r| r.tenant = "f".repeat(32),
            "check 1 (tenant)",
        ),
        (
            "a shared-pool route",
            |r| r.kind = control_state::Kind::SharedPool,
            "check 1 (kind)",
        ),
        (
            "a reader",
            |r| r.reader = Some("https://reader.example.azurecontainerapps.io".into()),
            "check 1 (reader)",
        ),
        (
            "reader routing",
            |r| r.read_routing = control_state::ReadRouting::Readers,
            "check 1 (read_routing)",
        ),
        (
            "an authority mode",
            |r| r.authority_mode = Some(control_state::AuthorityMode::Off),
            "check 1 (authority_mode)",
        ),
        (
            "the epoch before T's",
            |r| r.epoch = r.epoch.map(|epoch| epoch - 1),
            "check 1 (epoch)",
        ),
        (
            "the epoch after T's",
            |r| r.epoch = r.epoch.map(|epoch| epoch + 1),
            "check 1 (epoch)",
        ),
        ("no epoch", |r| r.epoch = None, "check 1 (epoch)"),
        (
            "another binding generation",
            |r| r.binding_generation = 1,
            "check 1 (binding_generation)",
        ),
        ("another lineage", |r| r.lineage += 1, "check 1 (lineage)"),
        ("no audience", |r| r.audience.clear(), "check 1 (audience)"),
        (
            "http",
            |r| r.writer = "http://writer.example.azurecontainerapps.io".into(),
            "check 2 (writer)",
        ),
        (
            "userinfo",
            |r| r.writer = "https://u@writer.example.azurecontainerapps.io".into(),
            "check 2 (writer)",
        ),
        (
            "a port",
            |r| r.writer = "https://writer.example.azurecontainerapps.io:443".into(),
            "check 2 (writer)",
        ),
        (
            "a path",
            |r| r.writer = "https://writer.example.azurecontainerapps.io/".into(),
            "check 2 (writer)",
        ),
        (
            "a query",
            |r| r.writer = "https://writer.example.azurecontainerapps.io?q".into(),
            "check 2 (writer)",
        ),
        (
            "a fragment",
            |r| r.writer = "https://writer.example.azurecontainerapps.io#f".into(),
            "check 2 (writer)",
        ),
        (
            "upper case",
            |r| r.writer = "https://Writer.example.azurecontainerapps.io".into(),
            "check 2 (writer)",
        ),
        (
            "not a DNS label",
            |r| r.writer = "https://writer.ex_ample.azurecontainerapps.io".into(),
            "check 2 (writer)",
        ),
        (
            "one domain label",
            |r| r.writer = "https://writer.io".into(),
            "check 2 (writer)",
        ),
        (
            "another app",
            |r| r.writer = "https://other.example.azurecontainerapps.io".into(),
            "check 2 (writer/app_resource_id)",
        ),
    ];
    for (row, edit, check) in rows {
        let world = World::new();
        let mut route = successor_route(&world);
        edit(&mut route);
        route_refused(row, staged_run(&world, route), check);
    }
    let world = World::new();
    let route = successor_route(&world);
    staged_run(&world, route.clone()).expect("the fixture's route reaches B");
    staged_run(&world, route).expect("and the same route again");
}

/// CR-I8-2 (addition 4, check 3): for a routed tenant, whose transfer's
/// slot anchors the predecessor's route, the successor keeps the
/// predecessor's audience and lineage, and the predecessor is the
/// directory's record for the tenant only if it is the slot's anchored
/// route. Each difference refuses before B, with nothing written.
#[test]
fn cr_i8_2_a_routed_tenant_checks_its_anchored_predecessor() {
    let predecessor = |world: &World| control_state::Route {
        writer: "https://writer.old.azurecontainerapps.io".into(),
        epoch: Some(world.lab.landed().epoch() - 1),
        ..successor_route(world)
    };
    let digest = |route: &control_state::Route| control_state::route_digest(route);
    let world = World::new();
    let record = predecessor(&world);
    route_tenant(&world, Some(&record), &digest(&record));
    staged_run(&world, successor_route(&world)).expect("the predecessor's audience and lineage");
    type Row = (
        &'static str,
        fn(&mut control_state::Route),
        bool,
        bool,
        &'static str,
    );
    // (row, predecessor edit, anchored at the record, in the directory, check)
    let rows: [Row; 4] = [
        (
            "another audience",
            |r| r.audience = "vlite-predecessor".into(),
            true,
            true,
            "check 3 (audience)",
        ),
        (
            "another lineage",
            |r| r.lineage += 1,
            true,
            true,
            "check 3 (lineage)",
        ),
        (
            "an anchor of another route",
            |_| {},
            false,
            true,
            "check 3 (expected_route): the predecessor is not the slot's anchored route",
        ),
        (
            "an anchored route not in the directory",
            |_| {},
            true,
            false,
            "check 3 (expected_route): the slot's anchored route is not in the directory",
        ),
    ];
    for (row, edit, anchored, listed, check) in rows {
        let world = World::new();
        let mut record = predecessor(&world);
        edit(&mut record);
        let anchor = if anchored {
            digest(&record)
        } else {
            digest(&successor_route(&world))
        };
        route_tenant(&world, listed.then_some(&record), &anchor);
        route_refused(row, staged_run(&world, successor_route(&world)), check);
    }
}

/// CR-I8-2: once the transfer published its successor route (the slot's
/// receipt), the predecessor's record is gone and the published route is
/// the tenant's record. A retry with the same route reaches B, for a
/// bootstrap and for a routed tenant alike. A retry with another route,
/// even one that passes checks 1 and 2, refuses before B (check 3,
/// published), with nothing written: it can never publish.
#[test]
fn cr_i8_2_a_published_route_admits_only_itself() {
    let other = |world: &World| control_state::Route {
        writer: "https://writer.other.azurecontainerapps.io".into(),
        ..successor_route(world)
    };
    for routed in [false, true] {
        let world = World::new();
        if routed {
            let predecessor = control_state::Route {
                epoch: Some(world.lab.landed().epoch() - 1),
                ..other(&world)
            };
            route_tenant(
                &world,
                Some(&predecessor),
                &control_state::route_digest(&predecessor),
            );
        }
        publish(&world, &successor_route(&world));
        staged_run(&world, successor_route(&world))
            .unwrap_or_else(|error| panic!("{routed}: the same route: {}", error.message));
        route_refused(
            &format!("{routed}: another route"),
            staged_run(&world, other(&world)),
            "check 3 (published)",
        );
    }
}

/// R-AUDIT-F5 (decision 23(d)): a staged run marks its invocation, before
/// B and G, with its transfer's `route_receipt_digest` exactly when the
/// slot was reserved with no predecessor (the bootstrap of a tenant never
/// activated). The mark follows the original reservation, so a bootstrap
/// whose route was since published keeps it, and a routed transfer's run,
/// published or not, carries none. The landed fixture's digest is `a`*64.
#[test]
fn r_audit_f5_a_staged_bootstrap_carries_its_route_receipt_digest_to_g() {
    let bootstrap = Some("a".repeat(64));
    for (row, routed, published, expected) in [
        ("a bootstrap", false, false, bootstrap.clone()),
        ("a published bootstrap", false, true, bootstrap),
        ("a routed transfer", true, false, None),
        ("a published routed transfer", true, true, None),
    ] {
        let world = World::new();
        if routed {
            let predecessor = control_state::Route {
                writer: "https://writer.old.azurecontainerapps.io".into(),
                epoch: Some(world.lab.landed().epoch() - 1),
                ..successor_route(&world)
            };
            route_tenant(
                &world,
                Some(&predecessor),
                &control_state::route_digest(&predecessor),
            );
        }
        if published {
            publish(&world, &successor_route(&world));
        }
        let seen = std::cell::RefCell::new(Vec::new());
        let error = refused(staged_suffix().qualify(
            world.lab.operations(),
            world.lab.objects(),
            &world.lab.intent().operation_id.clone(),
            world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
            successor_route(&world),
            control(&world),
            &|invocation, _, _| {
                seen.borrow_mut()
                    .push(invocation.not_activated_route_receipt().map(str::to_owned));
                Err(Outcome::Unsupported {
                    reason: "B was asked".into(),
                })
            },
        ));
        assert!(
            error.message.contains("B was asked"),
            "{row}: {}",
            error.message
        );
        assert_eq!(seen.into_inner(), vec![expected], "{row}");
    }
}

/// CR-I8-2: `run` checks the frozen route again once its stage is claimed,
/// against the claimed T and the control state read then. A runner whose
/// route fails a check, or whose route another run of the transfer
/// published over after it was qualified, refuses after the claim with the
/// route's refusal: custody is held, for the journal names the claimed
/// stage at its fence, unclosed, and the slot stays the transfer's.
#[test]
fn cr_i8_2_a_claimed_run_checks_its_route_again() {
    let world = World::new();
    let (ops, state) = (world.lab.operations(), world.lab.objects());
    let intent = world.lab.intent().clone();
    let id = intent.operation_id.clone();
    let authority = transfer::Authority::new(
        world.authority.clone(),
        "authority/",
        "https://target.example/container",
    );
    let runner = |attempt: &str, fence: u64, route: control_state::Route| {
        QualifiedSuffixRunner::new(
            qualification::VerifiedSuffixQualification::for_test(measured()),
            transfer::StagedClaim {
                attempt: attempt.into(),
                fence,
            },
            world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
            route,
            intent.clone(),
            control(&world),
        )
    };
    let work = |runner: &QualifiedSuffixRunner| {
        transfer::suffix(ops, state, &authority, &intent, "worker-1", runner, NOW).unwrap_err()
    };
    let held = |stage: &str, fence: u64| {
        let journal = ops.journal(&id).unwrap();
        assert_eq!(
            (journal.attempt.as_deref(), journal.fence, journal.closed),
            (Some(stage), fence, false),
            "{stage}: the claimed stage holds"
        );
        assert!(
            matches!(
                state.read().unwrap().0.lifecycle(TENANT).map(|entry| &entry.slot),
                Some(super::super::Slot::Reserved { operation_id, .. }) if *operation_id == id
            ),
            "{stage}: the slot stays reserved"
        );
    };
    let next = ops.suffix_predecessor(&id).unwrap().fence() + 1;
    let mut late = successor_route(&world);
    late.epoch = late.epoch.map(|epoch| epoch + 1);
    let error = work(&runner("stage-1", next, late));
    route_refused("a route at another epoch", Err(error), "check 1 (epoch)");
    held("stage-1", next);
    let qualified = runner("stage-2", next + 1, successor_route(&world));
    publish(
        &world,
        &control_state::Route {
            writer: "https://writer.other.azurecontainerapps.io".into(),
            ..successor_route(&world)
        },
    );
    let error = work(&qualified);
    route_refused("another route published", Err(error), "check 3 (published)");
    held("stage-2", next + 1);
}

/// G's measurement in lane I's composition tests: the capacity file's
/// profile ID and raw SHA-256.
fn measured() -> image_quarantine::MeasurementProfile {
    image_quarantine::MeasurementProfile {
        measurement_profile_id: "measured-s8".into(),
        capacity_profile_digest: "c".repeat(64),
    }
}

/// Item 8 (D1, section 16): lane I's identity context binds the
/// reservation T ran under, G's verified measurement, and the digest of the
/// successor's expected startup context: the disposable-v1 profile, T's
/// installation, scope and lineage, the target's authority prefix, and the
/// capacity file G verified. Another capacity digest is another context.
/// T must be this transfer's.
#[test]
fn item8_the_identity_context_is_ts_reservation_and_gs_measurement() {
    let world = World::new();
    let ops = world.lab.operations();
    let (intent, landed) = (world.lab.intent(), world.lab.landed());
    let Payload::Transfer { target, .. } = &intent.payload else {
        unreachable!("a transfer")
    };
    let reservation = resolve_suffix_reservation(
        transfer::journal(ops),
        landed.phase_two_id(),
        target,
        landed.receipt(),
    )
    .unwrap();
    let qualification = qualification::VerifiedSuffixQualification::for_test(measured());
    let context = ops
        .suffix_context(intent, landed, &reservation, &qualification)
        .unwrap();
    assert_eq!(context.reservation_id, reservation.reservation_id());
    assert_eq!(context.reservation_generation, reservation.generation());
    assert_eq!(context.measurement_profile, "measured-s8");
    let record = landed.record();
    let expected = image_quarantine::Context {
        writer_profile: "disposable-v1".into(),
        incarnation: record.installation_id.clone(),
        scope: record.scope_id.clone(),
        lineage: record.lineage.clone(),
        store_prefix: target.authority_prefix.clone(),
        measurement: Some(measured()),
    };
    assert_eq!(
        suffix_context::startup_context(intent, landed, &qualification).unwrap(),
        expected
    );
    assert_eq!(
        context.context_digest,
        sha_hex(&serde_json::to_vec(&expected).unwrap())
    );
    let other = qualification::VerifiedSuffixQualification::for_test(
        image_quarantine::MeasurementProfile {
            capacity_profile_digest: "d".repeat(64),
            ..measured()
        },
    );
    assert_ne!(
        ops.suffix_context(intent, landed, &reservation, &other)
            .unwrap()
            .context_digest,
        context.context_digest
    );
    // T must be this transfer's: another operation, another L, or another
    // installation, scope or lineage refuses.
    type Edit = fn(&mut Intent);
    let edits: [(&str, Edit); 5] = [
        ("operation", |intent| intent.operation_id = "f".repeat(32)),
        ("L", |intent| {
            if let Payload::Transfer { target, .. } = &mut intent.payload {
                let current: u64 = String::from(target.lifecycle_generation).parse().unwrap();
                target.lifecycle_generation = (current + 1).into();
            }
        }),
        ("installation", |intent| {
            if let Payload::Transfer { target, .. } = &mut intent.payload {
                target.installation_id = "another-installation".into();
            }
        }),
        ("scope", |intent| {
            if let Payload::Transfer { target, .. } = &mut intent.payload {
                target.scope_id = "another-scope".into();
            }
        }),
        ("lineage", |intent| {
            if let Payload::Transfer { target, .. } = &mut intent.payload {
                target.lineage = "fedcba9876543210".into();
            }
        }),
    ];
    for (what, edit) in edits {
        let mut other = intent.clone();
        edit(&mut other);
        let refused = ops
            .suffix_context(&other, landed, &reservation, &qualification)
            .err()
            .expect(what);
        assert_eq!(
            (refused.status.as_u16(), refused.code),
            (409, "operation_state_invalid"),
            "{what}"
        );
    }
}

/// The guard beside the authority pair's record, as stored.
fn guard(world: &World) -> Value {
    let name = format!("authority/{}", super::super::guard::OBJECT);
    serde_json::from_slice(&world.authority.get(&name, 1 << 20).unwrap().bytes).unwrap()
}

/// The landed fixture's control state, as stored.
fn stored_control(world: &World) -> Value {
    serde_json::from_slice(&world.lab.memory().raw(CONTROL_STATE).unwrap()).unwrap()
}

/// Item 8 (D2, section 16): a qualified run installs its resource fences,
/// the guard's and the control state's suffix owner (the grant's), before
/// E5's driver dispatches anything. E5 then binds T and hands the guard
/// over, and with no successor started stops Pending at the startup port.
/// Custody holds: the slot stays reserved, the guard is not released and
/// nothing is sealed. The next stage takes both fences over.
#[test]
fn item8_a_qualified_run_fences_its_resources_then_drives_e5() {
    let world = World::over();
    let (ops, state) = (world.lab.operations(), world.lab.objects());
    let intent = world.lab.intent().clone();
    let id = intent.operation_id.clone();
    let authority = transfer::Authority::new(
        world.authority.clone(),
        "authority/",
        "https://target.example/container",
    );
    let run = |attempt: &str, fence: u64| {
        let runner = QualifiedSuffixRunner::new(
            qualification::VerifiedSuffixQualification::for_test(measured()),
            transfer::StagedClaim {
                attempt: attempt.into(),
                fence,
            },
            world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
            successor_route(&world),
            intent.clone(),
            control(&world),
        );
        transfer::suffix(ops, state, &authority, &intent, "worker-1", &runner, NOW)
    };
    let generation = state
        .read()
        .unwrap()
        .0
        .lifecycle(TENANT)
        .unwrap()
        .generation;
    let owner = |attempt: &str, fence: u64| {
        json!({
            "operation_id": id,
            "lifecycle_generation": generation,
            "attempt": attempt,
            "fence": fence,
        })
    };
    let next = ops.suffix_predecessor(&id).unwrap().fence() + 1;
    for (stage, fence) in [("stage-1", next), ("stage-2", next + 1)] {
        assert_eq!(
            run(stage, fence).unwrap(),
            Some(transfer::SuffixRun::Pending("suffix evidence pending")),
            "{stage}: E5 waits for the successor"
        );
        let guard = guard(&world);
        assert_eq!(
            (&guard["state"], &guard["suffix_owner"]),
            (&json!("write_enabled"), &owner(stage, fence)),
            "{stage}: the guard is handed over under the grant's fence"
        );
        assert_eq!(
            stored_control(&world)["suffix_fences"],
            json!([{"tenant": TENANT, "owner": owner(stage, fence)}]),
            "{stage}: the control state's suffix fence is the grant's"
        );
        let events: Vec<_> = ops
            .read_suffix_events(&id)
            .unwrap()
            .events
            .into_iter()
            .filter(|payload| payload.event.identity().attempt == stage)
            .map(|payload| match payload.event {
                contract::SuffixEvent::LandedBound { .. } => "LandedBound",
                contract::SuffixEvent::HandoffConfirmed { .. } => "HandoffConfirmed",
                _ => "another event",
            })
            .collect();
        assert_eq!(events, ["LandedBound", "HandoffConfirmed"], "{stage}");
        assert!(
            matches!(
                state.read().unwrap().0.lifecycle(TENANT).map(|entry| &entry.slot),
                Some(super::super::Slot::Reserved { operation_id, .. }) if *operation_id == id
            ),
            "{stage}: custody: the slot stays reserved"
        );
        assert!(ops.terminal(&id).unwrap().is_none(), "{stage}: no terminal");
    }
}

/// Item 8 (D2, section 16): a suffix whose cancellation was requested
/// installs no fence (the control state refuses a cancelled slot's) and E5
/// only settles: the run is Pending, and the guard and the control state
/// are as they were.
#[test]
fn item8_a_cancelled_suffix_installs_no_fence_and_only_settles() {
    let world = World::over();
    let (ops, state) = (world.lab.operations(), world.lab.objects());
    let intent = world.lab.intent().clone();
    let id = intent.operation_id.clone();
    state
        .update(NOW, |snapshot| snapshot.request_cancel(TENANT, &id, NOW))
        .unwrap();
    let owned = Arc::new(world.lab.claim("settler").unwrap());
    assert!(owned.cancellation_requested());
    let landed = Arc::new(transfer::landed(ops, &intent).unwrap().unwrap());
    let runner = QualifiedSuffixRunner::new(
        qualification::VerifiedSuffixQualification::for_test(measured()),
        transfer::StagedClaim {
            attempt: "stage-1".into(),
            fence: owned.fence_generation(),
        },
        world.invocation(binding(|_| {}), |_, _| {}).unwrap(),
        successor_route(&world),
        intent.clone(),
        control(&world),
    );
    let (guard_before, control_before) = (guard(&world), stored_control(&world));
    assert_eq!(
        transfer::SuffixRunner::run(&runner, ops, &owned, &landed).unwrap(),
        SuffixResult::Pending(SuffixPending {
            reason: "suffix evidence pending"
        })
    );
    assert_eq!(guard(&world), guard_before, "no guard fence");
    assert_eq!(
        stored_control(&world),
        control_before,
        "no control-state fence"
    );
}

/// Item 8 (D2, section 16): `production::run` needs the successor's
/// startup context its identity binds (by digest), carrying G's verified
/// measurement. Otherwise it refuses 409 `operation_state_invalid` before
/// any port is built: nothing is fenced or written.
#[test]
fn item8_the_production_run_needs_the_startup_context_its_identity_binds() {
    let world = World::over();
    let claimed = world.claimed(binding(|_| {}), |_| {}).unwrap();
    let ops = world.lab.operations();
    let held = claimed.held();
    let (intent, landed) = (held.intent(), held.landed());
    let Payload::Transfer { target, .. } = &intent.payload else {
        unreachable!("a transfer")
    };
    let reservation = resolve_suffix_reservation(
        transfer::journal(ops),
        landed.phase_two_id(),
        target,
        landed.receipt(),
    )
    .unwrap();
    let qualification = qualification::VerifiedSuffixQualification::for_test(measured());
    let context = ops
        .suffix_context(intent, landed, &reservation, &qualification)
        .unwrap();
    let startup = suffix_context::startup_context(intent, landed, &qualification).unwrap();
    let other = image_quarantine::MeasurementProfile {
        capacity_profile_digest: "d".repeat(64),
        ..measured()
    };
    // S3's review L1: the identity's measurement profile, which V's custody
    // compares with the successor's, must be G's.
    let other_profile = IdentityContext {
        reservation_id: context.reservation_id.clone(),
        reservation_generation: context.reservation_generation,
        context_digest: context.context_digest.clone(),
        measurement_profile: format!("{}-other", context.measurement_profile),
    };
    let rows = [
        (
            "another startup context",
            &context,
            image_quarantine::Context {
                store_prefix: "other/".into(),
                ..startup.clone()
            },
            measured(),
        ),
        ("another measurement", &context, startup.clone(), other),
        (
            "another measurement profile in the identity",
            &other_profile,
            startup,
            measured(),
        ),
    ];
    for (what, context, startup, measurement) in rows {
        let before = (
            objects(world.lab.memory()),
            guard(&world),
            stored_control(&world),
        );
        let error = production::run(
            ops,
            &claimed,
            context,
            &startup,
            &qualification::VerifiedSuffixQualification::for_test(measurement),
            &successor_route(&world),
        )
        .expect_err(what);
        assert_eq!(
            (error.status.as_u16(), error.code),
            (409, "operation_state_invalid"),
            "{what}: {}",
            error.message
        );
        assert_eq!(
            (
                objects(world.lab.memory()),
                guard(&world),
                stored_control(&world)
            ),
            before,
            "{what}: nothing written"
        );
    }
}

/// Item 8 (S3's review L5): every refusal of the seed's ABSENT
/// authorization keeps custody (K's Pending), and its category tells a
/// definitive refusal (`Invalid`, which E5 logs at warn) from a changed
/// authorization (`Changed`) and one that cannot be read now
/// (`Unreadable`).
#[test]
fn item8_b_refusals_are_pending_in_their_own_category() {
    use super::b1::{AuthorizationError as E, Code, Pending, Support};
    use crate::server::failover::operations::phase_two::lifecycle::suffix::driver::PortError;
    let cases = [
        (E::Refused(Code::Approval), "Invalid"),
        (E::Refused(Code::Store), "Invalid"),
        (E::Unsupported(Support::TenantProvenance), "Invalid"),
        (E::Pending(Pending::Changed), "Changed"),
        (E::Pending(Pending::Readback), "Unreadable"),
        (E::Pending(Pending::Unreadable), "Unreadable"),
    ];
    for (error, category) in cases {
        let case = format!("{error:?}");
        let PortError::Pending(reason) = super::authorization_pending(error) else {
            panic!("{case}: custody is kept")
        };
        assert_eq!(reason.category, category, "{case}");
    }
}

/// P5's mode plumbing (decision 41 section 1): an invocation is at
/// `work`'s call point (mode (b) only), with no retained capacity file,
/// until d9-accept's assembler sets publication with the candidate's
/// retained file. The compiled W1b parses, and its locators name the
/// evidence objects the live readers read.
#[test]
fn p5_an_invocation_is_at_works_call_point_until_publication() {
    use super::super::d9_readers::capacity::CallPoint;
    let invocation = World::new().invoked(binding(|_| {})).unwrap();
    assert_eq!(invocation.call_point(), CallPoint::Work);
    assert_eq!(invocation.retained_capacity(), None);
    let invocation = invocation.at_publication(artifact());
    assert_eq!(invocation.call_point(), CallPoint::Publication);
    assert_eq!(invocation.retained_capacity(), Some(&artifact()));
    let policy = super::acceptor_policy().unwrap();
    assert_eq!(
        (
            policy.locators.request_prefix.as_str(),
            policy.locators.image_receipt.as_str(),
        ),
        ("requests/v1/", "receipts/v1/image.json")
    );
}

/// P5 (decision 41 W2): G's evidence reader has `artifact()`'s checks at
/// the caller's bound. A raw job log of 1 MiB + 1, `text/plain`, reads at
/// the log's 64 MiB, which G's `artifact()` and a 1 MiB read refuse before
/// any read. No read is above the log's bound, and at G's 1 MiB the reader
/// is `artifact()`. The reads go through P5's owner fixture.
#[test]
fn p5_g_reads_evidence_within_the_callers_bound() {
    const MIB: u64 = 1024 * 1024;
    let world = World::new();
    let invocation = world.invoked(binding(|_| {})).unwrap();
    let log = vec![b'x'; MIB as usize + 1];
    let reference = world.retain(&log, "text/plain");
    assert_eq!(invocation.read_evidence(&reference, 64 * MIB).unwrap(), log);
    const ADDRESS: &str = "reference is not a bounded content address";
    const ABOVE: &str = "is read above the raw job log's bound";
    for (what, read, expected) in [
        ("G's artifact()", invocation.artifact(&reference), ADDRESS),
        (
            "a 1 MiB read",
            invocation.read_evidence(&reference, MIB),
            ADDRESS,
        ),
        (
            "a read above the log's bound",
            invocation.read_evidence(&reference, 64 * MIB + 1),
            ABOVE,
        ),
    ] {
        let error = refused(read);
        assert_eq!(error.code, "qualification_missing", "{what}");
        assert!(
            error.message.contains(expected),
            "{what}: {}",
            error.message
        );
    }
    let json = world.retain(br#"{"retained":true}"#, "application/json");
    assert_eq!(
        invocation.read_evidence(&json, MIB).unwrap(),
        invocation.artifact(&json).unwrap()
    );
}

/// P5's `authorize` fixture: an invocation whose binding is in the S8
/// domain (`s8_domain`), so G's binding checks pass and its resource group
/// is the compiled W1b's; an approved copy of that W1b naming the binding's
/// run actor, as P1's own fixture builds it; G's candidate under the
/// invocation's binding, retaining that copy and the compiled W1a; and
/// drv's acceptor.
fn authorized(
    world: &World,
) -> (
    TrustedInvocation,
    Vec<u8>,
    D9Candidate,
    AuthenticatedAcceptor,
) {
    let invocation = world.invoked(binding(s8_domain)).unwrap();
    let binding = invocation.binding().clone();
    assert_eq!(
        binding.resource_group_id,
        super::acceptor_policy().unwrap().resource_group_id
    );
    let mut policy: Value = serde_json::from_slice(super::ACCEPTOR_POLICY).unwrap();
    policy["status"] = json!("approved");
    policy["run_actor"]["directory_id"] = json!(binding.principals.run.directory_id);
    policy["run_actor"]["object_id_sha256"] = json!(sha_hex(
        binding
            .principals
            .run
            .object_id
            .to_ascii_lowercase()
            .as_bytes()
    ));
    let approved = serde_json::to_vec(&policy).unwrap();
    let mut candidate = candidate();
    candidate.binding = binding.clone();
    candidate.acceptor_policy = world.retain(&approved, "application/json");
    candidate.c4.producer_policy_approval =
        world.retain(super::PRODUCER_POLICY, "application/json");
    let acceptor = AuthenticatedAcceptor {
        principal: binding.principals.drv.principal.clone(),
        authentication_kind: "entra-managed-identity".into(),
    };
    (invocation, approved, candidate, acceptor)
}

/// P5, G's `authorize` (decision 41 section 1.5), under approved compiled
/// policies. P1's `authorize` passes only for the candidate's retained
/// copies of both, each read through `artifact()` from its own field: a
/// policy retained at the other's reference, or not retained, refuses, and
/// an unretained one is named by its field. W5's controls are read on every
/// call: a campaign-ended or a revocation marker refuses, and once it is
/// gone the next call passes.
#[test]
fn p5_authorize_checks_both_retained_policies_and_w5s_markers() {
    let world = World::new();
    let (invocation, approved, candidate, acceptor) = authorized(&world);
    let authorize = |candidate: &D9Candidate| {
        invocation.authorize_under(&approved, super::PRODUCER_POLICY, candidate, &acceptor)
    };
    authorize(&candidate).unwrap();
    let refusal = |candidate: &D9Candidate, expected: &str| {
        let error = refused(authorize(candidate));
        assert_eq!(error.code, "qualification_missing", "{expected}");
        assert!(
            error.message.contains(expected),
            "{expected}: {}",
            error.message
        );
    };
    let mut swapped = candidate.clone();
    swapped.acceptor_policy = candidate.c4.producer_policy_approval.clone();
    refusal(
        &swapped,
        "retained acceptor policy differs from compiled bytes",
    );
    let mut swapped = candidate.clone();
    swapped.c4.producer_policy_approval = candidate.acceptor_policy.clone();
    refusal(
        &swapped,
        "retained producer policy differs from compiled bytes",
    );
    let mut unretained = candidate.clone();
    unretained.acceptor_policy = artifact();
    refusal(
        &unretained,
        "could not be read: NotFound (the candidate's acceptor_policy)",
    );
    let mut unretained = candidate.clone();
    unretained.c4.producer_policy_approval = artifact();
    refusal(
        &unretained,
        "could not be read: NotFound (the candidate's c4.producer_policy_approval)",
    );
    let binding = invocation.binding();
    for (marker, expected) in [
        (
            format!("{EVIDENCE_PREFIX}control/v1/campaign-ended.json"),
            "campaign ended",
        ),
        (
            super::super::d9_readers::provenance::revocation_marker(EVIDENCE_PREFIX, binding)
                .unwrap(),
            "acceptance revoked",
        ),
    ] {
        world
            .evidence
            .put(&marker, b"{}", crate::server::cloud_backup::Cond::Create)
            .unwrap();
        refusal(&candidate, expected);
        world.evidence.delete(&marker).unwrap();
        authorize(&candidate).unwrap();
    }
}

/// Whether this binary's compiled W1b is approved: the tests that read it
/// through the production trait expect what each status refuses, as
/// `live_s3`'s `p5_s3_prerequisite_reads_the_compiled_acceptor_policy` does.
fn compiled_w1b_approved() -> bool {
    super::acceptor_policy().unwrap().status == PolicyStatus::Approved
}

/// P5: G's `authorize`, through the production trait, is under this
/// binary's compiled W1a and W1b, never a candidate's own copy. The
/// fixture's candidate passes under the approved copy it retained, which is
/// rewritten for its actor. The trait still refuses it: at the draft check,
/// before any other, while the compiled W1b is a draft; and once it is
/// approved, because that copy is not the compiled bytes. So a trait that
/// authorized under the retained copy fails here under either status. An
/// explicit draft refuses before any other check, whatever the compiled
/// status.
#[test]
fn p5_authorize_is_under_the_compiled_draft_policy() {
    let world = World::new();
    let (invocation, approved, candidate, acceptor) = authorized(&world);
    invocation
        .authorize_under(&approved, super::PRODUCER_POLICY, &candidate, &acceptor)
        .expect("the candidate passes under the approved copy it retained");
    let error = refused(LiveBindings::authorize(&invocation, &candidate, &acceptor));
    assert_eq!(error.code, "qualification_missing");
    let expected = if compiled_w1b_approved() {
        "retained acceptor policy differs from compiled bytes"
    } else {
        "acceptor policy is a draft"
    };
    assert!(error.message.contains(expected), "{}", error.message);

    let mut policy: Value = serde_json::from_slice(&approved).unwrap();
    policy["status"] = json!("draft");
    let draft = serde_json::to_vec(&policy).unwrap();
    let mut drafted = candidate;
    drafted.acceptor_policy = world.retain(&draft, "application/json");
    let error =
        refused(invocation.authorize_under(&draft, super::PRODUCER_POLICY, &drafted, &acceptor));
    assert_eq!(error.code, "qualification_missing");
    assert!(
        error.message.contains("acceptor policy is a draft"),
        "{}",
        error.message
    );
}

/// P5: d9-accept's production connection (`DrvConnected`).
/// - It reads its three target files and connects each store from those
///   bytes: the control target's, which holds the operation records, then
///   the authority, its archive and the evidence store. It takes no binding
///   or C4 file.
/// - Its evidence pair is the evidence store under the target's prefix, and
///   its claims are read for the control target.
/// - Its invocation checks the candidate's binding against the live
///   product half, holds the C4 pair it was given, and is at G's
///   publication call point over the candidate's capacity file, over the
///   operation records B verifies the pair against. B's refusal of the
///   pair is a staged run's (`c4_refused`).
/// - A target file it cannot read refuses before any connection.
#[test]
fn p5_d9_connects_from_its_target_files_and_assembles_at_publication() {
    let live = Live::new();
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let files = DrvFiles {
        control_target: file("control.json", CONTROL_TARGET),
        control_key: None,
        object: "state.json".into(),
        authority_target: file("authority.json", AUTHORITY_TARGET),
        authority_key: None,
        evidence_target: file("evidence.json", EVIDENCE_TARGET),
        evidence_key: None,
    };
    let control: Arc<dyn ObjectStore> = live.ops.store.clone();
    let connected_to = std::cell::RefCell::new(Vec::new());
    let connector = |target: &Target, key: Option<Vec<u8>>| {
        assert!(key.is_none());
        let store: Arc<dyn ObjectStore> = match (
            target.container.as_str(),
            target.coordination_container.as_deref(),
        ) {
            ("s8-control-data", Some("s8-control")) => control.clone(),
            ("s8-data", Some("s8-authority")) => live.authority.clone(),
            ("s8-data", None) => live.archive.clone(),
            ("s8-evidence", None) => live.evidence.clone(),
            other => panic!("another target: {other:?}"),
        };
        connected_to.borrow_mut().push(target.container.clone());
        Ok(store)
    };
    let claims = || ManagedIdentityClaims {
        directory_id: "00000000-0000-0000-0000-0000000000d1".into(),
        object_id: "00000000-0000-0000-0000-0000000000d2".into(),
        client_id: "00000000-0000-0000-0000-0000000000c1".into(),
    };
    let connected = DrvConnected::connect_with(
        &files,
        &connector,
        Box::new(move |target: &Target| {
            assert_eq!(target.coordination_container.as_deref(), Some("s8-control"));
            Ok(claims())
        }),
        Arc::new(|| Ok(NOW)),
    )
    .unwrap();
    assert_eq!(
        *connected_to.borrow(),
        ["s8-control-data", "s8-data", "s8-data", "s8-evidence"]
    );
    let (evidence, prefix) = connected.evidence();
    assert!(std::ptr::addr_eq(evidence, live.evidence.as_ref()));
    assert_eq!(prefix, "c4/");
    assert_eq!(connected.claims().unwrap(), claims());

    let binding = live.binding();
    let c4 = c4();
    let capacity = artifact();
    let assembled = connected
        .invocation(&binding, c4.foundation(), c4.live(), &capacity)
        .unwrap();
    let invocation = &assembled.invocation;
    assert_eq!(invocation.binding(), &binding);
    assert_eq!(invocation.c4(), &c4);
    assert_eq!(invocation.call_point(), CallPoint::Publication);
    assert_eq!(invocation.retained_capacity(), Some(&capacity));
    assert_eq!(invocation.now_unix_ms().unwrap(), NOW);
    assert!(Arc::ptr_eq(
        &assembled.ops.store,
        invocation.operations().store()
    ));
    assert!(Arc::ptr_eq(&assembled.ops.store, &control));
    assert_eq!(
        invocation.operations().scope().prefix,
        format!("{OPERATIONS}/")
    );
    let boxed = connected
        .assemble(&binding, c4.foundation(), c4.live(), &capacity)
        .unwrap();
    assert_eq!(boxed.live().trusted_binding().unwrap(), binding);
    let error = boxed.verify_seed_preflight().unwrap_err();
    assert!(
        error
            .message
            .starts_with("DD-009 E7 lane I: B's C4 for this stage "),
        "{}",
        error.message
    );

    let mut other = binding.clone();
    other.scope.lineage = "f".repeat(16);
    let error = refused(connected.invocation(&other, c4.foundation(), c4.live(), &capacity));
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "invocation_binding_mismatch",
            "DD-009 E7 amendment 3: the candidate binding's product half is not the live one"
        )
    );

    connected_to.borrow_mut().clear();
    let unreadable = DrvFiles {
        evidence_target: dir.path().join("absent.json"),
        ..files
    };
    let error = refused(DrvConnected::connect_with(
        &unreadable,
        &connector,
        Box::new(|_: &Target| -> Result<ManagedIdentityClaims, ApiError> { panic!("claims read") }),
        Arc::new(|| Ok(NOW)),
    ));
    assert_eq!(error.code, "invalid_target");
    assert!(
        error
            .message
            .contains("the evidence target file could not be read"),
        "{}",
        error.message
    );
    assert!(connected_to.borrow().is_empty());
}

/// Decision 41 section 1.6 (P5): G's `verify_prerequisite` of `s2-c` reads
/// S2's live member fact (`live_s2::s2c_live_fact`) first, then P4's check
/// of the retained evidence, which every kind gets. In mode (b), `s2-c`
/// refuses unless the claimed successor is a disposable-v1 writer of the
/// admitted file running the binding's executable. A successor that is,
/// and mode (a), which has no live fact, reach P4's check. `s3-b2` and
/// `cr-s4-1` read no live fact. The world is S2's owner fixture
/// (`live_s2::tests::S2`).
///
/// P4's refusal is the compiled W1b's. A draft refuses at its status. An
/// approved one refuses evidence that names a semantic digest, before it
/// reads anything, so each prerequisite here names one, and every path that
/// reaches P4 refuses in P4's own words under either status.
///
/// The order shows in which refusal wins, under either status. P4 refuses
/// each prerequisite here by itself, so `s2-c` refusing with S2's fact means
/// the fact was read first. The successor that passes the fact then
/// reaches P4's refusal.
#[test]
fn p5_s2c_reads_s2s_live_fact_then_p4s_check() {
    use super::live_s2::tests::{CLAIMED, OTHER, S2, bound};
    const FACT: &str = "s2-c: the claimed successor is not a disposable-v1 writer of the admitted file and the binding's binary";
    let p4 = if compiled_w1b_approved() {
        "D9 prerequisite evidence carries a semantic digest nothing verifies"
    } else {
        "D9 prerequisite acceptor policy is not approved"
    };
    let mut candidate = candidate();
    for prerequisite in &mut candidate.prerequisites {
        prerequisite.evidence.semantic_digest = Some(qualification::SemanticDigest {
            protocol: prerequisite.protocol.clone(),
            value: "5".repeat(64),
        });
    }
    let [s2c, s3b2, crs41] = &candidate.prerequisites;
    assert_eq!(
        [s2c.kind, s3b2.kind, crs41.kind],
        [
            qualification::PrerequisiteKind::S2C,
            qualification::PrerequisiteKind::S3B2,
            qualification::PrerequisiteKind::CrS41,
        ]
    );
    let refuses = |invocation: &TrustedInvocation, prerequisite: &Prerequisite, needle: &str| {
        let error = refused(invocation.verify_prerequisite(invocation.binding(), prerequisite));
        assert_eq!(error.code, "qualification_missing", "{}", error.message);
        assert!(
            error.message.contains(needle),
            "{:?}: {}",
            prerequisite.kind,
            error.message
        );
    };
    let other = S2::new().claimed(OTHER, CLAIMED);
    refuses(&other.work(), s2c, FACT);
    refuses(&other.work(), s3b2, p4);
    refuses(&other.work(), crs41, p4);
    let running = S2::new().claimed(&bound(), CLAIMED);
    refuses(&running.work(), s2c, p4);
    let seeded = S2::new().seeded();
    refuses(&seeded.publication(&seeded.retained()), s2c, p4);
}

/// DD-009 decision 41 W6, step `suffix`: `work --suffix-request <n>`'s
/// staged run over this world.
#[path = "trusted_invocation_w6_tests.rs"]
mod w6;
