//! DD-009 S2a: root validation, the attempt layout, the attempt nonce and the
//! witnesses. Flow tests need a root that validates: Linux, or the test-only
//! `ha-fault-barriers` feature on other platforms.

use std::path::Path;

use serde_json::{Value, json};

use super::root::validate_root;
use super::witness::{
    BaseRef, IMAGE_SCHEMA, INTENT_SCHEMA, QUARANTINE_SCHEMA, RECEIPT_SCHEMA, Witness, decode,
    encode, read,
};
use super::*;

const INSTALL: &str = "0123456789abcdef";
const SCOPE: &str = "tenant-a";
const LINEAGE: &str = "00000000000000aa";

fn target() -> crate::server::cloud_backup::Target {
    serde_json::from_value(json!({"account":"vlitebackup","container":"vlite-data",
        "coordination_container":"vlite-meta","prefix":"vlite/prod/"}))
    .unwrap()
}

fn record(nonce: [u8; 16]) -> AttemptRecord {
    AttemptRecord {
        installation_id: INSTALL.into(),
        scope_id: SCOPE.into(),
        lineage: LINEAGE.into(),
        target: target(),
        epoch: 2,
        nonce: AttemptNonce::new(nonce).hex(),
        revision: "b".repeat(32),
        etag: "\"0x8DCAFE\"".into(),
        base: BaseRef {
            set_id: "20261202T000000Z-0123456789abcdef".into(),
            epoch: 1,
            sequence: 4,
            manifest_sha256: "c".repeat(64),
        },
    }
}

fn restored() -> Restored {
    Restored {
        commits: 4,
        bytes: 4096,
        database_sha256: "d".repeat(64),
    }
}

fn claim(epoch: u64) -> Claim {
    Claim {
        writer_id: "e".repeat(32),
        epoch,
        revision: "f".repeat(32),
    }
}

fn hex_of(byte: u8) -> String {
    format!("{byte:02x}").repeat(16)
}

/// Every path under `dir`, relative and `/`-separated, sorted.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
            if entry.file_type().unwrap().is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// A root created and validated under a fresh private temporary directory.
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
fn fresh_root() -> (tempfile::TempDir, Root) {
    let parent = tempfile::tempdir().unwrap();
    let root = validate_root(&parent.path().join("writer-images")).unwrap();
    (parent, root)
}

