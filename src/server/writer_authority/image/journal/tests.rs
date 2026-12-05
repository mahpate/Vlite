use super::*;
use serde_json::{Value, json};
use tempfile::TempDir;

fn spool(n: usize) -> String {
    format!("snapshot-{n:032x}.vlite")
}

fn ticket(n: usize) -> String {
    format!("{n:032x}")
}

fn reserved(n: usize) -> Entry {
    Entry::SpoolReserved {
        spool: spool(n),
        source_bytes: 10,
        reservation: ReservationRecord {
            id: "reservation".into(),
            sample_revision: 1,
            additional_bytes: 20,
            inodes: 1,
        },
    }
}

fn settled(n: usize, materialized: bool) -> Entry {
    Entry::SpoolSettled {
        spool: spool(n),
        reservation_id: "reservation".into(),
        outcome: if materialized {
            SpoolSettle::Materialized { bytes: 10 }
        } else {
            SpoolSettle::Unsettled {
                reason: "cancelled".into(),
            }
        },
    }
}

fn head() -> HeadRef {
    HeadRef {
        epoch: 1,
        set_id: "set".into(),
        manifest_sha256: "a".repeat(64),
        index_sha256: Some("b".repeat(64)),
        sequence: 1,
        chain_sha256: "c".repeat(64),
    }
}

fn reclaim_record(n: usize) -> ReclaimRecord {
    ReclaimRecord {
        spool: spool(n),
        bytes: 10,
        set_id: "set".into(),
        head: head(),
        superseded_by: SupersedingRecord {
            set_id: "next".into(),
            head: head(),
            revision: "revision".into(),
            etag: "etag".into(),
        },
    }
}

fn registered(n: usize, count: usize, maximal: bool) -> Entry {
    Entry::UploadsRegistered {
        ticket: ticket(n),
        set_id: "s".repeat(if maximal { 256 } else { 1 }),
        upload: UploadKindRecord::Checkpoint,
        objects: (0..count)
            .map(|i| UploadObject {
                name: format!("{i:032x}{}", "n".repeat(if maximal { 992 } else { 0 })),
                role: "r".repeat(if maximal { 64 } else { 1 }),
                sha256: "a".repeat(64),
                bytes: u64::MAX,
            })
            .collect(),
    }
}

fn upload_settled(n: usize, confirmed: usize, head: HeadRecord) -> Entry {
    Entry::UploadsSettled {
        ticket: ticket(n),
        confirmed: (0..confirmed).map(ticket).collect(),
        head,
    }
}

fn fixture() -> (TempDir, PathBuf, WorkJournal) {
    let temp = TempDir::new().unwrap();
    let dir = temp.path().join("work");
    let journal = WorkJournal::create(&dir).unwrap();
    (temp, dir, journal)
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().into_string().unwrap(),
                fs::read(e.path()).unwrap(),
            )
        })
        .collect()
}

fn segment(dir: &Path, n: u64) -> PathBuf {
    dir.join(name("journal", n, "log"))
}

fn summary(dir: &Path, n: u64) -> PathBuf {
    dir.join(name("summary", n, "json"))
}

fn force_rotation(j: &WorkJournal) {
    j.inner.lock().unwrap().due = true;
}

fn assert_no_write(j: &WorkJournal, dir: &Path, entry: &Entry, error: Unknown) {
    let before = files(dir);
    let state = j.state();
    assert_eq!(j.append(entry), Err(error));
    assert_eq!(files(dir), before);
    assert_eq!(j.state(), state);
}

#[test]
fn a_created_journal_reads_back_every_acknowledged_entry() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<WorkJournal>();
    let (_temp, dir, j) = fixture();
    assert_eq!(read(&dir).unwrap(), OpenState::default());
    for entry in [
        reserved(1),
        settled(1, true),
        reserved(2),
        settled(2, false),
        registered(1, 2, false),
        upload_settled(1, 2, HeadRecord::Advanced { head: head() }),
    ] {
        j.append(&entry).unwrap();
        assert_eq!(read(&dir).unwrap(), j.state());
    }
    let line = fs::read(segment(&dir, 1)).unwrap();
    assert!(line.starts_with(b"{\"seq\":1,\"entry\":{\"kind\":\"spool_reserved\""));
    let missing = dir.join("absent");
    assert_eq!(read(&missing), Err(Unknown::Missing("work journal")));
    fs::create_dir(&missing).unwrap();
    assert_eq!(read(&missing).unwrap(), OpenState::default());
}

