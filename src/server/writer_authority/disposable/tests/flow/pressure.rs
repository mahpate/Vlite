//! Native Linux allocation, not an injected space reading or an ACA capacity approval.
use super::*;
use std::{fs, io::Read, os::unix::fs::MetadataExt, time::Instant};

const MIB: u64 = 1 << 20;
const LIMIT: u64 = 192 * MIB;
const BLOCK: u64 = 4096;
const MOUNT: &str = "/pressure";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acknowledged_growth_can_start_on_a_fresh_volume_with_the_original_budget() {
    let metadata = ClaimedAttempt::RESTART_METADATA_BYTES;
    for (spare, accepted) in [(0, false), (metadata - 1, false), (metadata, true)] {
        restart_at_limit(spare, accepted).await;
    }
}

async fn restart_at_limit(spare: u64, accepted: bool) {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let mut f = Fixture::encrypted_base(&key, true);
    // Use neither the fixture's injected volume nor its synthetic filesystem.
    let first = tempfile::tempdir().unwrap();
    f.root = first.path().join("writer-images");
    image::validate_root(&f.root).unwrap();
    let measurement =
        image::probe::command(&["--writer-image-root".into(), f.root.clone().into()]).unwrap();
    let bytes = fs::metadata(f.env.dir.path().join("encrypted.vlite"))
        .unwrap()
        .len();
    let growth = BUDGET.unwrap().1;
    let ceiling = bytes + growth;
    let [_, write] = ClaimedAttempt::startup_peaks(ceiling, growth).unwrap();
    let overhead = 2 * MIB;
    let budget = overhead + ceiling + write.additional_bytes + spare;
    f.edit_capacity(|file| {
        file["platform"] = measurement["platform"].clone();
        file["measurement_sha256"] = json!(sha_hex(&serde_json::to_vec(&measurement).unwrap()));
        file["overhead_bytes"] = json!(overhead);
        file["budget_bytes"] = json!(budget);
        let mut envelope = ClaimedAttempt::trial_envelope(bytes, 0, growth);
        envelope.max_database_bytes = ceiling;
        envelope.max_replay_segment_bytes = 4096;
        file["restore_envelope"] = json!(envelope);
    });
    let file = CapacityFile::load(&f.capacity).unwrap();
    let restore = |f: &Fixture| restore_native(f, &key, &file);
    let (service, router) = start_synchronous(&f, restore(&f), &key, true).await;
    // Leave room for frame encoding but less than the new ledger alone.
    let payload = vec![3; growth as usize - 1024];
    let body = json!({"vector":[1.0,0.5,-1.0], "payload_base64":BASE64_STANDARD.encode(&payload)})
        .to_string();
    let original = f.store.read().unwrap();
    let ledger = f.ledger();
    let database = &service.writer_attempt.as_ref().unwrap().database;
    let image_before = hash_file(database).unwrap();
    let (status, _, result) = call(&router, "PUT", "/v1/vectors/3", &body).await;
    if !accepted {
        assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
        assert_eq!(result["error"]["code"], "writer_image_space_insufficient");
        assert_eq!(sequence(&service), 2);
        assert_eq!(hash_file(database).unwrap(), image_before);
        assert_eq!(f.store.read().unwrap(), original);
        assert_eq!(f.ledger(), ledger);
        assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
        service.close().await.unwrap();
        return;
    }
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "{}",
        result["error"]["code"]
    );
    let before = f.store.read().unwrap();
    let head = before.record.head.as_ref().unwrap();
    assert_eq!(head.sequence, 3);
    assert!(head.index_sha256.is_none());
    let saved = hash_file(database).unwrap();
    assert!((ceiling - 1024..=ceiling).contains(&saved.1));
    service.close().await.unwrap();
    drop(router);
    drop(service);
    f.store
        .prepare_transfer(&before, 2, &before.record.revision)
        .unwrap();
    let next = tempfile::tempdir().unwrap();
    f.root = next.path().join("writer-images");
    let (service, router) = start_synchronous(&f, restore(&f), &key, true).await;
    assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
    let head = f.record().head.unwrap();
    assert_eq!((head.epoch, head.sequence), (3, 3));
    let attempt = service.writer_attempt.as_ref().unwrap();
    assert_eq!(hash_file(&attempt.database).unwrap(), saved);
    let used = attempt.volume.sample().unwrap().used;
    assert!(
        used <= 2 * saved.1 + spare,
        "database, spool and restart files: {used}"
    );
    {
        let owner = service.database.read().unwrap();
        assert!(owner.as_ref().unwrap().get(3).unwrap().unwrap().payload == payload);
    }
    service.close().await.unwrap();
}

