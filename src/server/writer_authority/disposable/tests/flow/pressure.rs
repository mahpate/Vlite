//! Native Linux allocation, not a fault-barrier injection or an ACA capacity approval.
use super::*;
use std::{fs, io::Read, os::unix::fs::MetadataExt, time::Instant};

const MIB: u64 = 1 << 20;
const LIMIT: u64 = 192 * MIB;
const BLOCK: u64 = 4096;
const MOUNT: &str = "/pressure";

fn fixture(key: &crate::EncryptionKey) -> Fixture {
    Fixture::encrypted_payloads(key, &vec![1; 1 << 20], Some(&vec![2; 1 << 18]))
}

fn sample(start: Instant, stage: &str, path: &Path) -> Value {
    let volume = image::probe::volume(path).unwrap();
    let usage = image::capacity::measure(path).unwrap();
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let bytes = |key: &str| {
        let line = status.lines().find(|s| s.starts_with(key)).unwrap();
        line.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            * 1024
    };
    let cgroup = |file: &str| {
        fs::read_to_string(Path::new("/sys/fs/cgroup").join(file))
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap()
    };
    json!({
        "stage":stage, "elapsed_us":start.elapsed().as_micros(),
        "volume_bytes":volume.total_bytes, "free_bytes":volume.available_bytes,
        "volume_inodes":volume.total_inodes, "free_inodes":volume.available_inodes,
        "allocated_bytes":usage.used, "used_inodes":usage.used_inodes.unwrap(),
        "rss_bytes":bytes("VmRSS:"), "hwm_bytes":bytes("VmHWM:"),
        "cgroup_bytes":cgroup("memory.current"), "cgroup_peak_bytes":cgroup("memory.peak")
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
    let start = Instant::now();
    let mount = Path::new(MOUNT);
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
            .any(|line| line.split_whitespace().nth(4) == Some(MOUNT)
                && line.contains(" - tmpfs tmpfs "))
    );
    assert_eq!(free(), LIMIT);
    assert!(tree(mount).is_empty());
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
    let peaks = ClaimedAttempt::startup_peaks(database, BUDGET.unwrap().1).unwrap();
    let required = peaks
        .iter()
        .map(|p| p.additional_bytes + database)
        .max()
        .unwrap();
    assert!(required > plan.needed());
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
        file["restore_envelope"]["additional_peak_bytes"] = json!(plan.needed());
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
        authority.restore_attempt(root, reopened, observed.clone(), base.clone())
    };
    let mut samples = vec![sample(start, "empty_ledger", &f.root)];
    let ledger = f.ledger();
    let before = f.env.meta.names();
    let filler = mount.join("pressure.bin");
    occupy(&filler, exact - BLOCK);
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
    image::queue_nonce([0x61; 16]);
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

    let release_to_threshold = || {
        let release = exact.checked_sub(free()).unwrap();
        let pressure = fs::OpenOptions::new().write(true).open(&filler).unwrap();
        pressure
            .set_len(
                pressure
                    .metadata()
                    .unwrap()
                    .len()
                    .checked_sub(release)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(free(), exact);
    };
    release_to_threshold();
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
    assert_eq!(volume.sample().unwrap().reserved, plan.needed());

    // The previously sufficient threshold must now include the failed
    // attempt's charge, even when a new startup reopens the ledger.
    release_to_threshold();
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
    let write_free = write.additional_bytes + reserve + plan.needed();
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
            "retained_charge_bytes":plan.needed(), "quarantine_complete":false
        })
    );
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
    );
    assert_eq!(f.record().head.unwrap().sequence, 19);
    assert_eq!(f.env.pins(), 0);
    println!(
        "VLITE_CAPACITY {}",
        json!({"samples":samples, "recovered_sequence":19})
    );
}