#[test]
fn rotation_happens_after_exactly_b_e_entries() {
    let (_temp, dir, j) = fixture();
    let small = |mut entry: Entry| {
        match &mut entry {
            Entry::SpoolReserved { reservation, .. } => reservation.id = "r".into(),
            Entry::SpoolSettled {
                reservation_id,
                outcome,
                ..
            } => {
                *reservation_id = "r".into();
                *outcome = SpoolSettle::Unsettled { reason: "x".into() };
            }
            _ => unreachable!(),
        }
        entry
    };
    for i in 0..ENTRIES_PER_SEGMENT - 1 {
        j.append(&small(if i % 2 == 0 {
            reserved(1)
        } else {
            settled(1, false)
        }))
        .unwrap();
    }
    assert!(!summary(&dir, 2).exists());
    j.append(&small(settled(1, false))).unwrap();
    assert!(!summary(&dir, 2).exists());
    j.append(&small(reserved(1))).unwrap();
    assert!(summary(&dir, 2).exists());
    assert_eq!(
        fs::read(segment(&dir, 1))
            .unwrap()
            .iter()
            .filter(|&&b| b == b'\n')
            .count() as u64,
        ENTRIES_PER_SEGMENT
    );
    assert_eq!(read(&dir).unwrap(), j.state());
}

#[test]
fn rotation_happens_before_a_line_would_pass_the_segment_bytes() {
    let (_temp, dir, j) = fixture();
    let mut expected = 0;
    for n in 0..200 {
        let entry = registered(n, 32, true);
        let size = encode(&Line {
            seq: n as u64 + 1,
            entry: entry.clone(),
        })
        .len() as u64;
        if expected + size > SEGMENT_MAX_BYTES {
            assert!(!summary(&dir, 2).exists());
            j.append(&entry).unwrap();
            assert!(summary(&dir, 2).exists());
            assert_eq!(fs::metadata(segment(&dir, 1)).unwrap().len(), expected);
            assert_eq!(read(&dir).unwrap(), j.state());
            return;
        }
        j.append(&entry).unwrap();
        expected += size;
    }
    panic!("byte rotation not reached");
}

#[test]
fn the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry() {
    let (_temp, dir, j) = fixture();
    for n in 0..MAX_OPEN_ITEMS {
        j.append(&reserved(n)).unwrap();
    }
    assert_eq!(j.state().items(), MAX_OPEN_ITEMS);
    assert_no_write(
        &j,
        &dir,
        &reserved(MAX_OPEN_ITEMS),
        Unknown::Invalid("work journal full"),
    );
    assert_no_write(
        &j,
        &dir,
        &registered(1, 1, false),
        Unknown::Invalid("work journal full"),
    );
    j.append(&settled(0, true)).unwrap();
    j.append(&settled(1, false)).unwrap();
    j.append(&reserved(MAX_OPEN_ITEMS)).unwrap();
    assert_eq!(read(&dir).unwrap(), j.state());
}

#[test]
fn a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt() {
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    let first = fs::read(segment(&dir, 1)).unwrap();
    j.append(&settled(1, false)).unwrap();
    let full = fs::read(segment(&dir, 1)).unwrap();
    for end in first.len()..full.len() {
        fs::write(segment(&dir, 1), &full[..end]).unwrap();
        assert_eq!(read(&dir).unwrap().last_seq, 1, "cut {end}");
    }
    let mut bad = first[..first.len() - 3].to_vec();
    bad.extend_from_slice(&full[first.len()..]);
    fs::write(segment(&dir, 1), bad).unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
    let mut bad = full.clone();
    let checksum_index = first.len() - 2;
    bad[checksum_index] = if bad[checksum_index] == b'a' {
        b'b'
    } else {
        b'a'
    };
    fs::write(segment(&dir, 1), bad).unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}

#[test]
fn a_failed_append_changes_nothing_and_the_next_append_rotates() {
    for kind in [std::io::ErrorKind::StorageFull, std::io::ErrorKind::Other] {
        let (_temp, dir, j) = fixture();
        j.append(&reserved(1)).unwrap();
        let before = j.state();
        j.inner.lock().unwrap().fault = Some(Fault::Append(kind));
        assert_eq!(
            j.append(&reserved(2)),
            Err(if kind == std::io::ErrorKind::StorageFull {
                Unknown::Capacity
            } else {
                Unknown::Persistence
            })
        );
        assert_eq!(j.state(), before);
        j.append(&settled(1, false)).unwrap();
        assert!(summary(&dir, 2).exists());
        assert_eq!(read(&dir).unwrap(), j.state());
        assert!(!j.state().reserved.contains_key(&spool(2)));
    }
}

#[test]
fn a_torn_summary_is_ignored_and_a_segment_above_the_newest_summary_is_corrupt() {
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    fs::write(summary(&dir, 2), b"{\"schema\":").unwrap();
    assert_eq!(read(&dir).unwrap(), j.state());
    fs::write(segment(&dir, 2), b"").unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
    fs::remove_file(segment(&dir, 2)).unwrap();
    fs::write(summary(&dir, 2), b"{}\tbad\n").unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}

