//! Hard stop after an encrypted DisposableV1 acknowledgement. Recover
//! from Azurite without reusing the stopped writer's image directory.
use super::*;
use crate::server::{admin::configured_service, cloud_backup::azure};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use std::{
    fs,
    io::Read,
    os::unix::process::ExitStatusExt,
    process::{Child, Command, Stdio},
    time::Instant,
};

const CHILD: &str = "VLITE_TEST_DISPOSABLE_CHILD";

fn connect() -> (Sets, Policy) {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap();
    let url = reqwest::Url::parse(&endpoint).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.path(), "/devstoreaccount1");
    let (commits, bytes) = BUDGET.unwrap();
    let policy: Policy = serde_json::from_value(json!({
        "target":{"account":"devstoreaccount1","container":"sets",
            "coordination_container":"coordination","prefix":"disposable-restart/",
            "endpoint":endpoint,"auth":"emulator_shared_key"},
        "enabled":true,"drill_every":0,"archive":{"enabled":true},
        "disposable_writer":{"max_unarchived_commits":commits,"max_unarchived_bytes":bytes}
    }))
    .unwrap();
    policy.validate().unwrap();
    let credential = BASE64_STANDARD
        .decode(std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap())
        .unwrap();
    let sets = azure::connect_with(
        &policy.target,
        Some(credential),
        azure::IdentitySource::Imds,
    )
    .unwrap();
    (sets, policy)
}

fn start(
    dir: &Path,
    root: &Path,
    key: &crate::EncryptionKey,
) -> Result<(Service, axum::Router), String> {
    let (sets, policy) = connect();
    let (objects, prefix) = sets.coordination();
    let mut authority = WriterAuthority {
        store: AuthorityStore::new(objects, prefix),
        target: policy.target.clone(),
        policy: Some(policy),
        sets,
        prepared: None,
        image: None,
        memory_bindings: false,
        binding: None,
        capacity_file: Some(dir.join("capacity.json")),
        encryption_key: Some(key.clone()),
    };
    let capacity = CapacityFile::load(authority.capacity_file.as_ref().unwrap())?;
    let root = image::validate_root(root)?;
    capacity.check_platform(&root).unwrap();
    let volume = Volume::open(&root, &capacity).unwrap();
    let observed = authority.store.read().unwrap();
    authority.image = Some(authority.restore_attempt(root, volume, observed)?.0);
    let (path, state) = authority.image_paths().unwrap();
    let mut db = crate::Database::open_encrypted(&path, key).unwrap();
    db.set_durability(crate::Durability::Full).unwrap();
    let service = Service::try_new_with_encryption_key(db, key.clone())
        .unwrap()
        .with_archive_before_ack()
        .unwrap()
        .with_group_commit(Default::default())
        .unwrap()
        .with_serve_mode(ServeMode::Writer)
        .unwrap()
        .with_writer_authority(authority)?;
    assert!(!service.writer_fence.ready());
    let options = crate::server::ServerOptions {
        database_path: Some(path),
        archive_policy_file: Some(dir.join("policy.json")),
        archive_runtime_directory: Some(state),
        ..Default::default()
    };
    Ok(configured_service(service, options, None).unwrap())
}

struct Writer(Child);

impl Drop for Writer {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn hard_stop(dir: &Path) -> u32 {
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            std::thread::current().name().unwrap(),
        ])
        .env(CHILD, dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut writer = Writer(child);
    let child = &mut writer.0;
    let deadline = Instant::now() + Duration::from_secs(90);
    while !dir.join("listening").exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "writer exited before binding"
        );
        assert!(Instant::now() < deadline, "writer startup timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .unix_socket(dir.join("writer.sock"))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let ready = client.get("http://localhost/ready").send().unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    let ack = client
        .put("http://localhost/v1/vectors/2")
        .header("content-type", "application/json")
        .body(VECTOR)
        .send()
        .unwrap();
    assert_eq!(ack.status(), StatusCode::NO_CONTENT);
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    child.id()
}

fn claimed_member(
    store: &AuthorityStore,
    record: &Record,
    pid: u32,
    capacity: &[u8],
) -> image::membership::Member {
    let objects = store.objects();
    let name = image::coordination_name(store.prefix(), record.epoch, image::CLAIM_FILE);
    let blob = objects.get(&name, 1 << 20).unwrap();
    let receipt = image::decode_claim_receipt(&blob.bytes).unwrap();
    assert_eq!(record.writer_id.as_ref(), Some(&receipt.writer_id));
    let members = Membership::open(objects.as_ref(), store.prefix(), record.epoch).unwrap();
    let (member, request) = members.lookup(&receipt.attempt.nonce).unwrap();
    assert!(request.is_some());
    assert!(matches!(member.process, history::Process::Linux { pid: actual, .. } if actual == pid));
    let (_, file) = members.capacity_with_file(&member).unwrap().unwrap();
    assert_eq!(file.bytes(), capacity);
    member
}