/// DD-009 S2 section 4: 16 random bytes, redrawn while all zero.
#[test]
fn attempt_nonce_redraws_an_all_zero_draw() {
    let mut draws = [[0u8; 16], [0; 16], [0x11; 16]].into_iter();
    let mut count = 0;
    let nonce = draw_nonce(&mut |bytes| {
        count += 1;
        *bytes = draws.next().unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(nonce.hex(), hex_of(0x11));
    assert_eq!(count, 3);
    let mut count = 0;
    let error = draw_nonce(&mut |bytes| {
        count += 1;
        *bytes = [0; 16];
        Ok(())
    })
    .unwrap_err();
    assert!(error.starts_with("internal_error: "), "{error}");
    assert_eq!(count, NONCE_DRAWS);
    let error = draw_nonce(&mut |_| Err("no entropy".into())).unwrap_err();
    assert!(error.starts_with("internal_error: "), "{error}");
    // A queued draw passes the same check.
    queue_nonce([0; 16]);
    queue_nonce([0x22; 16]);
    assert_eq!(new_nonce().unwrap().hex(), hex_of(0x22));
    let (first, second) = (new_nonce().unwrap(), new_nonce().unwrap());
    assert_ne!(first, second);
    assert_ne!(first.hex(), "0".repeat(32));
}

/// DD-009 S2 section 7: every witness round-trips and decodes strictly.
#[test]
fn witnesses_round_trip_and_refuse_malformed_documents() {
    // A refused change: why, and the edit to a valid document.
    type Case<'a> = (&'a str, &'a dyn Fn(&mut Value));
    fn refuses<T: Witness>(value: &Value, why: &str, change: &dyn Fn(&mut Value)) {
        let mut changed = value.clone();
        change(&mut changed);
        let error = decode::<T>(&serde_json::to_vec(&changed).unwrap())
            .err()
            .unwrap_or_else(|| panic!("{why}: accepted"));
        assert!(error.starts_with("invalid_input: "), "{why}: {error}");
    }
    let image = Image {
        schema: IMAGE_SCHEMA.into(),
        attempt: record([4; 16]),
        stage: Stage::Restored,
        restored: Some(restored()),
        created_unix_ms: 1,
    };
    let bytes = encode(&image).unwrap();
    assert_eq!(decode::<Image>(&bytes).unwrap(), image);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let mut keys: Vec<_> = value["attempt"].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "base",
            "epoch",
            "etag",
            "installation_id",
            "lineage",
            "nonce",
            "revision",
            "scope_id",
            "target"
        ]
    );
    let attempt_cases: [Case; 15] = [
        ("unknown field", &|v| v["attempt"]["extra"] = json!(1)),
        ("zero nonce", &|v| {
            v["attempt"]["nonce"] = json!("0".repeat(32))
        }),
        ("short nonce", &|v| {
            v["attempt"]["nonce"] = json!("4".repeat(30))
        }),
        ("uppercase nonce", &|v| {
            v["attempt"]["nonce"] = json!("A".repeat(32))
        }),
        ("short lineage", &|v| {
            v["attempt"]["lineage"] = json!("00aa")
        }),
        ("bad scope", &|v| {
            v["attempt"]["scope_id"] = json!("tenant/a")
        }),
        ("empty installation", &|v| {
            v["attempt"]["installation_id"] = json!("")
        }),
        ("bad target", &|v| {
            v["attempt"]["target"]["account"] = json!("Bad")
        }),
        ("target with a key", &|v| {
            v["attempt"]["target"]["shared_key"] = json!("secret")
        }),
        ("bad revision", &|v| v["attempt"]["revision"] = json!("b")),
        ("empty etag", &|v| v["attempt"]["etag"] = json!("")),
        ("base at E", &|v| v["attempt"]["base"]["epoch"] = json!(2)),
        ("base epoch zero", &|v| {
            v["attempt"]["base"]["epoch"] = json!(0)
        }),
        ("bad set", &|v| {
            v["attempt"]["base"]["set_id"] = json!("set")
        }),
        ("bad manifest", &|v| {
            v["attempt"]["base"]["manifest_sha256"] = json!("c")
        }),
    ];
    for (why, change) in attempt_cases {
        refuses::<Image>(&value, why, change);
    }
    let image_cases: [Case; 6] = [
        ("unknown image field", &|v| v["extra"] = json!(1)),
        ("schema", &|v| v["schema"] = json!("vlite.writer-image/2")),
        ("restored without a restore", &|v| {
            v["restored"] = Value::Null
        }),
        ("restored commits differ from the base", &|v| {
            v["restored"]["commits"] = json!(5)
        }),
        ("an intent with a restore", &|v| {
            v["stage"] = json!("intent")
        }),
        ("unknown stage", &|v| v["stage"] = json!("serving")),
    ];
    for (why, change) in image_cases {
        refuses::<Image>(&value, why, change);
    }
    for (stage, restored) in [
        (Stage::Intent, None),
        (Stage::Claimed, Some(restored())),
        (Stage::Quarantined, None),
        (Stage::Quarantined, Some(restored())),
    ] {
        let image = Image {
            stage,
            restored,
            ..image.clone()
        };
        assert_eq!(decode::<Image>(&encode(&image).unwrap()).unwrap(), image);
    }

    let receipt = Receipt {
        schema: RECEIPT_SCHEMA.into(),
        attempt: record([4; 16]),
        writer_id: "e".repeat(32),
        claim_epoch: 2,
        claim_revision: "f".repeat(32),
        claimed_unix_ms: 2,
    };
    let value: Value = serde_json::from_slice(&encode(&receipt).unwrap()).unwrap();
    assert_eq!(
        decode::<Receipt>(&encode(&receipt).unwrap()).unwrap(),
        receipt
    );
    let receipt_cases: [Case; 4] = [
        ("claim at another epoch", &|v| v["claim_epoch"] = json!(3)),
        ("short writer", &|v| v["writer_id"] = json!("e")),
        ("bad claim revision", &|v| {
            v["claim_revision"] = json!("F".repeat(32))
        }),
        ("receipt schema", &|v| v["schema"] = json!(IMAGE_SCHEMA)),
    ];
    for (why, change) in receipt_cases {
        refuses::<Receipt>(&value, why, change);
    }

    let quarantine = Quarantine {
        schema: QUARANTINE_SCHEMA.into(),
        attempt: record([4; 16]),
        reason: "writer_authority_conflict".into(),
        stage: Stage::Restored,
        quarantined_unix_ms: 3,
    };
    let value: Value = serde_json::from_slice(&encode(&quarantine).unwrap()).unwrap();
    assert_eq!(
        decode::<Quarantine>(&encode(&quarantine).unwrap()).unwrap(),
        quarantine
    );
    let quarantine_cases: [Case; 3] = [
        ("quarantined stage reached", &|v| {
            v["stage"] = json!("quarantined")
        }),
        ("reason is not a code", &|v| {
            v["reason"] = json!("Lost claim")
        }),
        ("empty reason", &|v| v["reason"] = json!("")),
    ];
    for (why, change) in quarantine_cases {
        refuses::<Quarantine>(&value, why, change);
    }

    let intent = Intent {
        schema: INTENT_SCHEMA.into(),
        attempt: record([4; 16]),
        created_unix_ms: 4,
    };
    let value: Value = serde_json::from_slice(&encode(&intent).unwrap()).unwrap();
    assert_eq!(decode::<Intent>(&encode(&intent).unwrap()).unwrap(), intent);
    refuses::<Intent>(&value, "intent schema", &|v| {
        v["schema"] = json!(IMAGE_SCHEMA)
    });

    // An invalid witness is never written, and an oversized file never read.
    let mut zero = intent.clone();
    zero.attempt.nonce = "0".repeat(32);
    assert!(encode(&zero).unwrap_err().starts_with("internal_error: "));
    let dir = tempfile::tempdir().unwrap();
    let large = dir.path().join("image.json");
    std::fs::write(&large, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert!(
        read::<Image>(&large)
            .unwrap_err()
            .starts_with("invalid_input: ")
    );
}

/// DD-009 S2 section 8: free space below the requirement, or unmeasurable,
/// refuses with 507 `writer_image_space_insufficient`.
#[test]
fn free_space_check_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let under = dir.path().join("attempt");
    let refused = |free: Option<u64>, needed: u64| {
        inject_free_bytes(dir.path(), free);
        let error = check_space(&under, needed).unwrap_err();
        assert!(
            error.starts_with("writer_image_space_insufficient: "),
            "{free:?}: {error}"
        );
    };
    refused(None, 1);
    refused(None, 0);
    refused(Some(9), 10);
    refused(Some(0), 1);
    for (free, needed) in [(10, 10), (11, 10), (u64::MAX, u64::MAX), (0, 0)] {
        inject_free_bytes(dir.path(), Some(free));
        check_space(&under, needed).unwrap();
    }
    assert_eq!(space_error("full").status, StatusCode::INSUFFICIENT_STORAGE);
    // Without an injection the real measurement decides; it is unavailable
    // off Unix, which fails closed.
    let other = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    check_space(other.path(), 1).unwrap();
    #[cfg(not(unix))]
    assert!(
        check_space(other.path(), 1)
            .unwrap_err()
            .starts_with("writer_image_space_insufficient: ")
    );
}

