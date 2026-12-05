//! Slice-2 connection regressions: the live clock, shared sets and explicit keys.

use super::*;
use crate::server::{
    cloud_backup::{
        RECORD_SCHEMA, Record, SetState,
        fake::{Memory, Op},
    },
    failover::operations::phase_two::lifecycle::suffix::qualification,
};
use std::{cell::RefCell, time::Duration};

const AUTHORITY_TARGET: &str = r#"{"account":"vhas8run","container":"s8-data","coordination_container":"s8-authority","prefix":"seed/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
const CONTROL_TARGET: &str = r#"{"account":"vhas8run","container":"s8-control-data","coordination_container":"s8-control","prefix":"control/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
const EVIDENCE_TARGET: &str = r#"{"account":"vhas8run","container":"s8-evidence","prefix":"c4/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
const EVIDENCE_EMULATOR: &str = r#"{"account":"devstoreaccount1","container":"s8-evidence","prefix":"c4/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#;

struct World {
    dir: tempfile::TempDir,
    authority: Arc<Memory>,
    stores: [Arc<dyn ObjectStore>; 4],
}

impl World {
    fn new(shared: bool) -> Self {
        use super::super::campaign_binding::{Authenticated, product_binding};
        let dir = tempfile::tempdir().unwrap();
        let authority = Arc::new(Memory::default());
        AuthorityStore::new(authority.clone(), "seed/".into())
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let target = |text: &str| serde_json::from_str::<Target>(text).unwrap();
        let mut authority_target = target(AUTHORITY_TARGET);
        if shared {
            authority_target.coordination_container = None;
        }
        let authority_bytes = serde_json::to_vec(&authority_target).unwrap();
        let product = product_binding(&Authenticated {
            installation_id: "installation",
            scope_id: "scope",
            lineage: "0123456789abcdef",
            tenant_id: "0123456789abcdef0123456789abcdef",
            authority: &authority_target,
            authority_bytes: &authority_bytes,
            control: &target(CONTROL_TARGET),
            operations_prefix: "control/tenant-operations",
        })
        .unwrap();
        let candidate = qualification::tests::candidate();
        let mut binding = candidate["binding"].clone();
        binding["scope"] = serde_json::to_value(&product.scope).unwrap();
        binding["archive"] = serde_json::to_value(&product.archive).unwrap();
        binding["archive_target_digest"] =
            serde_json::to_value(&product.archive_target_digest).unwrap();
        for (name, bytes) in [
            ("control.json", CONTROL_TARGET.as_bytes().to_vec()),
            ("authority.json", authority_bytes),
            ("evidence.json", EVIDENCE_TARGET.as_bytes().to_vec()),
            ("binding.json", serde_json::to_vec(&binding).unwrap()),
            (
                "foundation.json",
                serde_json::to_vec(&candidate["c4"]["foundation"]).unwrap(),
            ),
            (
                "live.json",
                serde_json::to_vec(&candidate["archive_target"]).unwrap(),
            ),
        ] {
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
        let archive: Arc<dyn ObjectStore> = if shared {
            authority.clone()
        } else {
            Arc::new(Memory::default())
        };
        let stores: [Arc<dyn ObjectStore>; 4] = [
            Arc::new(Memory::default()),
            authority.clone(),
            archive,
            Arc::new(Memory::default()),
        ];
        Self {
            dir,
            authority,
            stores,
        }
    }

    fn connect(&self, connector: Connector<'_>) -> Result<(Control, TrustedInvocation), ApiError> {
        TrustedInvocation::connect_with(
            &InvocationFiles {
                control_target: &self.dir.path().join("control.json"),
                control_key: None,
                object: "state.json",
                authority_target: &self.dir.path().join("authority.json"),
                authority_key: None,
                evidence_target: &self.dir.path().join("evidence.json"),
                evidence_key: None,
                campaign_binding: &self.dir.path().join("binding.json"),
                c4_foundation: &self.dir.path().join("foundation.json"),
                c4_live: &self.dir.path().join("live.json"),
            },
            connector,
        )
    }

    fn recorded_connect(&self) -> (TrustedInvocation, Vec<Target>) {
        let connected = RefCell::new(Vec::new());
        let (_, invocation) = self
            .connect(&|target, key| {
                assert!(key.is_none());
                let index = connected.borrow().len();
                connected.borrow_mut().push(target.clone());
                Ok(self.stores[index].clone())
            })
            .unwrap();
        (invocation, connected.into_inner())
    }
}

#[test]
fn item8_connect_uses_an_advancing_wall_clock() {
    let world = World::new(false);
    let (invocation, connected) = world.recorded_connect();
    assert_eq!(connected.len(), 4);
    let after_connect = crate::server::admin::now_ms() as u64;
    let first = invocation.now_unix_ms().unwrap();
    assert!(first >= after_connect, "{first} < {after_connect}");
    std::thread::sleep(Duration::from_millis(5));
    let second = invocation.now_unix_ms().unwrap();
    assert!(second > first, "clock did not advance: {first} -> {second}");
}

#[test]
fn item8_connect_shared_authority_keeps_set_records_out_of_data() {
    let world = World::new(true);
    let (invocation, connected) = world.recorded_connect();
    assert_eq!(connected.len(), 4);
    assert_eq!(connected[1], connected[2]);
    assert!(connected[1].coordination_container.is_none());
    for pair in [invocation.authority(), invocation.archive()] {
        assert!(Arc::ptr_eq(pair.store(), &world.stores[1]));
    }
    let (store, prefix) = invocation.sets().coordination();
    assert!(Arc::ptr_eq(&store, &world.stores[1]));
    assert_eq!(prefix, "seed/");
    assert!(invocation.sets().read_authority().unwrap().is_some());

    let id = "20231114T221320Z-00000000000000aa";
    let record = Record {
        schema: RECORD_SCHEMA.into(),
        set_id: id.into(),
        installation_id: "installation".into(),
        state: SetState::Published,
        created_unix_ms: 1_700_000_000_000,
        updated_unix_ms: 1_700_000_000_000,
        revision: "00000000000000000000000000000001".into(),
        manifest_sha256: sha_hex(b"manifest"),
        pins: Vec::new(),
        last_drill: None,
        verified_unix_ms: None,
        delete_reason: None,
    };
    let root = format!("seed/sets/{id}/");
    world.authority.set_raw(
        &format!("{root}record.json"),
        &serde_json::to_vec(&record).unwrap(),
    );
    world
        .authority
        .set_raw(&format!("{root}objects/{}", sha_hex(b"data")), b"data");
    // A shared listing must reuse its coordination listing, not list twice.
    let listed_twice = Arc::new(std::sync::atomic::AtomicBool::new(false));
    world.authority.hook(Op::List, "seed/sets/", {
        let store = world.authority.clone();
        let listed_twice = listed_twice.clone();
        move || {
            store.hook(Op::List, "seed/sets/", move || {
                listed_twice.store(true, std::sync::atomic::Ordering::SeqCst);
            });
        }
    });
    let listing = invocation.sets().list().unwrap();
    assert!(listing.tombstoned.is_empty());
    assert_eq!(listing.sets.len(), 1);
    let listed = &listing.sets[0];
    assert_eq!(listed.record.as_ref(), Some(&record));
    assert!(listed.error.is_none());
    assert_eq!(listed.data_objects, 1, "the set record is not data");
    assert!(
        !listed_twice.load(std::sync::atomic::Ordering::SeqCst),
        "listed the shared store twice"
    );
}

#[test]
fn item8_connect_evidence_never_uses_an_ambient_key() {
    const MARKER: &str = "VLITE_ITEM8_CONNECT_AMBIENT_KEY_CHILD";
    const AMBIENT: &str = "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE";
    if std::env::var_os(MARKER).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("shared-key");
        std::fs::write(&key, b"c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
        let (_, test_name) = concat!(
            module_path!(),
            "::item8_connect_evidence_never_uses_an_ambient_key"
        )
        .split_once("::")
        .unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--nocapture"])
            .env(MARKER, "1")
            .env(AMBIENT, &key)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "{stdout}\n{stderr}");
        return;
    }
    let ambient = std::env::var_os(AMBIENT).unwrap();
    assert_eq!(
        azure::read_shared_key(Path::new(&ambient)).unwrap(),
        b"secret-key-not-echoed"
    );
    let world = World::new(false);
    std::fs::write(world.dir.path().join("evidence.json"), EVIDENCE_EMULATOR).unwrap();
    let connected = RefCell::new(Vec::new());
    let result = world.connect(&|target, key| {
        connected.borrow_mut().push(target.clone());
        if target.container == "s8-evidence" {
            assert!(key.is_none(), "evidence received an ambient key");
            Ok(azure::connect(target, key)
                .map_err(unconnected)?
                .coordination()
                .0)
        } else {
            Ok(world.stores[connected.borrow().len() - 1].clone())
        }
    });
    let error = match result {
        Ok(_) => panic!("evidence connected without an explicit key"),
        Err(error) => error,
    };
    assert_eq!(connected.borrow().len(), 4);
    assert_eq!(error.status, StatusCode::BAD_GATEWAY);
    assert_eq!(error.code, "invalid_input");
    assert!(error.message.contains("needs a shared key file"));
}
