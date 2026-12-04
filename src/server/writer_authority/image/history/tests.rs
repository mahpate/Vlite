//! DD-009 S2 slice C2c: the history's records, their publication and the
//! closed reader. Root-based registration needs a root that validates:
//! Linux, or the test-only `ha-fault-barriers` feature on other platforms.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::BaseRef;
use super::*;
use crate::server::{
    image_quarantine::{MeasurementProfile, Peak},
    writer_fence::attempt::AttemptNonce,
};

const INSTALL: &str = "0123456789abcdef";
const SCOPE: &str = "tenant-a";
const LINEAGE: &str = "00000000000000aa";
const BOOT: &str = "6f1d2c3b-4a59-4e8f-9a7b-0c1d2e3f4a5b";
const REPLICA: &str = "vlite--rev1-5d8f7c9b6-abcde";
const NOW: u64 = 1_764_720_000_000;

fn record(byte: u8) -> AttemptRecord {
    AttemptRecord {
        installation_id: INSTALL.into(),
        scope_id: SCOPE.into(),
        lineage: LINEAGE.into(),
        target: serde_json::from_value(json!({"account":"vlitebackup","container":"vlite-data",
            "coordination_container":"vlite-meta","prefix":"vlite/prod/"}))
        .unwrap(),
        epoch: 2,
        nonce: AttemptNonce::new([byte; 16]).hex(),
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

fn context() -> Context {
    Context {
        writer_profile: "disposable-v1".into(),
        incarnation: INSTALL.into(),
        scope: SCOPE.into(),
        lineage: LINEAGE.into(),
        store_prefix: "vlite/prod/".into(),
        measurement: Some(MeasurementProfile {
            measurement_profile_id: "s2-fixture.1".into(),
            capacity_profile_digest: "c".repeat(64),
        }),
    }
}

fn reservation() -> Reservation {
    Reservation {
        id: "d".repeat(32),
        sample_revision: 2,
        peak: Peak {
            additional_bytes: 1 << 32,
            inodes: 64,
        },
    }
}

fn provenance() -> Provenance {
    Provenance {
        process: Process::Linux {
            pid: 4242,
            start_ticks: 987_654,
            boot_id: BOOT.into(),
        },
        replica: Some(REPLICA.into()),
        binary_sha256: "e".repeat(64),
    }
}

fn registration_of(attempt: AttemptRecord, context: Context) -> Registration {
    Registration::new(
        attempt,
        context,
        &"a".repeat(32),
        &reservation(),
        &provenance(),
        NOW,
    )
}

fn registration(byte: u8) -> Registration {
    registration_of(record(byte), context())
}

fn nonce(byte: u8) -> String {
    AttemptNonce::new([byte; 16]).hex()
}

/// A fresh `<parent>/<fp>/e-<E:020>` of the fixture's lineage.
fn epoch_dir(parent: &Path, epoch: u64) -> PathBuf {
    let dir = parent
        .join(fingerprint(INSTALL, SCOPE, LINEAGE))
        .join(format!("e-{epoch:020}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Publishes `registration` in the history of `epoch`, as
/// `History::register` does in the epoch under a root.
fn register(epoch: &Path, registration: Registration) -> Result<History, String> {
    let bytes = encode(&registration)?;
    History::publish_registration(epoch, registration, &bytes)
}

/// The sorted entry names of `dir`; empty when it is absent.
fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn refused(error: &str, code: &str) {
    assert!(error.starts_with(&format!("{code}: ")), "{error}");
}

fn claim_request(byte: u8, requested: u64) -> ClaimRequest {
    ClaimRequest {
        schema: CLAIM_REQUEST_SCHEMA.into(),
        operation_id: format!("start-{}", nonce(byte)),
        nonce: nonce(byte),
        epoch: 2,
        revision: "b".repeat(32),
        etag: "\"0x8DCAFE\"".into(),
        requested_unix_ms: requested,
    }
}

/// Coordinator amendments 1 and 3: the registration's exact fields and
/// encoding; published whole by a no-replace rename out of staging; read
/// back by the closed reader with the claim request that extends it.
#[test]
fn a_registration_and_its_claim_request_are_published_whole_and_read_back() {
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    let registration = registration(0x11);
    let id = nonce(0x11);
    assert_eq!(
        serde_json::to_value(&registration).unwrap(),
        json!({
            "schema": "vlite.writer-image-history/1",
            "operation_id": format!("start-{id}"),
            "attempt": serde_json::to_value(record(0x11)).unwrap(),
            "child": format!("a-{id}"),
            "context": {"writer_profile": "disposable-v1", "incarnation": INSTALL,
                "scope": SCOPE, "lineage": LINEAGE, "store_prefix": "vlite/prod/",
                "measurement": {"measurement_profile_id": "s2-fixture.1",
                    "capacity_profile_digest": "c".repeat(64)}},
            "volume": "a".repeat(32),
            "reservation": {"id": "d".repeat(32), "sample_revision": 2,
                "additional_bytes": 1u64 << 32, "inodes": 64},
            "replica": REPLICA,
            "process": {"kind": "linux", "pid": 4242, "start_ticks": 987_654, "boot_id": BOOT},
            "binary_sha256": "e".repeat(64),
            "registered_unix_ms": NOW,
        })
    );
    let history = register(&epoch, registration.clone()).unwrap();
    assert_eq!(names(&epoch.join(HISTORY)), [format!("{id}.json")]);
    assert!(
        names(&epoch.join(STAGING)).is_empty(),
        "published by rename"
    );
    assert_eq!(
        std::fs::read(epoch.join(HISTORY).join(format!("{id}.json"))).unwrap(),
        serde_json::to_vec(&registration).unwrap()
    );
    assert_eq!(
        read(&epoch).unwrap(),
        [Registered {
            registration: registration.clone(),
            claim: None
        }]
    );
    history.request_claim(NOW + 1).unwrap();
    assert_eq!(
        names(&epoch.join(HISTORY)),
        [format!("{id}.claim.json"), format!("{id}.json")]
    );
    assert!(names(&epoch.join(STAGING)).is_empty());
    assert_eq!(
        read(&epoch).unwrap(),
        [Registered {
            registration,
            claim: Some(claim_request(0x11, NOW + 1)),
        }]
    );
}

/// Coordinator amendment 3: create-new and never replaced. A record already
/// published, or a staging name already taken, is
/// `writer_image_attempt_exists`, and what is there is kept unchanged.
#[test]
fn a_record_is_never_replaced_or_reopened() {
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    let history = register(&epoch, registration(0x12)).unwrap();
    let published = epoch.join(HISTORY).join(format!("{}.json", nonce(0x12)));
    let before = std::fs::read(&published).unwrap();
    let mut again = registration(0x12);
    again.registered_unix_ms += 1;
    let error = register(&epoch, again).err().unwrap();
    refused(&error, "writer_image_attempt_exists");
    assert_eq!(std::fs::read(&published).unwrap(), before);
    history.request_claim(NOW).unwrap();
    let claim = epoch
        .join(HISTORY)
        .join(format!("{}.claim.json", nonce(0x12)));
    let claimed = std::fs::read(&claim).unwrap();
    let error = history.request_claim(NOW + 1).unwrap_err();
    refused(&error, "writer_image_attempt_exists");
    assert_eq!(std::fs::read(&claim).unwrap(), claimed);
    // A staging name already taken: nothing is published for it.
    let staged = epoch.join(STAGING).join(format!("{}.json", nonce(0x13)));
    std::fs::write(&staged, b"planted").unwrap();
    let error = register(&epoch, registration(0x13)).err().unwrap();
    refused(&error, "writer_image_attempt_exists");
    assert_eq!(std::fs::read(&staged).unwrap(), b"planted");
    assert!(
        !epoch
            .join(HISTORY)
            .join(format!("{}.json", nonce(0x13)))
            .exists()
    );
}

/// Coordinator amendment 3: a record is read back byte for byte before the
/// step it precedes; one that reads back changed refuses.
#[test]
fn a_record_that_does_not_read_back_exactly_refuses() {
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    tamper_next_publication();
    let error = register(&epoch, registration(0x14)).err().unwrap();
    assert_eq!(
        error,
        "writer_authority_unavailable: the attempt's history registration did not read back exactly"
    );
    let history = register(&epoch, registration(0x15)).unwrap();
    tamper_next_publication();
    let error = history.request_claim(NOW).unwrap_err();
    assert_eq!(
        error,
        "writer_authority_unavailable: the attempt's claim request did not read back exactly"
    );
}

/// Builds a valid two-attempt history in a fresh epoch (0x21 claimed, 0x22
/// registered), applies `edit` to its `history/`, and reads it.
fn read_after(edit: impl FnOnce(&Path)) -> Evidence<Vec<Registered>> {
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    register(&epoch, registration(0x21))
        .unwrap()
        .request_claim(NOW)
        .unwrap();
    register(&epoch, registration(0x22)).unwrap();
    edit(&epoch.join(HISTORY));
    read(&epoch)
}

fn put(history: &Path, name: &str, bytes: &[u8]) {
    std::fs::write(history.join(name), bytes).unwrap();
}

fn invalid(result: Evidence<Vec<Registered>>, case: &str) {
    assert!(
        matches!(result, Err(Unknown::Invalid(_))),
        "{case}: {result:?}"
    );
}

/// Coordinator amendment 4: the reader is closed. Every entry is a whole
/// published record of this module's exact encoding, of its own name, epoch
/// and lineage, and every claim request extends its registration; anything
/// else is `Invalid`.
#[test]
fn the_reader_is_closed() {
    let roster = read_after(|_| {}).unwrap();
    assert_eq!(roster.len(), 2);
    assert_eq!(roster[0].registration, registration(0x21));
    assert_eq!(roster[0].claim, Some(claim_request(0x21, NOW)));
    assert_eq!(roster[1].registration, registration(0x22));
    assert_eq!(roster[1].claim, None);

    let encoded = |registration: &Registration| serde_json::to_vec(registration).unwrap();
    let mut value: Value = serde_json::to_value(registration(0x23)).unwrap();
    value["extra"] = json!(1);
    let unknown_field = serde_json::to_vec(&value).unwrap();
    let pretty = serde_json::to_vec_pretty(&registration(0x23)).unwrap();
    let mut oversized = encoded(&registration(0x23));
    oversized.resize(MAX_RECORD_BYTES as usize + 1, b' ');
    let mut other_epoch = record(0x23);
    other_epoch.epoch = 3;
    let mut other_lineage = record(0x23);
    other_lineage.lineage = "00000000000000bb".into();
    let mut lineage_context = context();
    lineage_context.lineage = "00000000000000bb".into();
    let mut schema = registration(0x23);
    schema.schema = "vlite.writer-image-history/2".into();
    let mut etag = claim_request(0x22, NOW);
    etag.etag = "\"0x8DBEEF\"".into();
    let n23 = nonce(0x23);
    let cases: Vec<(&str, String, Vec<u8>)> = vec![
        ("an unknown name", "notes.txt".into(), b"{}".to_vec()),
        (
            "an unpublished name",
            format!("{n23}.json.tmp"),
            encoded(&registration(0x23)),
        ),
        (
            "an uppercase nonce",
            format!("{}.json", nonce(0xab).to_uppercase()),
            encoded(&registration(0xab)),
        ),
        (
            "a zero nonce",
            format!("{}.json", "0".repeat(32)),
            b"{}".to_vec(),
        ),
        ("an unknown field", format!("{n23}.json"), unknown_field),
        ("another encoding", format!("{n23}.json"), pretty),
        (
            "an oversized record",
            format!("{n23}.json"),
            oversized.clone(),
        ),
        (
            "another attempt's record",
            format!("{}.json", nonce(0x24)),
            encoded(&registration(0x23)),
        ),
        (
            "another epoch's record",
            format!("{n23}.json"),
            encoded(&registration_of(other_epoch, context())),
        ),
        (
            "another lineage's record",
            format!("{n23}.json"),
            encoded(&registration_of(other_lineage, lineage_context)),
        ),
        ("another schema", format!("{n23}.json"), encoded(&schema)),
        (
            "a claim request without its registration",
            format!("{n23}.claim.json"),
            serde_json::to_vec(&claim_request(0x23, NOW)).unwrap(),
        ),
        (
            "a claim request that differs from its registration",
            format!("{}.claim.json", nonce(0x22)),
            serde_json::to_vec(&etag).unwrap(),
        ),
        (
            "a registration in a claim request's name",
            format!("{}.claim.json", nonce(0x22)),
            encoded(&registration(0x22)),
        ),
    ];
    for (case, name, bytes) in cases {
        invalid(read_after(|history| put(history, &name, &bytes)), case);
    }
    // Bounded before it is decoded: an oversized record is refused for its
    // size, never read whole.
    assert_eq!(
        read_after(|history| put(history, &format!("{n23}.json"), &oversized)),
        Err(Unknown::Invalid("attempt history record size"))
    );
    invalid(
        read_after(|history| std::fs::create_dir(history.join(format!("{n23}.json"))).unwrap()),
        "a directory",
    );
    #[cfg(unix)]
    invalid(
        read_after(|history| {
            let elsewhere = history.parent().unwrap().join("elsewhere.json");
            std::fs::write(&elsewhere, encoded(&registration(0x23))).unwrap();
            std::os::unix::fs::symlink(&elsewhere, history.join(format!("{n23}.json"))).unwrap();
        }),
        "a symbolic link",
    );
}

/// Coordinator amendment 4: an absent or unreadable history, or one in a
/// directory that names no epoch, is never an empty roster. Only an empty
/// `history/` is.
#[test]
fn an_absent_or_unreadable_history_is_never_an_empty_roster() {
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    assert_eq!(read(&epoch), Err(Unknown::Missing("attempt history")));
    std::fs::write(epoch.join(HISTORY), b"not a directory").unwrap();
    assert_eq!(read(&epoch), Err(Unknown::Unreadable("attempt history")));
    std::fs::remove_file(epoch.join(HISTORY)).unwrap();
    std::fs::create_dir(epoch.join(HISTORY)).unwrap();
    assert_eq!(read(&epoch), Ok(Vec::new()));
    // An absent directory is `Missing` only inside one that resolves: where
    // the directory above cannot be resolved (an absent `/proc` on Linux, or
    // here an absent parent of the root), nothing shows the history absent.
    let fp = fingerprint(INSTALL, SCOPE, LINEAGE);
    let epoch_name = "e-00000000000000000002";
    let absent_root = parent.path().join("absent-root");
    assert_eq!(
        read(&absent_root.join(&fp).join(epoch_name)),
        Err(Unknown::Missing("attempt history"))
    );
    let root_in_absent_dir = parent.path().join("absent").join("root");
    assert_eq!(
        read(&root_in_absent_dir.join(&fp).join(epoch_name)),
        Err(Unknown::Unreadable("attempt history"))
    );
    let misnamed = parent.path().join("e-2");
    std::fs::create_dir_all(misnamed.join(HISTORY)).unwrap();
    assert_eq!(
        read(&misnamed),
        Err(Unknown::Invalid("attempt history location"))
    );
    // A record of another epoch directory: the name binds the epoch.
    let third = epoch_dir(parent.path(), 3);
    std::fs::create_dir(third.join(HISTORY)).unwrap();
    put(
        &third.join(HISTORY),
        &format!("{}.json", nonce(0x25)),
        &serde_json::to_vec(&registration(0x25)).unwrap(),
    );
    assert!(matches!(read(&third), Err(Unknown::Invalid(_))));
}

/// Links `link` to the directory `target`: a symbolic link on Unix, and on
/// Windows a junction, a reparse point that needs no privilege.
#[cfg(any(unix, windows))]
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

/// Removes a link [`link_dir`] made, never its target.
#[cfg(any(unix, windows))]
fn unlink_dir(link: &Path) {
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
}

/// Pool review 5f67da02 F1: the reader follows no link at the root, the
/// fingerprint directory, the epoch directory or `history/`. Each is refused
/// before anything is enumerated. That covers a link to an empty directory,
/// which would otherwise read as an empty roster, and one to retained
/// records, which would otherwise read as this epoch's.
#[cfg(any(unix, windows))]
#[test]
fn a_linked_history_epoch_or_fingerprint_directory_is_never_read() {
    let linked = Err(Unknown::Invalid("attempt history path is linked"));
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    let epoch = epoch_dir(&root, 2);
    register(&epoch, registration(0x71)).unwrap();
    let history = epoch.join(HISTORY);
    let retained = epoch.join("history-retained");
    std::fs::rename(&history, &retained).unwrap();
    // The review's repro: `history/` linked to an empty directory.
    let empty = parent.path().join("empty-elsewhere");
    std::fs::create_dir(&empty).unwrap();
    link_dir(&empty, &history);
    assert_eq!(read(&epoch), linked, "a linked empty history");
    unlink_dir(&history);
    // `history/` linked to the retained records themselves.
    link_dir(&retained, &history);
    assert_eq!(read(&epoch), linked, "a linked populated history");
    unlink_dir(&history);
    std::fs::rename(&retained, &history).unwrap();
    assert_eq!(read(&epoch).unwrap().len(), 1);
    // The epoch directory, the fingerprint directory and the root, each
    // moved aside and linked back under its own name.
    let fp = epoch.parent().unwrap().to_path_buf();
    for dir in [epoch.clone(), fp, root] {
        let real = parent.path().join("moved-aside");
        std::fs::rename(&dir, &real).unwrap();
        link_dir(&real, &dir);
        assert_eq!(read(&epoch), linked, "{dir:?}");
        unlink_dir(&dir);
        std::fs::rename(&real, &dir).unwrap();
        assert_eq!(read(&epoch).unwrap().len(), 1, "{dir:?}");
    }
}

/// Coordinator amendment 1: a record is size-bounded. The writer refuses a
/// record the reader would refuse, before anything is written.
#[test]
fn a_record_is_bounded_before_it_is_written() {
    let mut attempt = record(0x26);
    // A target validates with any number of trailing slashes on its
    // endpoint: the one field without its own small bound.
    attempt.target = serde_json::from_value(json!({"account":"vlitebackup",
        "container":"vlite-data","prefix":"vlite/prod/",
        "endpoint": format!("https://vlitebackup.blob.core.windows.net{}", "/".repeat(70_000))}))
    .unwrap();
    attempt.validate().unwrap();
    let error = encode(&registration_of(attempt, context())).unwrap_err();
    assert_eq!(
        error,
        "internal_error: the writer image history record is larger than 65536 bytes"
    );
    // A registration at every other field's maximum stays far inside it.
    let mut largest = record(0x27);
    largest.installation_id = "i".repeat(128);
    largest.scope_id = "s".repeat(128);
    largest.etag = "\"".repeat(256);
    largest.target = serde_json::from_value(json!({"account": "a".repeat(24),
        "container": "c".repeat(63), "coordination_container": "d".repeat(63),
        "prefix": format!("{}/", "p".repeat(199)), "auth": "managed_identity",
        "client_id": "0123abcd-0123-abcd-0123-0123456789ab"}))
    .unwrap();
    let mut largest_context = context();
    largest_context.incarnation = largest.installation_id.clone();
    largest_context.scope = largest.scope_id.clone();
    largest_context.store_prefix = largest.target.prefix.clone();
    largest_context
        .measurement
        .as_mut()
        .unwrap()
        .measurement_profile_id = "m".repeat(128);
    let mut largest = registration_of(largest, largest_context);
    largest.replica = Some("r".repeat(256));
    let bytes = encode(&largest).unwrap();
    assert!(bytes.len() < 8 * 1024, "{}", bytes.len());
}

/// Coordinator amendment 1: every field of a record is checked and bound.
/// The writer refuses an invalid record, and the reader refuses the same
/// record's bytes as `Invalid`.
#[test]
fn every_field_of_a_record_is_checked() {
    type Edit<T> = (&'static str, fn(&mut T));
    let registrations: Vec<Edit<Registration>> = vec![
        ("schema", |r| {
            r.schema = "vlite.writer-image-history/0".into()
        }),
        ("operation", |r| {
            r.operation_id = format!("start-{}", nonce(0x31))
        }),
        ("child", |r| r.child = format!("a-{}", nonce(0x31))),
        ("attempt", |r| r.attempt.revision = "b".repeat(31)),
        ("profile", |r| r.context.writer_profile = "legacy".into()),
        ("incarnation", |r| r.context.incarnation = "other".into()),
        ("scope", |r| r.context.scope = "other".into()),
        ("lineage", |r| r.context.lineage = "00000000000000bb".into()),
        ("prefix", |r| r.context.store_prefix = "vlite/other/".into()),
        ("no measurement", |r| r.context.measurement = None),
        ("measurement id", |r| {
            r.context
                .measurement
                .as_mut()
                .unwrap()
                .measurement_profile_id = String::new();
        }),
        ("measurement digest", |r| {
            r.context
                .measurement
                .as_mut()
                .unwrap()
                .capacity_profile_digest = "C".repeat(64);
        }),
        ("zero volume", |r| r.volume = "0".repeat(32)),
        ("short volume", |r| r.volume = "a".repeat(31)),
        ("reservation id", |r| r.reservation.id = "0".repeat(32)),
        ("sample revision", |r| r.reservation.sample_revision = 0),
        ("reserved bytes", |r| r.reservation.additional_bytes = 0),
        ("reserved inodes", |r| r.reservation.inodes = 0),
        ("replica", |r| r.replica = Some("replica name".into())),
        ("pid", |r| {
            r.process = Process::Linux {
                pid: 0,
                start_ticks: 1,
                boot_id: BOOT.into(),
            };
        }),
        ("boot id", |r| {
            r.process = Process::Linux {
                pid: 1,
                start_ticks: 1,
                boot_id: BOOT.to_uppercase(),
            };
        }),
        ("binary", |r| r.binary_sha256 = "e".repeat(63)),
    ];
    for (case, edit) in registrations {
        let mut record = registration(0x30);
        edit(&mut record);
        refused(&encode(&record).unwrap_err(), "internal_error");
        let bytes = serde_json::to_vec(&record).unwrap();
        assert_eq!(
            decode::<Registration>(&bytes),
            Err(Unknown::Invalid("attempt history record")),
            "{case}"
        );
    }
    let claims: Vec<Edit<ClaimRequest>> = vec![
        ("schema", |c| {
            c.schema = "vlite.writer-image-claim-request/0".into()
        }),
        ("operation", |c| {
            c.operation_id = format!("start-{}", nonce(0x31))
        }),
        ("zero nonce", |c| {
            c.nonce = "0".repeat(32);
            c.operation_id = format!("start-{}", c.nonce);
        }),
        ("epoch", |c| c.epoch = 0),
        ("revision", |c| c.revision = "B".repeat(32)),
        ("empty etag", |c| c.etag = String::new()),
        ("long etag", |c| c.etag = "e".repeat(257)),
        ("control etag", |c| c.etag = "\"0x8D\u{7}\"".into()),
    ];
    for (case, edit) in claims {
        let mut request = claim_request(0x30, NOW);
        edit(&mut request);
        refused(&encode(&request).unwrap_err(), "internal_error");
        let bytes = serde_json::to_vec(&request).unwrap();
        assert_eq!(
            decode::<ClaimRequest>(&bytes),
            Err(Unknown::Invalid("attempt history record")),
            "{case}"
        );
    }
    // Unedited, both are accepted both ways.
    for bytes in [
        encode(&registration(0x30)).unwrap(),
        encode(&claim_request(0x30, NOW)).unwrap(),
    ] {
        assert!(decode::<Registration>(&bytes).is_ok() || decode::<ClaimRequest>(&bytes).is_ok());
    }
}

/// Coordinator amendment 1: the replica is a diagnostic, recorded verbatim
/// when valid and as null otherwise, never rewritten or truncated.
#[test]
fn a_replica_name_is_recorded_verbatim_or_as_null() {
    assert_eq!(replica_from(None), None);
    assert_eq!(replica_from(Some(REPLICA.into())), Some(REPLICA.into()));
    let longest = "r".repeat(256);
    assert_eq!(replica_from(Some(longest.clone().into())), Some(longest));
    for name in [
        String::new(),
        "r".repeat(257),
        "replica name".into(),
        "replica/name".into(),
        "réplica".into(),
        "replica\n".into(),
    ] {
        assert_eq!(replica_from(Some(name.clone().into())), None, "{name:?}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(
            replica_from(Some(OsString::from_vec(vec![b'r', 0xff]))),
            None
        );
    }
    let mut registration = registration(0x28);
    registration.replica = None;
    let bytes = encode(&registration).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["replica"],
        Value::Null
    );
    registration.replica = Some("replica name".into());
    refused(&encode(&registration).unwrap_err(), "internal_error");
}

fn stat(comm: &str, start: &str) -> String {
    format!("4242 ({comm}) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 3 0 {start} 1000 200")
}

/// Coordinator amendments 1 and 2: on Linux, one process of one boot, read
/// from `/proc` and never fabricated; off Linux, `Unavailable`.
#[test]
fn the_process_identity_names_this_process_of_this_boot() {
    let linux = |pid: u32, start_ticks: u64| Process::Linux {
        pid,
        start_ticks,
        boot_id: BOOT.into(),
    };
    let boot = format!("{BOOT}\n");
    assert_eq!(
        process_from(4242, &stat("vlite-server", "987654"), &boot),
        Some(linux(4242, 987_654))
    );
    // The command name may hold spaces and parentheses.
    assert_eq!(
        process_from(4242, &stat("a) (b c", "77"), &boot),
        Some(linux(4242, 77))
    );
    assert_eq!(
        process_from(4242, &stat("x", "77"), BOOT),
        Some(linux(4242, 77))
    );
    for (case, pid, stat, boot) in [
        ("another pid", 4243, stat("x", "77"), boot.clone()),
        (
            "pid zero",
            0,
            stat("x", "77").replacen("4242", "0", 1),
            boot.clone(),
        ),
        ("no command", 4242, "4242 x S 1".into(), boot.clone()),
        ("short", 4242, "4242 (x) S 1 2 3".into(), boot.clone()),
        ("start not a number", 4242, stat("x", "-1"), boot.clone()),
        (
            "boot id uppercase",
            4242,
            stat("x", "77"),
            BOOT.to_uppercase(),
        ),
        ("boot id short", 4242, stat("x", "77"), BOOT[1..].into()),
        (
            "boot id not a uuid",
            4242,
            stat("x", "77"),
            BOOT.replace('-', "0"),
        ),
    ] {
        assert_eq!(process_from(pid, &stat, &boot), None, "{case}");
    }
    let live = process().unwrap();
    #[cfg(target_os = "linux")]
    {
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let Process::Linux { pid, boot_id, .. } = &live else {
            panic!("{live:?}")
        };
        assert_eq!(*pid, std::process::id());
        assert_eq!(boot_id, boot.trim_end());
        // Unreadable or malformed on Linux: refused, never `Unavailable`.
        let dir = tempfile::tempdir().unwrap();
        let (stat, boot_file) = (dir.path().join("stat"), dir.path().join("boot_id"));
        let missing = process_at(&stat, Path::new("/proc/sys/kernel/random/boot_id"));
        assert_eq!(
            missing.unwrap_err(),
            "writer_authority_unavailable: this process's identity cannot be read from /proc"
        );
        std::fs::write(&stat, "garbage").unwrap();
        std::fs::write(&boot_file, &boot).unwrap();
        assert_eq!(
            process_at(&stat, &boot_file).unwrap_err(),
            "writer_authority_unavailable: this process's identity in /proc is malformed"
        );
        let current = std::fs::read_to_string("/proc/self/stat").unwrap();
        std::fs::write(&stat, current).unwrap();
        assert_eq!(process_at(&stat, &boot_file).unwrap(), live);
    }
    #[cfg(not(target_os = "linux"))]
    assert_eq!(live, Process::Unavailable);
    // Strict both ways: the unavailable identity has no fields.
    let unavailable = serde_json::to_value(Process::Unavailable).unwrap();
    assert_eq!(unavailable, json!({"kind": "unavailable"}));
    assert_eq!(
        serde_json::from_value::<Process>(unavailable).unwrap(),
        Process::Unavailable
    );
    for refused in [
        json!({"kind": "unavailable", "pid": 1}),
        json!({"kind": "linux", "pid": 1, "start_ticks": 1, "boot_id": BOOT, "extra": 1}),
        json!({"kind": "windows"}),
    ] {
        assert!(
            serde_json::from_value::<Process>(refused.clone()).is_err(),
            "{refused}"
        );
    }
}

/// The history and its staging are owner-only, as every attempt path is.
#[cfg(unix)]
#[test]
fn the_history_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();
    let epoch = epoch_dir(parent.path(), 2);
    register(&epoch, registration(0x29))
        .unwrap()
        .request_claim(NOW)
        .unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&epoch.join(HISTORY)), 0o700);
    assert_eq!(mode(&epoch.join(STAGING)), 0o700);
    for name in names(&epoch.join(HISTORY)) {
        assert_eq!(mode(&epoch.join(HISTORY).join(&name)), 0o600, "{name}");
    }
}

/// Under a validated root: the history is in the attempt's epoch, beside
/// where its intent will be, and a registration that names another attempt
/// directory, or is too large, creates nothing.
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
#[test]
fn a_registration_under_a_root_is_in_its_attempts_epoch() {
    let parent = tempfile::tempdir().unwrap();
    let root = super::super::validate_root(&parent.path().join("writer-images")).unwrap();
    let mut misnamed = registration(0x2a);
    misnamed.child = format!("a-{}", nonce(0x2b));
    let error = History::register(&root, misnamed).err().unwrap();
    refused(&error, "internal_error");
    let mut oversized = registration(0x2a);
    oversized.attempt.target.endpoint = Some(format!(
        "https://vlitebackup.blob.core.windows.net{}",
        "/".repeat(70_000)
    ));
    refused(
        &History::register(&root, oversized).err().unwrap(),
        "internal_error",
    );
    assert!(names(root.path()).is_empty(), "nothing created");
    History::register(&root, registration(0x2a)).unwrap();
    let epoch = layout(&root, &record(0x2a))[1].clone();
    assert_eq!(epoch, epoch_dir(root.path(), 2));
    assert_eq!(
        read(&epoch).unwrap(),
        [Registered {
            registration: registration(0x2a),
            claim: None
        }]
    );
}