/// DD-009 S2 section 4: the intent is written and synced before the attempt
/// directory is created, so an attempt directory without an intent is
/// foreign.
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
#[test]
fn attempt_registers_its_intent_before_creating_its_directory() {
    let (_parent, root) = fresh_root();
    let epoch = root
        .path()
        .join(fingerprint(INSTALL, SCOPE, LINEAGE))
        .join("e-00000000000000000002");
    // A foreign attempt directory (no intent) already holds the name.
    let occupied = epoch.join(format!("a-{}", hex_of(0x5a)));
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("foreign"), b"occupied").unwrap();
    let error = Attempt::allocate(&root, record([0x5a; 16]), 7)
        .err()
        .expect("a foreign directory is never adopted");
    assert!(
        error.starts_with("writer_image_attempt_exists: the attempt's directory already exists"),
        "{error}"
    );
    let intent: Intent = read(
        &epoch
            .join("intents")
            .join(format!("a-{}.json", hex_of(0x5a))),
    )
    .unwrap();
    assert_eq!(intent.attempt, record([0x5a; 16]));
    assert_eq!(intent.created_unix_ms, 7);
    assert_eq!(tree(&occupied), ["foreign"]);
    assert_eq!(
        std::fs::read(occupied.join("foreign")).unwrap(),
        b"occupied"
    );
}