#[test]
fn transitions_refuse_what_the_open_state_does_not_hold() {
    let (_temp, dir, j) = fixture();
    let error = Unknown::Invalid("work journal transition");
    assert_no_write(&j, &dir, &settled(1, true), error.clone());
    j.append(&reserved(1)).unwrap();
    assert_no_write(&j, &dir, &reserved(1), error.clone());
    let mut other = settled(1, true);
    if let Entry::SpoolSettled { reservation_id, .. } = &mut other {
        *reservation_id = "other".into();
    }
    assert_no_write(&j, &dir, &other, error.clone());
    assert_no_write(
        &j,
        &dir,
        &upload_settled(1, 0, HeadRecord::Unknown),
        error.clone(),
    );
    j.append(&registered(1, 1, false)).unwrap();
    assert_no_write(&j, &dir, &registered(1, 1, false), error.clone());
    assert_no_write(
        &j,
        &dir,
        &upload_settled(1, 2, HeadRecord::Unknown),
        error.clone(),
    );
    assert_no_write(
        &j,
        &dir,
        &Entry::SpoolReclaimed {
            record: reclaim_record(1),
        },
        error,
    );
    j.append(&upload_settled(1, 0, HeadRecord::Unknown))
        .unwrap();
    assert_no_write(
        &j,
        &dir,
        &registered(1, 1, false),
        Unknown::Invalid("work journal transition"),
    );
}

#[test]
fn reclaim_cross_checks_name_path_materialized_state_and_bytes() {
    let (_temp, dir, j) = fixture();
    let staging = dir.join("staging");
    let record = reclaim_record(1);
    let path = staging.join(&record.spool);
    let check = |record: &ReclaimRecord, path: &Path, reason| {
        let before = files(&dir);
        let state = j.state();
        assert_eq!(
            j.reclaim(&staging, path, record),
            Err(Unknown::Invalid(reason))
        );
        assert_eq!(files(&dir), before);
        assert_eq!(j.state(), state);
    };
    let mut bad = record.clone();
    bad.spool = "../bad".into();
    check(&bad, &path, "reclaim: spool name");
    check(&record, &dir.join(&record.spool), "reclaim: path differs");
    check(&record, &path, "reclaim: not an open materialized spool");
    j.append(&reserved(1)).unwrap();
    check(&record, &path, "reclaim: not an open materialized spool");
    j.append(&settled(1, false)).unwrap();
    check(&record, &path, "reclaim: not an open materialized spool");
    j.append(&reserved(1)).unwrap();
    j.append(&settled(1, true)).unwrap();
    bad = record.clone();
    bad.bytes += 1;
    check(&bad, &path, "reclaim: bytes differ");
    let seq = j.state().last_seq;
    j.reclaim(&staging, &path, &record).unwrap();
    assert_eq!(j.state().last_seq, seq + 1);
    assert!(j.state().materialized.is_empty());
    assert_eq!(read(&dir).unwrap(), j.state());
    check(&record, &path, "reclaim: not an open materialized spool");
    for entries in [
        vec![reserved(2)],
        vec![reserved(2), settled(2, false)],
        vec![
            reserved(2),
            settled(2, true),
            Entry::SpoolReclaimed {
                record: reclaim_record(2),
            },
        ],
    ] {
        let (_temp, dir, j) = fixture();
        for entry in entries {
            if let Entry::SpoolReclaimed { record } = entry {
                j.reclaim(dir.as_path(), &dir.join(&record.spool), &record)
                    .unwrap();
            } else {
                j.append(&entry).unwrap();
            }
        }
        let seq = j.state().last_seq + 1;
        OpenOptions::new()
            .append(true)
            .open(segment(&dir, 1))
            .unwrap()
            .write_all(&encode(&Line {
                seq,
                entry: Entry::SpoolReclaimed {
                    record: reclaim_record(2),
                },
            }))
            .unwrap();
        assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
    }
}