#[test]
#[ignore = "tests/ha_tenant_installer.py supplies isolated loopback Blob containers"]
fn encrypted_checkpoint_survives_sigkill_on_azurite() {
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = Path::new(&dir);
        let (_service, router) = start(dir, &dir.join("source"), &key).unwrap();
        let socket = {
            let _entered = rt.enter();
            tokio::net::UnixListener::bind(dir.join("writer.sock")).unwrap()
        };
        let _server = rt.spawn(async move { axum::serve(socket, router).await.unwrap() });
        fs::File::create_new(dir.join("listening")).unwrap();
        // The parent owns the pipe. Exit even if the test runner disappears.
        let _ = std::io::stdin().read_exact(&mut [0]);
        panic!("parent disappeared without killing the writer");
    }

    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (sets, policy) = connect();
    assert!(sets.read_authority().unwrap().is_none());
    let (store, _) = Fixture::publish_encrypted(&sets, dir, &key, 3, None, |db| {
        db.put(1, &[1.0, 0.0, 0.0], b"sentinel").unwrap();
    });
    let source = dir.join("source");
    image::validate_root(&source).unwrap();
    let measured =
        image::probe::command(&["--writer-image-root".into(), source.clone().into()]).unwrap();
    let mut file = capacity_json();
    file["measurement_profile_id"] = json!("unqualified-test-only.item-010-restart");
    file["platform"] = measured["platform"].clone();
    file["measurement_sha256"] = json!(sha_hex(&serde_json::to_vec(&measured).unwrap()));
    file["budget_bytes"] = json!(128 << 20);
    file["overhead_bytes"] = json!(2 << 20);
    let bytes = fs::metadata(dir.join("encrypted.vlite")).unwrap().len();
    file["restore_envelope"] = json!(ClaimedAttempt::trial_envelope(bytes, 0, BUDGET.unwrap().1));
    let capacity = serde_json::to_vec(&file).unwrap();
    fs::write(dir.join("capacity.json"), &capacity).unwrap();
    fs::write(
        dir.join("policy.json"),
        serde_json::to_vec(&policy).unwrap(),
    )
    .unwrap();
    let pid = hard_stop(dir);
    let stopped = store.read().unwrap();
    let head = stopped.record.head.as_ref().unwrap();
    assert_eq!((head.epoch, head.sequence), (2, 2));
    assert!(head.index_sha256.is_some());
    let old = claimed_member(&store, &stopped.record, pid, &capacity);
    let record = &stopped.record;
    let stopped_file = source
        .join(image::fingerprint(
            &record.installation_id,
            &record.scope_id,
            &record.lineage,
        ))
        .join(format!("e-{:020}", record.epoch))
        .join(&old.child)
        .join(image::DATABASE_FILE);
    let acknowledged = hash_file(&stopped_file).unwrap();
    let objects = store.objects();
    let members = Membership::open(objects.as_ref(), store.prefix(), 2).unwrap();
    let revision = || objects.get(&members.head_name(), 1 << 20).unwrap().etag;
    let original = revision();
    let rejected = dir.join("same-epoch");
    let error = start(dir, &rejected, &key)
        .err()
        .expect("no same-epoch restart");
    refused(&error, "writer_authority_claimed");
    assert_eq!(tree(&rejected), LEDGER);
    assert_eq!(revision(), original);
    assert_eq!(store.read().unwrap(), stopped);

    Guards::of(&store).check_transfer().unwrap();
    let transfer = store
        .prepare_transfer(&stopped, 2, &stopped.record.revision)
        .unwrap();
    assert_eq!(transfer.record.base.as_ref(), Some(head));
    let (service, router) = start(dir, &dir.join("replacement"), &key).unwrap();
    let first = store.read().unwrap().record;
    let new = claimed_member(&store, &first, std::process::id(), &capacity);
    assert_ne!(old.volume, new.volume);
    assert_ne!(old.nonce, new.nonce);
    assert_eq!(new.expected.etag, transfer.etag);
    let replacement = &service.writer_attempt.as_ref().unwrap().database;
    assert!(replacement.starts_with(dir.join("replacement")));
    assert_eq!(hash_file(replacement).unwrap(), acknowledged);
    let baseline = first.head.unwrap();
    assert_eq!((baseline.epoch, baseline.sequence), (3, 2));
    assert_ne!(baseline.set_id, head.set_id);
    assert!(baseline.index_sha256.is_none());
    assert_ne!(first.writer_id, stopped.record.writer_id);
    assert_eq!(first.lineage, stopped.record.lineage);
    rt.block_on(async {
        assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
        let (status, _, body) = call(&router, "GET", "/v1/vectors/2", "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["vector"], json!([1.0, 0.5, -1.0]));
        assert_eq!(
            call(&router, "PUT", "/v1/vectors/3", VECTOR).await.0,
            StatusCode::NO_CONTENT
        );
    });
    let latest = store.read().unwrap().record;
    let last = latest.head.as_ref().unwrap();
    assert_eq!((last.epoch, last.sequence), (3, 3));
    assert!(last.index_sha256.is_some());
    assert_eq!(hash_file(&stopped_file).unwrap(), acknowledged);
    rt.block_on(service.close()).unwrap();
    let recovered = tempfile::tempdir().unwrap();
    let (path, _) = crate::server::writer_authority::restore_base(
        &sets,
        &latest,
        last,
        recovered.path(),
        "restart",
        crate::server::cloud_backup::MAX_DATABASE_BYTES,
        Some(&key),
    )
    .unwrap();
    assert!(crate::Database::open_read_only(&path).is_err());
    let wrong = crate::EncryptionKey::from_bytes([8; 32]);
    assert!(crate::Database::open_read_only_encrypted(&path, &wrong).is_err());
    let db = crate::Database::open_read_only_encrypted(&path, &key).unwrap();
    assert_eq!(db.len(), 3);
    assert_eq!(db.get(1).unwrap().unwrap().payload, b"sentinel");
    for id in [2, 3] {
        assert_eq!(db.get(id).unwrap().unwrap().vector, vec![1.0, 0.5, -1.0]);
    }
}