/// DD-009 S2 section 4: the exact layout, owner-only, and it survives `Drop`
/// (no `TempDir`, nothing under the restore janitor's prefix).
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
#[test]
fn attempt_layout_is_exact_private_and_survives_drop() {
    let fp = fingerprint(INSTALL, SCOPE, LINEAGE);
    assert_eq!(
        fp,
        crate::server::cloud_backup::sha_hex(
            format!("{INSTALL}\u{0}{SCOPE}\u{0}{LINEAGE}").as_bytes()
        )
    );
    assert_ne!(fp, fingerprint(INSTALL, SCOPE, "00000000000000ab"));
    assert_ne!(fp, fingerprint(INSTALL, "tenant-b", LINEAGE));
    assert_ne!(fp, fingerprint("1123456789abcdef", SCOPE, LINEAGE));
    let (_parent, root) = fresh_root();
    let attempt = Attempt::allocate(&root, record([0x5a; 16]), 7).unwrap();
    let name = format!("a-{}", hex_of(0x5a));
    let epoch = format!("{fp}/e-00000000000000000002");
    let expected = root
        .path()
        .join(&fp)
        .join("e-00000000000000000002")
        .join(&name);
    assert_eq!(attempt.dir(), expected);
    assert_eq!(attempt.database(), expected.join("database.vlite"));
    assert_eq!(attempt.download(), expected.join("download"));
    assert_eq!(attempt.backup_state(), expected.join("backup-state"));
    assert_eq!(attempt.stage(), Stage::Intent);
    assert_eq!(attempt.record(), &record([0x5a; 16]));
    assert_eq!(
        tree(root.path()),
        [
            fp.clone(),
            epoch.clone(),
            format!("{epoch}/{name}"),
            format!("{epoch}/{name}/image.json"),
            format!("{epoch}/intents"),
            format!("{epoch}/intents/{name}.json"),
        ]
    );
    let image: Image = read(&expected.join("image.json")).unwrap();
    assert_eq!(
        image,
        Image {
            schema: IMAGE_SCHEMA.into(),
            attempt: record([0x5a; 16]),
            stage: Stage::Intent,
            restored: None,
            created_unix_ms: 7,
        }
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = |path: &str| std::fs::metadata(root.path().join(path)).unwrap().mode() & 0o777;
        for dir in [
            fp.clone(),
            epoch.clone(),
            format!("{epoch}/{name}"),
            format!("{epoch}/intents"),
        ] {
            assert_eq!(mode(&dir), 0o700, "{dir}");
        }
        for file in [
            format!("{epoch}/{name}/image.json"),
            format!("{epoch}/intents/{name}.json"),
        ] {
            assert_eq!(mode(&file), 0o600, "{file}");
        }
    }
    let path = root.path().to_path_buf();
    drop(attempt);
    drop(root);
    assert!(expected.join("image.json").is_file());
    assert!(!path.to_string_lossy().contains(".vlite-cloud-restore-"));
}

/// DD-009 S2 section 4: every allocation is a new attempt; an existing one
/// (or its intent) is never reused or overwritten.
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
#[test]
fn every_allocation_is_a_new_attempt_and_never_reuses_one() {
    let (_parent, root) = fresh_root();
    let first = Attempt::allocate(&root, record([1; 16]), 1).unwrap();
    let files = |dir: &Path| {
        tree(dir)
            .into_iter()
            .map(|path| (std::fs::read(dir.join(&path)).ok(), path))
            .collect::<Vec<_>>()
    };
    let before = files(root.path());
    let second = Attempt::allocate(&root, record([2; 16]), 2).unwrap();
    assert_ne!(first.dir(), second.dir());
    assert_eq!(first.dir().parent(), second.dir().parent());
    let after = files(root.path());
    for entry in &before {
        assert!(after.contains(entry), "{entry:?} changed");
    }
    // The same nonce again is refused and changes nothing.
    let error = Attempt::allocate(&root, record([1; 16]), 3).err().unwrap();
    assert!(
        error.starts_with("writer_image_attempt_exists: the attempt's intent already exists"),
        "{error}"
    );
    assert_eq!(files(root.path()), after);
}