/// Pool review 9e5b16c8 F2, coordinator ruling: reclamation is per
/// registration (the open state). A reclaimed name reclaims again only once
/// it is reserved and settled as materialized again. Without that
/// re-registration, a reclaim of it refuses as a call, writing nothing, and
/// as a raw duplicate line.
#[test]
fn a_reclaimed_name_reclaims_again_only_after_its_re_registration() {
    let (_temp, dir, j) = fixture();
    let staging = dir.join("staging");
    let record = reclaim_record(1);
    let path = staging.join(&record.spool);
    let refused = |j: &WorkJournal| {
        let before = files(&dir);
        assert_eq!(
            j.reclaim(&staging, &path, &record),
            Err(Unknown::Invalid("reclaim: not an open materialized spool"))
        );
        assert_eq!(files(&dir), before);
    };
    j.append(&reserved(1)).unwrap();
    j.append(&settled(1, true)).unwrap();
    j.reclaim(&staging, &path, &record).unwrap();
    refused(&j);
    j.append(&reserved(1)).unwrap();
    refused(&j);
    j.append(&settled(1, true)).unwrap();
    let seq = j.state().last_seq;
    j.reclaim(&staging, &path, &record).unwrap();
    let state = j.state();
    assert_eq!(state.last_seq, seq + 1);
    assert!(state.materialized.is_empty(), "{state:?}");
    assert_eq!(read(&dir).unwrap(), state);
    refused(&j);
    OpenOptions::new()
        .append(true)
        .open(segment(&dir, 1))
        .unwrap()
        .write_all(&encode(&Line {
            seq: seq + 2,
            entry: Entry::SpoolReclaimed {
                record: record.clone(),
            },
        }))
        .unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}

#[test]
fn nothing_is_replaced_renamed_or_deleted() {
    let (_temp, dir, j) = fixture();
    for n in 0..4 {
        let before = files(&dir);
        force_rotation(&j);
        j.append(&reserved(n)).unwrap();
        for (name, bytes) in before {
            assert!(fs::read(dir.join(name)).unwrap().starts_with(&bytes));
        }
    }
    force_rotation(&j);
    j.inner.lock().unwrap().fault = Some(Fault::SummaryCollision);
    assert_eq!(j.append(&reserved(10)), Err(Unknown::Changed));
    let collision = summary(&dir, 6);
    assert_eq!(fs::read(&collision).unwrap(), b"collision");
    j.append(&reserved(10)).unwrap();
    assert_eq!(fs::read(collision).unwrap(), b"collision");
    assert!(summary(&dir, 7).exists());
}

#[test]
fn create_refuses_an_existing_directory() {
    let temp = TempDir::new().unwrap();
    assert!(matches!(
        WorkJournal::create(temp.path()),
        Err(Unknown::Changed)
    ));
}