fn restore_native(f: &Fixture, key: &crate::EncryptionKey, file: &CapacityFile) -> WriterAuthority {
    let mut authority = f.authority(BUDGET);
    authority.set_encryption_key(Some(key.clone()));
    let root = image::validate_root(&f.root).unwrap();
    file.check_platform(&root).unwrap();
    let volume = Volume::open(&root, file).unwrap();
    let usage = image::capacity::measure(&f.root).unwrap();
    assert!(usage.used_inodes.is_some() && usage.used > 0);
    let observed = f.store.read().unwrap();
    authority.image = Some(authority.restore_attempt(root, volume, observed).unwrap().0);
    authority
}

fn fixture(key: &crate::EncryptionKey) -> Fixture {
    Fixture::encrypted_payloads(key, &vec![1; 1 << 20], Some(&vec![2; 1 << 18]))
}

fn sample(start: Instant, stage: &str, path: &Path) -> Value {
    let volume = image::probe::volume(path).unwrap();
    let usage = image::capacity::measure(path).unwrap();
    let memory = image::probe::memory();
    let cgroup = &memory["cgroup"];
    assert_eq!(cgroup["version"], 2);
    assert_eq!(cgroup["limit_bytes"], 1u64 << 30);
    assert_eq!(cgroup["oom"], 0);
    assert_eq!(cgroup["oom_kill"], 0);
    json!({
        "stage":stage, "elapsed_us":start.elapsed().as_micros(),
        "volume_bytes":volume.total_bytes, "free_bytes":volume.available_bytes,
        "volume_inodes":volume.total_inodes, "free_inodes":volume.available_inodes,
        "allocated_bytes":usage.used, "used_inodes":usage.used_inodes.unwrap(),
        "rss_bytes":memory["rss_bytes"].as_u64().unwrap(),
        "hwm_bytes":memory["hwm_bytes"].as_u64().unwrap(),
        "cgroup_bytes":cgroup["current_bytes"].as_u64().unwrap(),
        "cgroup_peak_bytes":cgroup["peak_bytes"].as_u64().unwrap(),
        "cgroup_limit_bytes":cgroup["limit_bytes"], "oom":cgroup["oom"],
        "oom_kill":cgroup["oom_kill"], "oom_group_kill":cgroup["oom_group_kill"]
    })
}

fn free() -> u64 {
    let volume = image::probe::volume(Path::new(MOUNT)).unwrap();
    assert_eq!(volume.total_bytes, LIMIT);
    volume.available_bytes
}

// Only write into the runner's private, explicitly limited tmpfs. Seek/set_len
// alone would create a sparse file and would not actually consume the blocks.
fn occupy(path: &Path, leave: u64) {
    assert_eq!(path.parent(), Some(Path::new(MOUNT)));
    let mut file = fs::File::create_new(path).unwrap();
    let count = free().checked_sub(leave).unwrap();
    assert!(count <= LIMIT);
    let copied = std::io::copy(&mut std::io::repeat(0).take(count), &mut file).unwrap();
    assert_eq!(copied, count);
    assert_eq!(free(), leave);
}

#[test]
#[ignore = "requires the private bounded Docker mounts in tests/ha_encrypted_capacity.py"]
fn encrypted_restore_on_bounded_tmpfs() {
    bounded_restore(false);
}

#[test]
#[ignore = "requires the private bounded Docker mounts in tests/ha_encrypted_capacity.py"]
fn encrypted_writer_serves_at_the_download_threshold() {
    bounded_restore(true);
}

fn empty_pressure_mount(mount: &Path) {
    assert_eq!(
        std::env::var("VLITE_PRESSURE_TEST").as_deref(),
        Ok("isolated-tmpfs")
    );
    assert_eq!(fs::metadata(mount).unwrap().uid(), 10001);
    assert_ne!(
        fs::metadata(mount).unwrap().dev(),
        fs::metadata("/tmp").unwrap().dev()
    );
    assert!(
        fs::read_to_string("/proc/self/mountinfo")
            .unwrap()
            .lines()
            .any(|line| line.split_whitespace().nth(4) == mount.to_str()
                && line.contains(" - tmpfs tmpfs "))
    );
    let volume = image::probe::volume(mount).unwrap();
    assert_eq!((volume.total_bytes, volume.available_bytes), (LIMIT, LIMIT));
    assert!(tree(mount).is_empty());
}