/// DD-009 S2 section 7: `image.json` advances with the stage, the receipt is
/// encoded once and written once after a claim (decision 26 I-1: exactly its
/// bytes), and quarantine records the reason code and the stage reached and
/// is final.
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
#[test]
fn image_advances_and_quarantine_records_the_reason_and_stage() {
    let (_parent, root) = fresh_root();
    let mut attempt = Attempt::allocate(&root, record([3; 16]), 1).unwrap();
    let image = |attempt: &Attempt| read::<Image>(&attempt.dir().join("image.json")).unwrap();
    assert!(
        attempt.receipt(&claim(2), 2).is_err(),
        "claimed before restore"
    );
    assert!(!attempt.dir().join("receipt.json").exists());
    attempt.restored(restored()).unwrap();
    assert_eq!(image(&attempt).stage, Stage::Restored);
    assert_eq!(image(&attempt).restored, Some(restored()));
    assert!(attempt.restored(restored()).is_err(), "restored twice");
    assert!(attempt.receipt(&claim(3), 2).is_err(), "claim at another E");
    let mut other = Attempt::allocate(&root, record([5; 16]), 1).unwrap();
    other.restored(restored()).unwrap();
    let foreign = other.receipt(&claim(2), 2).unwrap();
    assert!(
        attempt.claimed(&foreign).is_err(),
        "another attempt's receipt"
    );
    assert_eq!(attempt.stage(), Stage::Restored);
    assert!(!attempt.dir().join("receipt.json").exists());
    let encoded = attempt.receipt(&claim(2), 2).unwrap();
    attempt.claimed(&encoded).unwrap();
    assert_eq!(attempt.stage(), Stage::Claimed);
    assert_eq!(image(&attempt).stage, Stage::Claimed);
    let receipt: Receipt = read(&attempt.dir().join("receipt.json")).unwrap();
    assert_eq!(
        receipt,
        Receipt {
            schema: RECEIPT_SCHEMA.into(),
            attempt: record([3; 16]),
            writer_id: "e".repeat(32),
            claim_epoch: 2,
            claim_revision: "f".repeat(32),
            claimed_unix_ms: 2,
        }
    );
    let receipt_bytes = std::fs::read(attempt.dir().join("receipt.json")).unwrap();
    assert_eq!(receipt_bytes, encoded.bytes());
    assert_eq!(decode_claim_receipt(encoded.bytes()), Ok(receipt));
    assert!(attempt.receipt(&claim(2), 3).is_err(), "claimed twice");
    assert!(attempt.claimed(&encoded).is_err(), "recorded twice");
    assert_eq!(
        std::fs::read(attempt.dir().join("receipt.json")).unwrap(),
        receipt_bytes
    );
    let error = attempt.quarantine("writer_authority_unavailable: lost".into(), 4);
    assert_eq!(error, "writer_authority_unavailable: lost");
    let quarantine: Quarantine = read(&attempt.dir().join("quarantine.json")).unwrap();
    assert_eq!(quarantine.reason, "writer_authority_unavailable");
    assert_eq!(quarantine.stage, Stage::Claimed);
    assert_eq!(quarantine.attempt, record([3; 16]));
    assert_eq!(quarantine.quarantined_unix_ms, 4);
    assert_eq!(image(&attempt).stage, Stage::Quarantined);
    assert_eq!(image(&attempt).restored, Some(restored()));
    // Quarantine is final: nothing changes afterwards.
    let quarantined = std::fs::read(attempt.dir().join("quarantine.json")).unwrap();
    assert_eq!(attempt.quarantine("other: later".into(), 5), "other: later");
    assert_eq!(
        std::fs::read(attempt.dir().join("quarantine.json")).unwrap(),
        quarantined
    );
    assert!(attempt.restored(restored()).is_err());
    assert!(attempt.receipt(&claim(2), 6).is_err());
    assert!(attempt.claimed(&encoded).is_err());
    assert_eq!(attempt.stage(), Stage::Quarantined);

    let mut early = Attempt::allocate(&root, record([4; 16]), 1).unwrap();
    assert_eq!(
        early.quarantine("not a code".into(), 2),
        "not a code",
        "the error is returned unchanged"
    );
    let quarantine: Quarantine = read(&early.dir().join("quarantine.json")).unwrap();
    assert_eq!(quarantine.reason, "internal_error");
    assert_eq!(quarantine.stage, Stage::Intent);
    assert_eq!(image(&early).restored, None);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;
    use crate::server::cloud_recovery::{
        CIFS_SUPER_MAGIC, NFS_SUPER_MAGIC, SMB_SUPER_MAGIC, SMB2_SUPER_MAGIC,
        clear_simulated_file_system, simulate_file_system,
    };
    use crate::server::writer_authority::image::root::EUID;

    fn refused(path: &Path, why: &str) {
        let error = validate_root(path)
            .err()
            .unwrap_or_else(|| panic!("{why}: accepted"));
        assert!(
            error.starts_with("writer_image_root_unverified: "),
            "{why}: {error}"
        );
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    /// DD-009 S2 section 5: an absent root is created owner-only; an existing
    /// valid root is accepted as it is (never changed); a missing parent is
    /// never created.
    #[test]
    fn root_is_created_owner_only_and_never_changed() {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("writer-images");
        let root = validate_root(&path).unwrap();
        assert_eq!(root.path(), path);
        assert_eq!(mode(&path), 0o700);
        drop(root);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o500)).unwrap();
        validate_root(&path).unwrap();
        assert_eq!(mode(&path), 0o500, "the root is never changed");
        let missing = parent.path().join("missing");
        refused(&missing.join("writer-images"), "missing parent");
        assert!(!missing.exists());
    }

    /// DD-009 S2 section 5 (decision 11): links, non-directories, foreign
    /// owners, any group or other access, and SMB/CIFS, NFS or unidentified
    /// file systems are refused, and nothing is created inside a refused root.
    #[test]
    fn root_refuses_links_files_foreign_owners_shared_modes_and_network_file_systems() {
        let parent = tempfile::tempdir().unwrap();
        let real = parent.path().join("real");
        validate_root(&real).unwrap();
        let link = parent.path().join("link");
        symlink(&real, &link).unwrap();
        refused(&link, "a link to a valid root");
        let dangling = parent.path().join("dangling");
        symlink(parent.path().join("nowhere"), &dangling).unwrap();
        refused(&dangling, "a dangling link");
        assert!(!parent.path().join("nowhere").exists());
        // Decision 11: the parent must be a real directory; nothing is
        // created through a linked one.
        let linked_target = parent.path().join("linked-target");
        std::fs::create_dir(&linked_target).unwrap();
        let linked_parent = parent.path().join("linked-parent");
        symlink(&linked_target, &linked_parent).unwrap();
        refused(&linked_parent.join("writer-images"), "a linked parent");
        assert_eq!(tree(&linked_target), Vec::<String>::new());
        // Owner-only, so only the directory check refuses it.
        let file = parent.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        refused(&file, "an owner-only file");
        for shared in [
            0o710, 0o720, 0o740, 0o701, 0o702, 0o704, 0o750, 0o755, 0o777,
        ] {
            let dir = parent.path().join(format!("mode-{shared:o}"));
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(shared)).unwrap();
            refused(&dir, &format!("mode {shared:o}"));
            assert_eq!(mode(&dir), shared, "the root is never changed");
        }
        // SAFETY: geteuid has no preconditions.
        let euid = unsafe { libc::geteuid() };
        assert_eq!(std::fs::metadata(&real).unwrap().uid(), euid);
        EUID.with(|uid| uid.set(Some(euid.wrapping_add(1))));
        let foreign = validate_root(&real);
        EUID.with(|uid| uid.set(None));
        let error = foreign.err().expect("a foreign owner");
        assert!(
            error.starts_with("writer_image_root_unverified: "),
            "{error}"
        );
        for (magic, why) in [
            (CIFS_SUPER_MAGIC, "SMB/CIFS"),
            (SMB2_SUPER_MAGIC, "SMB2"),
            (SMB_SUPER_MAGIC, "SMB"),
            (NFS_SUPER_MAGIC, "NFS"),
        ] {
            simulate_file_system(move |_| Some(Ok(magic)));
            let outcome = validate_root(&real);
            clear_simulated_file_system();
            let error = outcome.err().unwrap_or_else(|| panic!("{why}: accepted"));
            assert!(
                error.starts_with("writer_image_root_unverified: "),
                "{why}: {error}"
            );
        }
        simulate_file_system(|_| Some(Err(std::io::Error::other("statfs failed"))));
        let unidentified = validate_root(&real);
        clear_simulated_file_system();
        assert!(unidentified.is_err(), "an unidentified file system");
        const EXT4_SUPER_MAGIC: u32 = 0xEF53;
        simulate_file_system(|_| Some(Ok(EXT4_SUPER_MAGIC)));
        let local = validate_root(&real);
        clear_simulated_file_system();
        local.unwrap();
        assert_eq!(tree(&real), Vec::<String>::new());
    }
}