#[test]
fn entries_and_summaries_round_trip_strictly() {
    fn rejects_extra<T: Serialize + DeserializeOwned>(record: &T) {
        let mut value = serde_json::to_value(record).unwrap();
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<T>(value).is_err());
    }
    let (_temp, dir, j) = fixture();
    let entries = [
        reserved(1),
        settled(1, true),
        settled(1, false),
        registered(1, 1, false),
        upload_settled(1, 0, HeadRecord::Unknown),
        upload_settled(1, 0, HeadRecord::NotAdvanced),
        upload_settled(1, 1, HeadRecord::Advanced { head: head() }),
        Entry::SpoolReclaimed {
            record: reclaim_record(1),
        },
    ];
    let kinds = [
        "spool_reserved",
        "spool_settled",
        "spool_settled",
        "uploads_registered",
        "uploads_settled",
        "uploads_settled",
        "uploads_settled",
        "spool_reclaimed",
    ];
    let h = json!({
        "epoch": 1, "set_id": "set", "manifest_sha256": "a".repeat(64),
        "index_sha256": "b".repeat(64), "sequence": 1, "chain_sha256": "c".repeat(64)
    });
    let goldens = [
        json!({"kind":"spool_reserved","spool":spool(1),"source_bytes":10,"reservation":{"id":"reservation","sample_revision":1,"additional_bytes":20,"inodes":1}}),
        json!({"kind":"spool_settled","spool":spool(1),"reservation_id":"reservation","outcome":{"kind":"materialized","bytes":10}}),
        json!({"kind":"spool_settled","spool":spool(1),"reservation_id":"reservation","outcome":{"kind":"unsettled","reason":"cancelled"}}),
        json!({"kind":"uploads_registered","ticket":ticket(1),"set_id":"s","upload":{"kind":"checkpoint"},"objects":[{"name":ticket(0),"role":"r","sha256":"a".repeat(64),"bytes":u64::MAX}]}),
        json!({"kind":"uploads_settled","ticket":ticket(1),"confirmed":[],"head":{"kind":"unknown"}}),
        json!({"kind":"uploads_settled","ticket":ticket(1),"confirmed":[],"head":{"kind":"not_advanced"}}),
        json!({"kind":"uploads_settled","ticket":ticket(1),"confirmed":[ticket(0)],"head":{"kind":"advanced","head":h}}),
        json!({"kind":"spool_reclaimed","record":{"spool":spool(1),"bytes":10,"set_id":"set","head":h,"superseded_by":{"set_id":"next","head":h,"revision":"revision","etag":"etag"}}}),
    ];
    for ((entry, kind), golden) in entries.into_iter().zip(kinds).zip(goldens) {
        let line = Line {
            seq: 1,
            entry: entry.clone(),
        };
        let encoded = encode(&line);
        let json_end = encoded.iter().position(|&b| b == b'\t').unwrap();
        assert_eq!(
            &encoded[json_end + 1..encoded.len() - 1],
            sha_hex(&encoded[..json_end]).as_bytes()
        );
        let value: Value = serde_json::from_slice(&encoded[..json_end]).unwrap();
        assert_eq!(value, json!({"seq":1,"entry":golden}));
        assert_eq!(decode::<Line>(&encode(&value)).unwrap().entry, entry);
        assert_eq!(value["entry"]["kind"], kind);
        assert_eq!(decode::<Line>(&encoded).unwrap().entry, entry);
        let mut bad = value.clone();
        bad["entry"]["extra"] = json!(1);
        assert!(decode::<Line>(&encode(&bad)).is_err());
        bad = value;
        bad["entry"]["kind"] = json!("future");
        assert!(decode::<Line>(&encode(&bad)).is_err());
    }
    rejects_extra(&SpoolSettle::Materialized { bytes: 1 });
    rejects_extra(&SpoolSettle::Unsettled { reason: "x".into() });
    rejects_extra(&UploadKindRecord::Baseline);
    rejects_extra(&UploadKindRecord::Checkpoint);
    rejects_extra(&HeadRecord::Unknown);
    rejects_extra(&HeadRecord::NotAdvanced);
    rejects_extra(&HeadRecord::Advanced { head: head() });
    rejects_extra(&reclaim_record(1));
    rejects_extra(&reclaim_record(1).superseded_by);
    rejects_extra(&head());
    rejects_extra(&UploadObject {
        name: "n".into(),
        role: "r".into(),
        sha256: "a".repeat(64),
        bytes: 1,
    });
    let mut bad = reserved(1);
    if let Entry::SpoolReserved { reservation, .. } = &mut bad {
        reservation.id = String::new();
    }
    assert_no_write(&j, &dir, &bad, Unknown::Invalid("work entry invalid"));
    // Ruling 31(c)-C2b: an escaping character is refused before the line
    // bound, and the largest valid line (every field at its maximum, the
    // largest sequence) fits that bound, so it is unreachable by construction.
    let mut escaping = registered(1, 32, true);
    if let Entry::UploadsRegistered { objects, .. } = &mut escaping {
        for o in objects {
            o.name = format!("{}{}", o.name[..32].to_owned(), "\u{1}".repeat(992));
        }
    }
    assert_no_write(&j, &dir, &escaping, Unknown::Invalid("work entry invalid"));
    assert_eq!(validate_entry(&registered(1, 32, true)), Ok(()));
    let largest = encode(&Line {
        seq: u64::MAX,
        entry: registered(1, 32, true),
    });
    assert_eq!(largest.len(), 39_367);
    assert!(largest.len() as u64 <= MAX_LINE_BYTES);
    j.append(&reserved(1)).unwrap();
    force_rotation(&j);
    j.append(&settled(1, false)).unwrap();
    let bytes = fs::read(summary(&dir, 2)).unwrap();
    let parsed: Summary = decode(&bytes).unwrap();
    assert_eq!(parsed.schema, SUMMARY_SCHEMA);
    assert_eq!(parsed.last_seq, 1);
    let mut value = serde_json::to_value(parsed).unwrap();
    value["state"]["extra"] = json!(true);
    fs::write(summary(&dir, 2), encode(&value)).unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}

#[test]
fn upload_debt_survives_settlement_and_rotation() {
    let (_temp, dir, j) = fixture();
    for (n, h, confirmed, expected) in [
        (1, HeadRecord::Unknown, 2, 2),
        (2, HeadRecord::NotAdvanced, 1, 2),
        (3, HeadRecord::Advanced { head: head() }, 1, 1),
        (4, HeadRecord::Advanced { head: head() }, 2, 0),
    ] {
        j.append(&registered(n, 2, false)).unwrap();
        j.append(&upload_settled(n, confirmed, h.clone())).unwrap();
        if expected == 0 {
            assert!(!j.state().debt.contains_key(&ticket(n)));
        } else {
            let state = j.state();
            let debt = &state.debt[&ticket(n)];
            assert_eq!(debt.objects.len(), expected);
            assert_eq!(debt.head, h);
            assert_eq!(
                debt.objects.iter().filter(|o| o.confirmed).count(),
                if n == 1 {
                    2
                } else if n == 2 {
                    1
                } else {
                    0
                }
            );
        }
    }
    assert_eq!(j.state().items(), 5);
    for n in 10..13 {
        force_rotation(&j);
        j.append(&reserved(n)).unwrap();
        assert_eq!(read(&dir).unwrap(), j.state());
    }
}