fn bounded_restore(serve: bool) {
    let start = Instant::now();
    let mount = Path::new(MOUNT);
    empty_pressure_mount(mount);
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let mut f = fixture(&key);
    // Do not use the fixture's injected volume. Only the archive is shared.
    f.root = mount.join("writer-images");
    let root = image::validate_root(&f.root).unwrap();
    let observed = f.store.read().unwrap();
    let base = observed.record.base.clone().unwrap();
    let plan = f.env.sets.restore_plan_with_key(&base, Some(&key)).unwrap();
    assert!(plan.database > MIB && plan.segments > MIB / 4);
    let database = plan.database + plan.segments;
    let required = ClaimedAttempt::planned_peak(database, BUDGET.unwrap().1)
        .unwrap()
        .additional_bytes;
    let envelope = ClaimedAttempt::trial_envelope(database, plan.segments, BUDGET.unwrap().1);
    let charge = envelope.additional_peak_bytes;
    assert!(required > charge);
    let exact = (required + 8 * MIB).div_ceil(BLOCK) * BLOCK;
    let reserve = exact - required;
    let measurement =
        image::probe::command(&["--writer-image-root".into(), f.root.clone().into()]).unwrap();
    assert_eq!(measurement["platform"]["filesystem"], "tmpfs");
    f.edit_capacity(|file| {
        file["platform"] = measurement["platform"].clone();
        file["measurement_sha256"] = json!(sha_hex(&serde_json::to_vec(&measurement).unwrap()));
        file["budget_bytes"] = json!(LIMIT - reserve);
        file["free_reserve_bytes"] = json!(reserve);
        file["restore_envelope"] = json!(envelope);
    });
    let file = CapacityFile::load(&f.capacity).unwrap();
    file.check_platform(&root).unwrap();
    let volume = Volume::open(&root, &file).unwrap();
    let mut authority = f.authority(BUDGET);
    authority.set_encryption_key(Some(key.clone()));
    let restore = || {
        let root = image::validate_root(&f.root).unwrap();
        let reopened = Volume::open(&root, &file).unwrap();
        assert_eq!(reopened.id(), volume.id());
        authority.restore_attempt(root, reopened, observed.clone())
    };
    let mut samples = vec![sample(start, "empty_ledger", &f.root)];
    let ledger = f.ledger();
    let before = f.env.meta.names();
    let filler = mount.join("pressure.bin");
    if serve {
        // The fixture writes its policy beside the root, on this same mount.
        // Charge its block before setting the exact free-space threshold.
        fs::write(
            mount.join("archive-policy.json"),
            serde_json::to_vec(&f.policy(BUDGET)).unwrap(),
        )
        .unwrap();
    }
    let release_to = |target: u64| {
        let release = target.checked_sub(free()).unwrap();
        let pressure = fs::OpenOptions::new().write(true).open(&filler).unwrap();
        let len = pressure.metadata().unwrap().len();
        pressure.set_len(len.checked_sub(release).unwrap()).unwrap();
        assert_eq!(free(), target);
    };
    let [_, write] = ClaimedAttempt::startup_peaks(database, BUDGET.unwrap().1).unwrap();
    let old_threshold = database + write.additional_bytes + reserve;
    assert!(old_threshold < exact - BLOCK);
    occupy(&filler, old_threshold);
    image::queue_nonce([0x61; 16]);
    let error = restore()
        .err()
        .expect("setup costs must precede registration");
    refused(&error, "writer_image_space_insufficient");
    samples.push(sample(start, "old_threshold_refused", &f.root));
    release_to(exact - BLOCK);
    samples.push(sample(start, "one_block_short", &f.root));
    // The checkpoint index is metadata stored under /objects/ too. Watch
    // the four actual payloads individually, not the namespace.
    let index = base.index_sha256.as_ref().unwrap();
    let prefix = format!("{PREFIX}sets/{}/objects/", base.set_id);
    let payloads: Vec<_> = f
        .env
        .data
        .names()
        .into_iter()
        .filter(|name| name.starts_with(&prefix) && !name.ends_with(index))
        .collect();
    assert_eq!(payloads.len(), 4);
    let snapshot = hash_file(&f.env.dir.path().join("encrypted-snapshot.vlite")).unwrap();
    let object = format!("{prefix}{}", snapshot.0);
    assert!(payloads.contains(&object));
    for payload in payloads {
        f.env.data.hook(Op::Get, &payload, || {
            panic!("payload read before admission")
        });
        let error = restore().err().expect("insufficient native free space");
        refused(&error, "writer_image_space_insufficient");
        assert!(error.contains("first publication and first write"));
    }
    assert_eq!(f.env.meta.names(), before);
    assert_eq!(f.ledger(), ledger);
    assert_eq!(tree(&f.root), LEDGER);
    assert_eq!((f.env.pins(), f.puts()), (0, 0));
    assert_eq!(f.store.read().unwrap(), observed);

    release_to(exact);
    let occupied = fs::metadata(&filler).unwrap().blocks();
    samples.push(sample(start, "exact_free_space", &f.root));
    let reads = Arc::new(AtomicUsize::new(0));
    let seen = reads.clone();
    f.env.data.hook(Op::Get, &object, move || {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    let (restored, _) = restore().unwrap();
    assert_eq!(restored.nonce.hex(), hex(0x61));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let retained = restored.attempt.database();
    let original = hash_file(&retained).unwrap();
    assert_eq!(
        original,
        hash_file(&f.env.dir.path().join("encrypted.vlite")).unwrap()
    );
    assert!(crate::Database::open_read_only(&retained).is_err());
    let db = crate::Database::open_read_only_encrypted(&retained, &key).unwrap();
    assert_eq!(db.sequence, base.sequence);
    assert!(db.get(1).unwrap().unwrap().payload == vec![1; 1 << 20]);
    assert!(db.get(2).unwrap().unwrap().payload == vec![2; 1 << 18]);
    drop(db);
    assert_eq!(f.ledger()["reservations"], json!([]));
    samples.push(sample(start, "restored", &f.root));
    let at_claim = volume.sample().unwrap();
    ClaimedAttempt::admit_startup(&at_claim, original.1, BUDGET.unwrap().1)
        .expect("the exact pre-download threshold must still cover claim without other writers");
    if serve {
        authority.image = Some(restored);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let recovered = rt.block_on(async {
            let (service, router) = start_synchronous(&f, authority, &key, true).await;
            assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
            samples.push(sample(start, "ready", &f.root));
            assert_eq!(
                call(&router, "PUT", "/v1/vectors/3", VECTOR).await.0,
                StatusCode::NO_CONTENT
            );
            let head = f.record().head.unwrap();
            assert_eq!((head.epoch, head.sequence), (2, 3));
            assert_eq!(f.ledger()["reservations"], json!([]));
            assert_eq!(fs::metadata(&filler).unwrap().blocks(), occupied);
            assert!(free() >= reserve);
            samples.push(sample(start, "first_ack", &f.root));
            fs::remove_file(&filler).unwrap();
            let acknowledged = hash_file(&retained).unwrap();
            let unconfirmed = serving_pressure(&f, service, router, start, &mut samples).await;
            let confirmed = f.store.read().unwrap();
            assert_eq!(confirmed.record.head.as_ref(), Some(&head));
            f.store
                .prepare_transfer(&confirmed, 2, &confirmed.record.revision)
                .unwrap();
            let replacement = Path::new("/replacement");
            empty_pressure_mount(replacement);
            assert_ne!(
                fs::metadata(mount).unwrap().dev(),
                fs::metadata(replacement).unwrap().dev()
            );
            f.root = replacement.join("writer-images");
            let next = restore_native(&f, &key, &file);
            let (path, _) = next.image_paths().unwrap();
            assert_eq!(hash_file(&path).unwrap(), acknowledged);
            let (service, router) = start_synchronous(&f, next, &key, true).await;
            assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
            let fresh = f.record().head.unwrap();
            assert_eq!((fresh.epoch, fresh.sequence), (3, head.sequence));
            assert_ne!(fresh.set_id, head.set_id);
            assert!(fresh.index_sha256.is_none());
            samples.push(sample(start, "replacement_ready", &f.root));
            service.close().await.unwrap();
            let db = crate::Database::open_read_only_encrypted(&path, &key).unwrap();
            assert_eq!(db.sequence, head.sequence);
            assert_eq!(db.len(), 3);
            assert_eq!(db.get(3).unwrap().unwrap().vector, [1.0, 0.5, -1.0]);
            assert!(db.get(4).unwrap().is_none());
            (head.sequence, unconfirmed, fresh)
        });
        let (acknowledged, unconfirmed, fresh) = recovered;
        println!(
            "VLITE_CAPACITY {}",
            json!({"required_bytes":required, "reserve_bytes":reserve, "samples":samples,
                "acknowledged_sequence":acknowledged, "unconfirmed_sequence":unconfirmed,
                "recovered_epoch":fresh.epoch, "recovered_sequence":fresh.sequence})
        );
        return;
    }
    drop(restored);
    fs::remove_file(&filler).unwrap();

    // A different attempt loses space after admission, just as the first
    // payload is fetched. Keep pressure through the quarantine write.
    let competing = filler.clone();
    f.env
        .data
        .hook(Op::Get, &object, move || occupy(&competing, BLOCK));
    image::queue_nonce([0x62; 16]);
    let error = restore().err().expect("download must encounter ENOSPC");
    refused(&error, "writer_image_space_insufficient");
    assert!(
        error.contains("the volume filled during the restore"),
        "{error}"
    );
    assert!(error.contains("not fully quarantined"), "{error}");
    assert_eq!(free(), 0);
    samples.push(sample(start, "download_full", &f.root));
    let attempt = f.attempt(&hex(0x62));
    let partial = attempt.join("download/database.vlite");
    let partial_hash = hash_file(&partial).unwrap();
    assert_eq!(partial_hash.1, BLOCK);
    assert!(!attempt.join("database.vlite").exists());
    assert_eq!(json_file(&attempt.join("image.json"))["stage"], "intent");
    assert_eq!((f.env.pins(), f.puts()), (0, 0));
    assert_eq!(f.store.read().unwrap(), observed);
    let charges = f.ledger()["reservations"].clone();
    assert_eq!(charges.as_array().unwrap().len(), 1);
    assert_eq!(charges[0]["owner"], hex(0x62));
    assert_eq!(volume.sample().unwrap().reserved, charge);

    // The previously sufficient threshold must now include the failed
    // attempt's charge, even when a new startup reopens the ledger.
    release_to(exact);
    let before = f.env.meta.names();
    image::queue_nonce([0x63; 16]);
    let error = restore().err().expect("prior charge must block admission");
    refused(&error, "writer_image_space_insufficient");
    assert_eq!(f.env.meta.names(), before);
    assert_eq!(f.ledger()["reservations"], charges);
    samples.push(sample(start, "retained_charge_refusal", &f.root));
    fs::remove_file(&filler).unwrap();
    samples.push(sample(start, "pressure_released", &f.root));
    let (retry, _) = restore().unwrap();
    assert_eq!(retry.nonce.hex(), hex(0x63));
    assert_eq!(hash_file(&retry.attempt.database()).unwrap(), original);
    assert_eq!(hash_file(&retained).unwrap(), original);
    assert_eq!(hash_file(&partial).unwrap(), partial_hash);
    assert_eq!(f.ledger()["reservations"], charges);
    assert_eq!((f.env.pins(), f.puts()), (0, 0));
    assert_eq!(f.store.read().unwrap(), observed);
    samples.push(sample(start, "retry_restored", &f.root));

    // Claim the fresh restore with the old charge still outstanding, then
    // consume real blocks while publishing its baseline.
    let retry_sequence = retry.sequence;
    authority.image = Some(retry);
    let (path, state) = authority.image_paths().unwrap();
    let mut db = crate::Database::open_encrypted(&path, &key).unwrap();
    db.set_durability(crate::Durability::Full).unwrap();
    let service = Service::try_new_with_encryption_key(db, key)
        .unwrap()
        .with_archive_before_ack()
        .unwrap()
        .with_serve_mode(ServeMode::Writer)
        .unwrap()
        .with_writer_authority(authority)
        .unwrap();
    samples.push(sample(start, "claimed", &f.root));
    let write = publication_peak(original.1, service.writer_fence.budget().unwrap().bytes).unwrap();
    let write_free = write.additional_bytes + reserve + charge;
    let leave = (write_free - 1) / BLOCK * BLOCK;
    f.env.meta.hook(Op::Put, AUTHORITY, move || {
        occupy(&filler, leave);
    });
    let options = archive_options(&f, &path, &state);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let error = rt
        .block_on(crate::server::configure_then_bind::<(), _>(
            service.clone(),
            options,
            || async { panic!("bound without first-write space") },
        ))
        .err()
        .unwrap();
    refused(&error.to_string(), "writer_image_space_insufficient");
    let head = f.record().head.unwrap();
    assert_eq!((head.epoch, head.sequence), (2, retry_sequence));
    assert!(!service.writer_fence.ready());
    assert!(free() <= leave);
    assert_eq!(f.ledger()["reservations"], charges);
    assert_eq!(hash_file(&partial).unwrap(), partial_hash);
    samples.push(sample(start, "first_write_refused", &f.root));
    rt.block_on(service.close()).unwrap();
    println!(
        "VLITE_CAPACITY {}",
        json!({
            "database_bytes":plan.database, "tail_bytes":plan.segments,
            "required_bytes":required, "reserve_bytes":reserve, "samples":samples,
            "partial_bytes":partial_hash.1, "retry_sequence":retry_sequence,
            "first_write_required_free_bytes":write_free, "baseline_sequence":head.sequence,
            "retained_charge_bytes":charge, "quarantine_complete":false
        })
    );
}

async fn serving_pressure(
    f: &Fixture,
    service: Service,
    router: axum::Router,
    start: Instant,
    samples: &mut Vec<Value>,
) -> u64 {
    let attempt = service.writer_attempt.as_ref().unwrap();
    let saved = hash_file(&attempt.database).unwrap();
    let confirmed = f.store.read().unwrap();
    let ledger = f.ledger();
    let competitor = Path::new(MOUNT).join("competitor.bin");
    occupy(&competitor, BLOCK);
    let (status, _, body) = call(&router, "PUT", "/v1/vectors/4", VECTOR).await;
    assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(body["error"]["code"], "writer_image_space_insufficient");
    assert_eq!(sequence(&service), 3);
    assert_eq!(hash_file(&attempt.database).unwrap(), saved);
    assert_eq!(f.store.read().unwrap(), confirmed);
    assert_eq!(f.ledger(), ledger);
    assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
    samples.push(sample(start, "precommit_refused", &f.root));
    fs::remove_file(&competitor).unwrap();

    // The first state replacement in archive_cycle follows the group's
    // durable local commit, before any checkpoint upload or head CAS.
    const RUN: &str = "pressure-after-commit";
    const AT: Barrier = Barrier::BeforeBackupStateWrite;
    let site = service.writer_fence.barrier_site().unwrap();
    let _armed = Disarming::arm(RUN, &[AT], &site);
    let state = attempt.backup_state.join("state.json");
    let previous = hash_file(&state).unwrap();
    assert!(
        !tree(&attempt.backup_state)
            .iter()
            .any(|name| name.starts_with(".state.json."))
    );
    let pending = tokio::spawn({
        let router = router.clone();
        async move { call(&router, "PUT", "/v1/vectors/4", VECTOR).await }
    });
    wait_arrival_async(RUN, AT, &site).await;
    let unconfirmed = sequence(&service);
    assert_eq!(unconfirmed, 4);
    assert!(hash_file(&attempt.database).unwrap().1 > saved.1);
    assert!(service.writer_fence.admit_read().is_err());
    assert!(service.writer_fence.admit_mutation().is_err());
    assert_eq!(f.store.read().unwrap(), confirmed);
    occupy(&competitor, 0);
    samples.push(sample(start, "postcommit_full", &f.root));
    release_async(RUN, AT, &site).await;
    let (status, _, body) = pending.await.unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "write_outcome_unknown");
    assert_eq!(free(), 0);
    assert_eq!(hash_file(&state).unwrap(), previous);
    assert!(tree(&attempt.backup_state).iter().any(|name| {
        name.starts_with(".state.json.")
            && name.ends_with(".tmp")
            && fs::metadata(attempt.backup_state.join(name)).unwrap().len() == 0
    }));
    fs::remove_file(&competitor).unwrap();
    assert!(*service.writer_stop_signal().unwrap().borrow());
    for (method, route, body) in [
        ("GET", "/ready", ""),
        ("GET", "/v1/vectors/4", ""),
        ("PUT", "/v1/vectors/4", VECTOR),
    ] {
        assert_eq!(
            call(&router, method, route, body).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(sequence(&service), unconfirmed);
    assert_eq!(f.store.read().unwrap(), confirmed);
    samples.push(sample(start, "writer_stopped", &f.root));
    service.close().await.unwrap();
    unconfirmed
}

#[test]
#[ignore = "requires the bounded Docker runtime in tests/ha_encrypted_capacity.py"]
fn encrypted_writer_with_repeated_rollover() {
    use crate::server::cloud_backup::AuthMode;
    let start = Instant::now();
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let f = fixture(&key);
    held(&f.env.meta, PREFIX, true);
    let mut policy = f.policy(BUDGET);
    policy.target.endpoint = None;
    policy.target.auth = AuthMode::ManagedIdentity;
    policy.target.client_id = Some("01234567-89ab-cdef-0123-456789abcdef".into());
    policy.validate().unwrap();
    let mut samples = vec![];
    exercise_transferred_writer(
        f.env.sets.clone(),
        policy,
        key,
        |_| None,
        || {},
        |_, service, _, put, snapshot| {
            let attempt = service.writer_attempt.as_ref().unwrap();
            let db = &attempt.database;
            let dir = db.parent().unwrap();
            let mut record = |stage: &str, seq: u64| {
                let mut row = sample(start, stage, dir);
                let stat = fs::metadata(db).unwrap();
                row["database_bytes"] = json!(stat.len());
                row["database_allocated_bytes"] = json!(stat.blocks() * 512);
                row["journal_allocated_bytes"] =
                    json!(image::capacity::measure(&dir.join("work")).unwrap().used);
                row["staging_allocated_bytes"] = json!(
                    image::capacity::measure(&attempt.backup_state.join("staging"))
                        .unwrap()
                        .used
                );
                row["sequence"] = json!(seq);
                samples.push(row);
            };
            record("first_ack", 3);
            for seq in 4..=19 {
                assert_eq!(put(1.0 / seq as f32), seq);
                record("ack", seq);
                if (seq - 3) % 4 == 0 {
                    assert_eq!(snapshot().sequence, seq);
                    record("rollover", seq);
                }
            }
        },
        |_| {},
    );
    assert_eq!(f.record().head.unwrap().sequence, 19);
    assert_eq!(f.env.pins(), 0);
    println!(
        "VLITE_CAPACITY {}",
        json!({"samples":samples, "recovered_sequence":19})
    );
}

fn vector(id: u64) -> Vec<f32> {
    let mut values = vec![id as f32, 1.0];
    values.extend((2..64).map(|j| (id % j) as f32));
    values
}

async fn search(router: &axum::Router, mode: &str, id: u64, count: u64) {
    let mut query = json!({"vector":vector(id), "mode":mode, "k":3});
    if mode != "exact" {
        query["ef_search"] = json!(100);
    }
    let (status, _, body) = call(router, "POST", "/v1/search", &query.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{}", body["error"]["code"]);
    let hits = body["hits"].as_array().unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for hit in hits {
        let result = hit["id"].as_str().unwrap().parse::<u64>().unwrap();
        assert!((1..=count).contains(&result) && ids.insert(result));
    }
    assert_eq!(ids.len(), 3);
    if mode == "exact" {
        assert_eq!(hits[0]["id"], id.to_string());
        assert_eq!(hits[0]["distance"].as_f64(), Some(0.0));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires two separate bounded Docker mounts in tests/ha_encrypted_capacity.py"]
async fn encrypted_writer_rebuilds_search_after_checkpoint_recovery() {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    const ROWS: u64 = 32_000;
    const BATCH: u64 = 500;
    const TAIL: u64 = 5;
    let start = Instant::now();
    let first = Path::new(MOUNT);
    let second = Path::new("/replacement");
    empty_pressure_mount(first);
    empty_pressure_mount(second);
    assert_ne!(
        fs::metadata(first).unwrap().dev(),
        fs::metadata(second).unwrap().dev()
    );
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let mut f = Fixture::encrypted_seed(&key, 64, None, |db| {
        for batch in 0..ROWS / BATCH {
            let operations: Vec<_> = (batch * BATCH + 1..=batch * BATCH + BATCH)
                .map(|id| crate::Mutation::Put {
                    id,
                    vector: vector(id),
                    payload: id.to_le_bytes().repeat(8),
                })
                .collect();
            db.write_batch(&operations).unwrap();
        }
    });
    f.root = first.join("writer-images");
    image::validate_root(&f.root).unwrap();
    let measurement =
        image::probe::command(&["--writer-image-root".into(), f.root.clone().into()]).unwrap();
    let baseline = hash_file(&f.env.dir.path().join("encrypted-snapshot.vlite")).unwrap();
    f.edit_capacity(|file| {
        file["platform"] = measurement["platform"].clone();
        file["measurement_sha256"] = json!(sha_hex(&serde_json::to_vec(&measurement).unwrap()));
        file["budget_bytes"] = json!(LIMIT - 8 * MIB);
        file["overhead_bytes"] = json!(2 * MIB);
        file["free_reserve_bytes"] = json!(8 * MIB);
        file["restore_envelope"] = json!(ClaimedAttempt::trial_envelope(
            baseline.1,
            0,
            BUDGET.unwrap().1
        ));
    });
    let file = CapacityFile::load(&f.capacity).unwrap();
    let mut samples = vec![sample(start, "seed", &f.root)];
    let authority = restore_native(&f, &key, &file);
    let (path, _) = authority.image_paths().unwrap();
    assert_eq!(hash_file(&path).unwrap(), baseline);
    samples.push(sample(start, "restored", &f.root));
    let (service, router) = start_synchronous(&f, authority, &key, true).await;
    assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
    let initial = f.record().head.unwrap();
    assert_eq!((initial.epoch, initial.sequence), (2, ROWS / BATCH));
    samples.push(sample(start, "ready", &f.root));
    search(&router, "exact", ROWS / 2, ROWS).await;
    search(&router, "approximate", ROWS / 2, ROWS).await;
    samples.push(sample(start, "indexed", &f.root));
    for n in 1..=TAIL {
        let id = ROWS + n;
        let body = json!({"vector":vector(id), "payload_base64":BASE64_STANDARD.encode(id.to_le_bytes().repeat(8))});
        let (status, _, result) = call(
            &router,
            "PUT",
            &format!("/v1/vectors/{id}"),
            &body.to_string(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::NO_CONTENT,
            "{}",
            result["error"]["code"]
        );
        let head = f.record().head.unwrap();
        assert_eq!(head.set_id, initial.set_id);
        assert!(head.index_sha256.is_some());
        assert_eq!(head.sequence, initial.sequence + n);
        samples.push(sample(start, "ack", &f.root));
    }
    let before = f.store.read().unwrap();
    let head = before.record.head.as_ref().unwrap();
    let plan = f.env.sets.restore_plan_with_key(head, Some(&key)).unwrap();
    assert!(plan.segments > 0);
    let acknowledged = hash_file(&path).unwrap();
    assert_eq!(f.ledger()["reservations"], json!([]));
    service.close().await.unwrap();
    drop(router);
    drop(service);
    f.store
        .prepare_transfer(&before, 2, &before.record.revision)
        .unwrap();
    empty_pressure_mount(second);
    f.root = second.join("writer-images");
    let authority = restore_native(&f, &key, &file);
    let (replacement, _) = authority.image_paths().unwrap();
    assert_eq!(hash_file(&replacement).unwrap(), acknowledged);
    assert!(crate::Database::open_read_only(&replacement).is_err());
    samples.push(sample(start, "replayed", &f.root));
    let (service, router) = start_synchronous(&f, authority, &key, true).await;
    assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
    let fresh = f.record().head.unwrap();
    assert_eq!((fresh.epoch, fresh.sequence), (3, head.sequence));
    assert_ne!(fresh.set_id, initial.set_id);
    assert!(fresh.index_sha256.is_none());
    samples.push(sample(start, "replacement_ready", &f.root));
    {
        let owner = service.database.read().unwrap();
        let db = owner.as_ref().unwrap();
        assert_eq!(db.len(), (ROWS + TAIL) as usize);
        for id in 1..=ROWS + TAIL {
            let record = db.get(id).unwrap().unwrap();
            assert_eq!(record.vector, vector(id));
            assert_eq!(record.payload, id.to_le_bytes().repeat(8));
        }
    }
    search(&router, "exact", ROWS + TAIL, ROWS + TAIL).await;
    let cold =
        json!({"vector":vector(ROWS / 2), "mode":"approximate_ready", "k":3, "ef_search":100});
    let (status, _, body) = call(&router, "POST", "/v1/search", &cold.to_string()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "index_not_ready");
    search(&router, "approximate", ROWS / 2, ROWS + TAIL).await;
    search(&router, "approximate_ready", ROWS / 2, ROWS + TAIL).await;
    samples.push(sample(start, "replacement_indexed", &f.root));
    assert_eq!(f.record().head.unwrap(), fresh);
    assert_eq!(hash_file(&path).unwrap(), acknowledged);
    assert_eq!(hash_file(&replacement).unwrap(), acknowledged);
    assert_eq!(f.ledger()["reservations"], json!([]));
    assert_eq!(f.env.pins(), 0);
    service.close().await.unwrap();
    println!(
        "VLITE_CAPACITY {}",
        json!({"samples":samples, "baseline_bytes":baseline.1, "segment_bytes":plan.segments,
            "restored_bytes":acknowledged.1, "records":ROWS + TAIL, "acknowledged_sequence":head.sequence,
            "recovered_epoch":fresh.epoch, "recovered_sequence":fresh.sequence})
    );
}