/// DD-009 S2 section 5 (decision 11): default and release builds off Linux
/// refuse every root and create nothing.
#[cfg(all(not(target_os = "linux"), not(feature = "ha-fault-barriers")))]
#[test]
fn default_build_off_linux_refuses_every_root() {
    let parent = tempfile::tempdir().unwrap();
    let absent = parent.path().join("writer-images");
    let existing = parent.path().join("existing");
    std::fs::create_dir(&existing).unwrap();
    for path in [&absent, &existing] {
        let error = validate_root(path).err().expect("refused");
        assert!(
            error.starts_with("writer_image_root_unverified: "),
            "{error}"
        );
    }
    assert!(!absent.exists());
}

/// DD-009 S2 section 5: the test-only degraded subset off Linux accepts only
/// a real local directory, checked before anything is created.
#[cfg(all(not(target_os = "linux"), feature = "ha-fault-barriers"))]
#[test]
fn degraded_root_off_linux_accepts_only_a_real_local_directory() {
    let refused = |path: &Path, why: &str| {
        let error = validate_root(path)
            .err()
            .unwrap_or_else(|| panic!("{why}: accepted"));
        assert!(
            error.starts_with("writer_image_root_unverified: "),
            "{why}: {error}"
        );
    };
    let parent = tempfile::tempdir().unwrap();
    let path = parent.path().join("writer-images");
    validate_root(&path).unwrap();
    assert!(path.is_dir());
    validate_root(&path).unwrap();
    let file = parent.path().join("file");
    std::fs::write(&file, b"x").unwrap();
    refused(&file, "a file");
    let missing = parent.path().join("missing");
    refused(&missing.join("writer-images"), "missing parent");
    assert!(!missing.exists());
    for network in [
        r"\\localhost\c$\vlite-s2-writer-images",
        r"\\?\UNC\localhost\c$\vlite-s2-writer-images",
        "//localhost/share/vlite-s2-writer-images",
    ] {
        refused(Path::new(network), network);
    }
    // Any `\\` prefix is refused, even a verbatim path to a local drive.
    #[cfg(windows)]
    {
        let verbatim = parent.path().join("verbatim");
        let text = format!(r"\\?\{}", std::path::absolute(&verbatim).unwrap().display());
        refused(Path::new(&text), "a verbatim path");
        assert!(!verbatim.exists());
    }
    #[cfg(windows)]
    {
        let link = parent.path().join("link");
        // Creating a directory link needs a privilege this account may lack.
        if std::os::windows::fs::symlink_dir(&path, &link).is_ok() {
            refused(&link, "a directory link");
        }
        // A junction needs no privilege: as a parent it is refused, and
        // nothing is created through it.
        let target = parent.path().join("junction-target");
        std::fs::create_dir(&target).unwrap();
        let junction = parent.path().join("junction-parent");
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&junction)
            .arg(&target)
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(made, "mklink /J failed");
        refused(&junction.join("writer-images"), "a junction parent");
        assert_eq!(tree(&target), Vec::<String>::new());
    }
}