#[test]
fn the_largest_open_state_fits_one_summary() {
    let (_temp, dir, j) = fixture();
    // Construct the maximum state directly; the rotation exercises persistence.
    let mut state = OpenState::default();
    for n in 0..MAX_OPEN_ITEMS {
        let Entry::UploadsRegistered {
            set_id,
            upload,
            objects,
            ..
        } = registered(n, 1, true)
        else {
            unreachable!()
        };
        let mut h = head();
        h.set_id = "s".repeat(256);
        h.epoch = u64::MAX;
        h.sequence = u64::MAX;
        state.debt.insert(
            ticket(n),
            DebtTicket {
                set_id,
                upload,
                head: HeadRecord::Advanced { head: h },
                objects: objects
                    .into_iter()
                    .map(|object| DebtObject {
                        object,
                        confirmed: false,
                    })
                    .collect(),
            },
        );
    }
    state.last_seq = u64::MAX - 1;
    assert_eq!(state.items(), MAX_OPEN_ITEMS);
    let bytes = encode(&Summary {
        schema: SUMMARY_SCHEMA.into(),
        number: u64::MAX,
        last_seq: u64::MAX,
        state: state.clone(),
    });
    // Coordinator ruling 31(c)-C2b pins the worst case: every persisted
    // string is JSON-inert, so a character costs one byte, and the largest
    // item is a one-object debt ticket with an advanced head, every string at
    // its maximum and every integer at u64::MAX (2,206 bytes with its comma).
    assert_eq!(bytes.len(), 9_036_016);
    assert!(bytes.len() as u64 <= SUMMARY_MAX_BYTES);
    j.inner.lock().unwrap().state = state.clone();
    force_rotation(&j);
    // A closing transition remains valid at B_s.
    {
        let mut live = j.inner.lock().unwrap();
        live.state.debt.remove(&ticket(0));
        live.state.reserved.insert(
            spool(0),
            ReservedSpool {
                source_bytes: u64::MAX,
                reservation: ReservationRecord {
                    id: "r".repeat(256),
                    sample_revision: u64::MAX,
                    additional_bytes: u64::MAX,
                    inodes: u64::MAX,
                },
            },
        );
    }
    let mut closing = settled(0, false);
    if let Entry::SpoolSettled {
        reservation_id,
        outcome,
        ..
    } = &mut closing
    {
        *reservation_id = "r".repeat(256);
        *outcome = SpoolSettle::Unsettled {
            reason: "x".repeat(256),
        };
    }
    j.append(&closing).unwrap();
    assert!(fs::metadata(summary(&dir, 2)).unwrap().len() <= SUMMARY_MAX_BYTES);
    assert_eq!(read(&dir).unwrap(), j.state());
}

#[test]
fn a_rotation_cut_after_its_summary_reads_as_that_summary() {
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    force_rotation(&j);
    j.inner.lock().unwrap().fault = Some(Fault::AfterSummary);
    assert_eq!(j.append(&settled(1, false)), Err(Unknown::Persistence));
    assert!(summary(&dir, 2).exists());
    assert!(!segment(&dir, 2).exists());
    assert_eq!(read(&dir).unwrap(), j.state());
    j.append(&settled(1, false)).unwrap();
    assert!(summary(&dir, 3).exists());
    assert!(segment(&dir, 3).exists());
    assert_eq!(read(&dir).unwrap(), j.state());
}

/// Coordinator ruling 31(c)-C2b: every string the journal persists is
/// JSON-inert printable ASCII. A quote, a backslash, a control character,
/// DEL or a non-ASCII character in any of them is `Invalid("work entry
/// invalid")` and writes nothing, and a checksummed line or summary that
/// carries one is corrupt. Only a reclaim's ETag, which is quoted, admits
/// `"` and `\`.
#[test]
fn persisted_strings_are_json_inert_printable_ascii() {
    type EntryWith = fn(&str) -> Entry;
    type ReclaimWith = fn(&mut ReclaimRecord, &str);
    const BAD: [&str; 6] = ["\"", "\\", "\u{1}", "\n", "\u{7f}", "\u{e9}"];
    let invalid = Unknown::Invalid("work entry invalid");
    let fields: [(&str, EntryWith); 8] = [
        ("reservation id", |c: &str| {
            let mut entry = reserved(1);
            if let Entry::SpoolReserved { reservation, .. } = &mut entry {
                reservation.id = format!("r{c}");
            }
            entry
        }),
        ("settled reservation id", |c: &str| {
            let mut entry = settled(1, true);
            if let Entry::SpoolSettled { reservation_id, .. } = &mut entry {
                *reservation_id = format!("r{c}");
            }
            entry
        }),
        ("unsettled reason", |c: &str| {
            let mut entry = settled(1, false);
            if let Entry::SpoolSettled { outcome, .. } = &mut entry {
                *outcome = SpoolSettle::Unsettled {
                    reason: format!("r{c}"),
                };
            }
            entry
        }),
        ("set id", |c: &str| {
            let mut entry = registered(1, 1, false);
            if let Entry::UploadsRegistered { set_id, .. } = &mut entry {
                *set_id = format!("s{c}");
            }
            entry
        }),
        ("object name", |c: &str| {
            let mut entry = registered(1, 1, false);
            if let Entry::UploadsRegistered { objects, .. } = &mut entry {
                objects[0].name = format!("n{c}");
            }
            entry
        }),
        ("object role", |c: &str| {
            let mut entry = registered(1, 1, false);
            if let Entry::UploadsRegistered { objects, .. } = &mut entry {
                objects[0].role = format!("r{c}");
            }
            entry
        }),
        ("confirmed name", |c: &str| {
            let mut entry = upload_settled(1, 0, HeadRecord::Unknown);
            if let Entry::UploadsSettled { confirmed, .. } = &mut entry {
                confirmed.push(format!("n{c}"));
            }
            entry
        }),
        ("head set id", |c: &str| {
            let mut head = head();
            head.set_id = format!("s{c}");
            upload_settled(1, 0, HeadRecord::Advanced { head })
        }),
    ];
    let (_temp, dir, j) = fixture();
    for (field, entry) in fields {
        assert_eq!(validate_entry(&entry("x")), Ok(()), "{field}");
        for c in BAD {
            assert_no_write(&j, &dir, &entry(c), invalid.clone());
            assert_eq!(
                validate_entry(&entry(c)),
                Err(invalid.clone()),
                "{field} {c:?}"
            );
        }
    }
    let reclaims: [(&str, ReclaimWith); 6] = [
        ("set id", |r: &mut ReclaimRecord, c: &str| {
            r.set_id = format!("s{c}")
        }),
        ("head set id", |r: &mut ReclaimRecord, c: &str| {
            r.head.set_id = format!("s{c}")
        }),
        ("superseding set id", |r: &mut ReclaimRecord, c: &str| {
            r.superseded_by.set_id = format!("s{c}")
        }),
        (
            "superseding head set id",
            |r: &mut ReclaimRecord, c: &str| r.superseded_by.head.set_id = format!("s{c}"),
        ),
        ("superseding revision", |r: &mut ReclaimRecord, c: &str| {
            r.superseded_by.revision = format!("r{c}")
        }),
        ("superseding etag", |r: &mut ReclaimRecord, c: &str| {
            r.superseded_by.etag = format!("e{c}")
        }),
    ];
    let staging = dir.join("staging");
    j.append(&reserved(1)).unwrap();
    j.append(&settled(1, true)).unwrap();
    for (field, edit) in reclaims {
        for c in BAD {
            let mut record = reclaim_record(1);
            edit(&mut record, c);
            if field == "superseding etag" && (c == "\"" || c == "\\") {
                assert_eq!(validate_entry(&Entry::SpoolReclaimed { record }), Ok(()));
                continue;
            }
            let before = files(&dir);
            let path = staging.join(&record.spool);
            assert_eq!(
                j.reclaim(&staging, &path, &record),
                Err(invalid.clone()),
                "{field} {c:?}"
            );
            assert_eq!(files(&dir), before, "{field} {c:?}");
        }
    }
    // A quoted ETag is admitted, as Azure returns it.
    let mut record = reclaim_record(1);
    record.superseded_by.etag = r#""0x8DC5\"q""#.into();
    j.reclaim(&staging, &staging.join(&record.spool), &record)
        .unwrap();
    assert_eq!(read(&dir).unwrap(), j.state());

    // Read side: a checksummed line, or a summary, that carries an escaping
    // string is corrupt.
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    let mut line = reserved(2);
    if let Entry::SpoolReserved { reservation, .. } = &mut line {
        reservation.id = "r\"".into();
    }
    OpenOptions::new()
        .append(true)
        .open(segment(&dir, 1))
        .unwrap()
        .write_all(&encode(&Line {
            seq: 2,
            entry: line,
        }))
        .unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
    let (_temp, dir, _j) = fixture();
    let mut state = OpenState::default();
    state.reserved.insert(
        spool(1),
        ReservedSpool {
            source_bytes: 1,
            reservation: ReservationRecord {
                id: "r\u{1}".into(),
                sample_revision: 1,
                additional_bytes: 1,
                inodes: 1,
            },
        },
    );
    fs::write(
        summary(&dir, 2),
        encode(&Summary {
            schema: SUMMARY_SCHEMA.into(),
            number: 2,
            last_seq: 1,
            state,
        }),
    )
    .unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}

#[cfg(unix)]
#[test]
fn the_journal_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_temp, dir, j) = fixture();
    force_rotation(&j);
    j.append(&reserved(1)).unwrap();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for entry in fs::read_dir(&dir).unwrap() {
        assert_eq!(
            entry.unwrap().metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

/// `value` as a checksummed record of exactly `size` bytes: `encode`'s form,
/// with insignificant whitespace after the opening brace. The writer never
/// pads, and no compact line or summary reaches the byte bounds (J12, J14);
/// padding is how J18-J20 put a valid record at a bound.
fn padded(value: &impl Serialize, size: u64) -> Vec<u8> {
    let compact = serde_json::to_vec(value).unwrap();
    // The tab, the 64-hex checksum and the newline take 66 bytes.
    let spaces = size as usize - 66 - compact.len();
    let mut json = vec![b'{'];
    json.resize(1 + spaces, b' ');
    json.extend_from_slice(&compact[1..]);
    let mut record = json.clone();
    record.push(b'\t');
    record.extend_from_slice(sha_hex(&json).as_bytes());
    record.push(b'\n');
    assert_eq!(record.len() as u64, size);
    record
}

/// J18 (decision 31(b)'s ℓ): a line of up to `MAX_LINE_BYTES`, its newline
/// included, is read, and a longer one is corrupt. So an unterminated tail is
/// a torn append only below `MAX_LINE_BYTES`, and corrupt from there.
#[test]
fn a_line_is_read_up_to_its_byte_bound_and_refused_above_it() {
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    let first = fs::read(segment(&dir, 1)).unwrap();
    let torn = j.state();
    j.append(&settled(1, false)).unwrap();
    let second = Line {
        seq: 2,
        entry: settled(1, false),
    };
    for (size, kept, expected) in [
        (MAX_LINE_BYTES, MAX_LINE_BYTES, Ok(j.state())),
        (
            MAX_LINE_BYTES + 1,
            MAX_LINE_BYTES + 1,
            Err(Unknown::Invalid("work journal corrupt")),
        ),
        (MAX_LINE_BYTES, MAX_LINE_BYTES - 1, Ok(torn)),
        (
            MAX_LINE_BYTES + 1,
            MAX_LINE_BYTES,
            Err(Unknown::Invalid("work journal corrupt")),
        ),
    ] {
        let mut bytes = first.clone();
        bytes.extend_from_slice(&padded(&second, size)[..kept as usize]);
        fs::write(segment(&dir, 1), bytes).unwrap();
        assert_eq!(read(&dir), expected, "{kept} bytes of a {size}-byte line");
    }
}

/// J19 (decision 31(b)'s σ): a summary of up to `SUMMARY_MAX_BYTES` is read,
/// and a longer one is corrupt. The rotation is cut after its summary (J15),
/// so the summary alone holds the state.
#[test]
fn a_summary_is_read_up_to_its_byte_bound_and_refused_above_it() {
    let (_temp, dir, j) = fixture();
    j.append(&reserved(1)).unwrap();
    let state = j.state();
    let written = Summary {
        schema: SUMMARY_SCHEMA.into(),
        number: 2,
        last_seq: state.last_seq,
        state: state.clone(),
    };
    for (size, expected) in [
        (SUMMARY_MAX_BYTES, Ok(state)),
        (
            SUMMARY_MAX_BYTES + 1,
            Err(Unknown::Invalid("work journal corrupt")),
        ),
    ] {
        fs::write(summary(&dir, 2), padded(&written, size)).unwrap();
        assert_eq!(read(&dir), expected, "a {size}-byte summary");
    }
}

/// J20 (decision 31(b)'s rotations): a segment of up to `SEGMENT_MAX_BYTES`
/// is read, and a longer one is corrupt.
#[test]
fn a_segment_is_read_up_to_its_byte_bound_and_refused_above_it() {
    let lines = SEGMENT_MAX_BYTES / MAX_LINE_BYTES;
    assert_eq!(lines * MAX_LINE_BYTES, SEGMENT_MAX_BYTES);
    let (_temp, dir, j) = fixture();
    let mut bytes = Vec::new();
    for seq in 1..=lines {
        let entry = if seq % 2 == 1 {
            reserved(1)
        } else {
            settled(1, false)
        };
        j.append(&entry).unwrap();
        bytes.extend_from_slice(&padded(&Line { seq, entry }, MAX_LINE_BYTES));
    }
    fs::write(segment(&dir, 1), &bytes).unwrap();
    assert_eq!(read(&dir), Ok(j.state()));
    // One more byte, a torn tail of one byte, passes the segment bound.
    bytes.push(b'{');
    fs::write(segment(&dir, 1), &bytes).unwrap();
    assert_eq!(read(&dir), Err(Unknown::Invalid("work journal corrupt")));
}
