use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::server::{
    authority::HeadRef,
    cloud_backup::{create_private_subdir, sha_hex},
    cloud_recovery::sync_directory,
    image_quarantine::{Evidence, Unknown},
};

pub(in crate::server) const ENTRIES_PER_SEGMENT: u64 = 4096;
pub(in crate::server) const SEGMENT_MAX_BYTES: u64 = 1024 * 1024;
pub(in crate::server) const MAX_LINE_BYTES: u64 = 64 * 1024;
pub(in crate::server) const MAX_OPEN_ITEMS: usize = 4096;
pub(in crate::server) const MAX_OBJECTS_PER_TICKET: usize = 32;
pub(in crate::server) const SUMMARY_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(in crate::server) const SUMMARY_SCHEMA: &str = "vlite.writer-attempt-work-summary/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReservationRecord {
    pub id: String,
    pub sample_revision: u64,
    pub additional_bytes: u64,
    pub inodes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server) enum SpoolSettle {
    Materialized { bytes: u64 },
    Unsettled { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server) enum UploadKindRecord {
    Baseline,
    Checkpoint,
}

impl<'de> Deserialize<'de> for UploadKindRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            Baseline {},
            Checkpoint {},
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Baseline {} => Self::Baseline,
            Wire::Checkpoint {} => Self::Checkpoint,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct UploadObject {
    pub name: String,
    pub role: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server) enum HeadRecord {
    Advanced { head: HeadRef },
    NotAdvanced,
    Unknown,
}

impl<'de> Deserialize<'de> for HeadRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Empty struct variants enforce unknown-field rejection; serde's unit
        // variants otherwise ignore extra fields even with deny_unknown_fields.
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            Advanced { head: HeadRef },
            NotAdvanced {},
            Unknown {},
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Advanced { head } => Self::Advanced { head },
            Wire::NotAdvanced {} => Self::NotAdvanced,
            Wire::Unknown {} => Self::Unknown,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SupersedingRecord {
    pub set_id: String,
    pub head: HeadRef,
    pub revision: String,
    pub etag: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReclaimRecord {
    pub spool: String,
    pub bytes: u64,
    pub set_id: String,
    pub head: HeadRef,
    pub superseded_by: SupersedingRecord,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server) enum Entry {
    SpoolReserved {
        spool: String,
        source_bytes: u64,
        reservation: ReservationRecord,
    },
    SpoolSettled {
        spool: String,
        reservation_id: String,
        outcome: SpoolSettle,
    },
    UploadsRegistered {
        ticket: String,
        set_id: String,
        upload: UploadKindRecord,
        objects: Vec<UploadObject>,
    },
    UploadsSettled {
        ticket: String,
        confirmed: Vec<String>,
        head: HeadRecord,
    },
    SpoolReclaimed {
        record: ReclaimRecord,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReservedSpool {
    pub source_bytes: u64,
    pub reservation: ReservationRecord,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct OpenTicket {
    pub set_id: String,
    pub upload: UploadKindRecord,
    pub objects: Vec<UploadObject>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct DebtObject {
    pub object: UploadObject,
    pub confirmed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct DebtTicket {
    pub set_id: String,
    pub upload: UploadKindRecord,
    pub head: HeadRecord,
    pub objects: Vec<DebtObject>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct OpenState {
    pub reserved: BTreeMap<String, ReservedSpool>,
    pub materialized: BTreeMap<String, u64>,
    pub tickets: BTreeMap<String, OpenTicket>,
    pub debt: BTreeMap<String, DebtTicket>,
    #[serde(skip)]
    pub last_seq: u64,
}

impl OpenState {
    pub(in crate::server) fn items(&self) -> usize {
        self.reserved.len()
            + self.materialized.len()
            + self
                .tickets
                .values()
                .map(|t| t.objects.len())
                .sum::<usize>()
            + self.debt.values().map(|t| t.objects.len()).sum::<usize>()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    seq: u64,
    entry: Entry,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    schema: String,
    number: u64,
    last_seq: u64,
    state: OpenState,
}

pub(in crate::server) struct WorkJournal {
    dir: PathBuf,
    inner: Mutex<Live>,
}

struct Live {
    state: OpenState,
    file: File,
    entries: u64,
    bytes: u64,
    due: bool,
    #[cfg(test)]
    fault: Option<Fault>,
}

#[cfg(test)]
enum Fault {
    Append(std::io::ErrorKind),
    AfterSummary,
    SummaryCollision,
}

impl WorkJournal {
    pub(in crate::server) fn create(dir: &Path) -> Evidence<Self> {
        create_private_subdir(dir).map_err(create_error)?;
        let file = new_file(&dir.join(name("journal", 1, "log")), b"")?;
        sync_directory(dir).map_err(write_error)?;
        let parent = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        sync_directory(parent).map_err(write_error)?;
        Ok(Self {
            dir: dir.to_owned(),
            inner: Mutex::new(Live {
                state: OpenState::default(),
                file,
                entries: 0,
                bytes: 0,
                due: false,
                #[cfg(test)]
                fault: None,
            }),
        })
    }

    pub(in crate::server) fn append(&self, entry: &Entry) -> Evidence<()> {
        if matches!(entry, Entry::SpoolReclaimed { .. }) {
            return Err(Unknown::Invalid("work journal transition"));
        }
        let mut live = self.inner.lock().expect("journal lock");
        self.append_locked(&mut live, entry)
    }

    pub(in crate::server) fn reclaim(
        &self,
        staging: &Path,
        path: &Path,
        record: &ReclaimRecord,
    ) -> Evidence<()> {
        if !spool_name(&record.spool) {
            return Err(Unknown::Invalid("reclaim: spool name"));
        }
        if path
            .components()
            .ne(staging.join(&record.spool).components())
        {
            return Err(Unknown::Invalid("reclaim: path differs"));
        }
        let mut live = self.inner.lock().expect("journal lock");
        let bytes = live
            .state
            .materialized
            .get(&record.spool)
            .ok_or(Unknown::Invalid("reclaim: not an open materialized spool"))?;
        if *bytes != record.bytes {
            return Err(Unknown::Invalid("reclaim: bytes differ"));
        }
        self.append_locked(
            &mut live,
            &Entry::SpoolReclaimed {
                record: record.clone(),
            },
        )
    }

    pub(in crate::server) fn state(&self) -> OpenState {
        self.inner.lock().expect("journal lock").state.clone()
    }

    fn append_locked(&self, live: &mut Live, entry: &Entry) -> Evidence<()> {
        validate_entry(entry)?;
        check_transition(&live.state, entry)?;
        let seq = live
            .state
            .last_seq
            .checked_add(1)
            .ok_or(Unknown::Invalid("work journal transition"))?;
        let bytes = encode(&Line {
            seq,
            entry: entry.clone(),
        });
        if bytes.len() as u64 > MAX_LINE_BYTES {
            return Err(Unknown::Invalid("work entry too large"));
        }
        if live.due
            || live.entries >= ENTRIES_PER_SEGMENT
            || live.bytes + bytes.len() as u64 > SEGMENT_MAX_BYTES
        {
            live.due = true;
            self.rotate(live)?;
        }
        // Even a sync error may leave a complete, unacknowledged line behind.
        // Only a new summary can safely supersede that ambiguous tail.
        live.due = true;
        live.file.write_all(&bytes).map_err(write_error)?;
        #[cfg(test)]
        if let Some(Fault::Append(kind)) = live.fault.take() {
            return Err(write_error(std::io::Error::from(kind)));
        }
        live.file.sync_data().map_err(write_error)?;
        apply(&mut live.state, entry);
        live.state.last_seq = seq;
        live.entries += 1;
        live.bytes += bytes.len() as u64;
        live.due = false;
        Ok(())
    }

    fn rotate(&self, live: &mut Live) -> Evidence<()> {
        let number = listing(&self.dir, false)?
            .iter()
            .map(|(_, n, _)| *n)
            .max()
            .unwrap_or(1)
            .checked_add(1)
            .ok_or(Unknown::Changed)?;
        let summary_path = self.dir.join(name("summary", number, "json"));
        let bytes = encode(&Summary {
            schema: SUMMARY_SCHEMA.into(),
            number,
            last_seq: live.state.last_seq,
            state: live.state.clone(),
        });
        if bytes.len() as u64 > SUMMARY_MAX_BYTES {
            return Err(Unknown::Invalid("work entry too large"));
        }
        #[cfg(test)]
        if matches!(live.fault, Some(Fault::SummaryCollision)) {
            live.fault = None;
            new_file(&summary_path, b"collision")?;
        }
        new_file(&summary_path, &bytes)?;
        sync_directory(&self.dir).map_err(write_error)?;
        #[cfg(test)]
        if matches!(live.fault, Some(Fault::AfterSummary)) {
            live.fault = None;
            return Err(Unknown::Persistence);
        }
        let file = new_file(&self.dir.join(name("journal", number, "log")), b"")?;
        sync_directory(&self.dir).map_err(write_error)?;
        live.file = file;
        live.entries = 0;
        live.bytes = 0;
        live.due = false;
        Ok(())
    }
}

/// The open state of the journal at `dir`, read without writing anything:
/// the attempt's outstanding work, not an inventory of its files. An
/// unsettled spool leaves it at its settlement, and a reclaimed one when the
/// reclamation is journaled, before the unlink, so either file may remain.
pub(in crate::server) fn read(dir: &Path) -> Evidence<OpenState> {
    let files = listing(dir, true)?;
    let mut summaries: Vec<_> = files.iter().filter(|(summary, _, _)| *summary).collect();
    summaries.sort_by_key(|(_, n, _)| std::cmp::Reverse(*n));
    let mut number = 1;
    let mut state = OpenState::default();
    for (_, n, path) in summaries {
        let bytes = read_bounded(path, SUMMARY_MAX_BYTES)?;
        if bytes.last() != Some(&b'\n') {
            continue;
        }
        let summary: Summary = decode(&bytes)?;
        if summary.schema != SUMMARY_SCHEMA || summary.number != *n {
            return Err(corrupt());
        }
        validate_state(&summary.state)?;
        number = *n;
        state = summary.state;
        state.last_seq = summary.last_seq;
        break;
    }
    if files.iter().any(|(summary, n, _)| !summary && *n > number) {
        return Err(corrupt());
    }
    let Some((_, _, path)) = files
        .iter()
        .find(|(summary, n, _)| !summary && *n == number)
    else {
        if number == 1 && !files.is_empty() {
            return Err(corrupt());
        }
        return Ok(state);
    };
    let bytes = read_bounded(path, SEGMENT_MAX_BYTES)?;
    let mut count = 0;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        if line.last() != Some(&b'\n') {
            if line.len() as u64 >= MAX_LINE_BYTES {
                return Err(corrupt());
            }
            break;
        }
        count += 1;
        if count > ENTRIES_PER_SEGMENT || line.len() as u64 > MAX_LINE_BYTES {
            return Err(corrupt());
        }
        let line: Line = decode(line)?;
        if state.last_seq.checked_add(1) != Some(line.seq) {
            return Err(corrupt());
        }
        validate_entry(&line.entry).map_err(|_| corrupt())?;
        check_transition(&state, &line.entry).map_err(|_| corrupt())?;
        apply(&mut state, &line.entry);
        state.last_seq = line.seq;
    }
    Ok(state)
}

fn name(prefix: &str, number: u64, extension: &str) -> String {
    format!("{prefix}-{number:020}.{extension}")
}

fn encode(value: &impl Serialize) -> Vec<u8> {
    let mut json = serde_json::to_vec(value).expect("journal records serialize");
    let checksum = sha_hex(&json);
    json.push(b'\t');
    json.extend_from_slice(checksum.as_bytes());
    json.push(b'\n');
    json
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Evidence<T> {
    let payload = bytes.strip_suffix(b"\n").ok_or_else(corrupt)?;
    let tab = payload
        .iter()
        .rposition(|&b| b == b'\t')
        .ok_or_else(corrupt)?;
    let (json, checksum) = payload.split_at(tab);
    if checksum.get(1..) != Some(sha_hex(json).as_bytes()) {
        return Err(corrupt());
    }
    serde_json::from_slice(json).map_err(|_| corrupt())
}

fn corrupt() -> Unknown {
    Unknown::Invalid("work journal corrupt")
}

fn write_error(error: std::io::Error) -> Unknown {
    if error.kind() == std::io::ErrorKind::StorageFull {
        Unknown::Capacity
    } else {
        Unknown::Persistence
    }
}

fn create_error(error: std::io::Error) -> Unknown {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        Unknown::Changed
    } else {
        write_error(error)
    }
}

fn new_file(path: &Path, bytes: &[u8]) -> Evidence<File> {
    // The creation handle is also the append handle; no existing name is opened
    // writable, including after a partially successful rotation.
    let mut options = OpenOptions::new();
    options.append(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(create_error)?;
    file.write_all(bytes).map_err(write_error)?;
    file.sync_all().map_err(write_error)?;
    Ok(file)
}

fn listing(dir: &Path, reading: bool) -> Evidence<Vec<(bool, u64, PathBuf)>> {
    let map_error = |error: std::io::Error| {
        if reading {
            if error.kind() == std::io::ErrorKind::NotFound {
                Unknown::Missing("work journal")
            } else {
                Unknown::Unreadable("work journal")
            }
        } else {
            write_error(error)
        }
    };
    fs::read_dir(dir)
        .map_err(map_error)?
        .map(|entry| {
            let entry = entry.map_err(|_| Unknown::Unreadable("work journal"))?;
            if !entry
                .file_type()
                .map_err(|_| Unknown::Unreadable("work journal"))?
                .is_file()
            {
                return Err(corrupt());
            }
            let filename = entry.file_name();
            let filename = filename.to_str().ok_or_else(corrupt)?;
            let (summary, digits) = if let Some(digits) = filename
                .strip_prefix("journal-")
                .and_then(|s| s.strip_suffix(".log"))
            {
                (false, digits)
            } else if let Some(digits) = filename
                .strip_prefix("summary-")
                .and_then(|s| s.strip_suffix(".json"))
            {
                (true, digits)
            } else {
                return Err(corrupt());
            };
            let number = digits.parse::<u64>().map_err(|_| corrupt())?;
            if digits.len() != 20
                || !digits.bytes().all(|b| b.is_ascii_digit())
                || number < if summary { 2 } else { 1 }
            {
                return Err(corrupt());
            }
            Ok((summary, number, entry.path()))
        })
        .collect()
}

fn read_bounded(path: &Path, limit: u64) -> Evidence<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| Unknown::Unreadable("work journal"))?;
    if bytes.len() as u64 > limit {
        return Err(corrupt());
    }
    Ok(bytes)
}

fn bounded(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && inert(s)
}

/// Coordinator ruling 31(c)-C2b: every string the journal persists is
/// JSON-inert printable ASCII, 0x20 to 0x7E without `"` and `\`. Its JSON
/// form is then its own bytes, so B_s items at every field's maximum fit one
/// summary (J14).
fn inert(s: &str) -> bool {
    s.bytes()
        .all(|b| (0x20..=0x7e).contains(&b) && b != b'"' && b != b'\\')
}

/// The ruling's one exception: an ETag is quoted (`"0x8D…"`), so it may hold
/// `"` and `\`, but nothing else outside printable ASCII. Only a reclaim
/// line carries one, and a reclaim closes its spool: no summary holds it,
/// and its line stays bounded by `MAX_LINE_BYTES`.
fn etag(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

fn hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn spool_name(s: &str) -> bool {
    s.strip_prefix("snapshot-")
        .and_then(|s| s.strip_suffix(".vlite"))
        .is_some_and(|s| hex(s, 32))
}

fn valid_head(head: &HeadRef) -> bool {
    bounded(&head.set_id, 256)
        && hex(&head.manifest_sha256, 64)
        && head.index_sha256.as_deref().is_none_or(|s| hex(s, 64))
        && hex(&head.chain_sha256, 64)
}

fn valid_head_record(head: &HeadRecord) -> bool {
    match head {
        HeadRecord::Advanced { head } => valid_head(head),
        HeadRecord::NotAdvanced | HeadRecord::Unknown => true,
    }
}

fn valid_objects(objects: &[UploadObject]) -> bool {
    !objects.is_empty()
        && objects.len() <= MAX_OBJECTS_PER_TICKET
        && objects
            .iter()
            .all(|o| bounded(&o.name, 1024) && bounded(&o.role, 64) && hex(&o.sha256, 64))
        && distinct(objects.iter().map(|o| o.name.as_str()))
}

fn distinct<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    names.into_iter().all(|name| seen.insert(name))
}

fn validate_entry(entry: &Entry) -> Evidence<()> {
    let valid = match entry {
        Entry::SpoolReserved {
            spool, reservation, ..
        } => spool_name(spool) && bounded(&reservation.id, 256),
        Entry::SpoolSettled {
            spool,
            reservation_id,
            outcome,
        } => {
            spool_name(spool)
                && bounded(reservation_id, 256)
                && match outcome {
                    SpoolSettle::Materialized { .. } => true,
                    SpoolSettle::Unsettled { reason } => bounded(reason, 256),
                }
        }
        Entry::UploadsRegistered {
            ticket,
            set_id,
            objects,
            ..
        } => hex(ticket, 32) && bounded(set_id, 256) && valid_objects(objects),
        Entry::UploadsSettled {
            ticket,
            confirmed,
            head,
        } => {
            hex(ticket, 32)
                && confirmed.len() <= MAX_OBJECTS_PER_TICKET
                && confirmed.iter().all(|s| bounded(s, 1024))
                && distinct(confirmed.iter().map(String::as_str))
                && valid_head_record(head)
        }
        Entry::SpoolReclaimed { record } => {
            spool_name(&record.spool)
                && bounded(&record.set_id, 256)
                && valid_head(&record.head)
                && bounded(&record.superseded_by.set_id, 256)
                && valid_head(&record.superseded_by.head)
                && bounded(&record.superseded_by.revision, 256)
                && etag(&record.superseded_by.etag)
        }
    };
    if valid {
        Ok(())
    } else {
        Err(Unknown::Invalid("work entry invalid"))
    }
}

fn check_transition(state: &OpenState, entry: &Entry) -> Evidence<()> {
    let mut opening = 0;
    let valid = match entry {
        Entry::SpoolReserved { spool, .. } => {
            opening = 1;
            !state.reserved.contains_key(spool) && !state.materialized.contains_key(spool)
        }
        Entry::SpoolSettled {
            spool,
            reservation_id,
            ..
        } => state
            .reserved
            .get(spool)
            .is_some_and(|r| r.reservation.id == *reservation_id),
        Entry::UploadsRegistered {
            ticket, objects, ..
        } => {
            opening = objects.len();
            !state.tickets.contains_key(ticket) && !state.debt.contains_key(ticket)
        }
        Entry::UploadsSettled {
            ticket, confirmed, ..
        } => state.tickets.get(ticket).is_some_and(|t| {
            confirmed
                .iter()
                .all(|name| t.objects.iter().any(|o| o.name == *name))
        }),
        Entry::SpoolReclaimed { record } => {
            state.materialized.get(&record.spool) == Some(&record.bytes)
        }
    };
    if !valid {
        return Err(Unknown::Invalid("work journal transition"));
    }
    if opening > 0 && state.items() + opening > MAX_OPEN_ITEMS {
        return Err(Unknown::Invalid("work journal full"));
    }
    Ok(())
}

// Called only after validation, and (for the writer) after the line is synced.
fn apply(state: &mut OpenState, entry: &Entry) {
    match entry {
        Entry::SpoolReserved {
            spool,
            source_bytes,
            reservation,
        } => {
            state.reserved.insert(
                spool.clone(),
                ReservedSpool {
                    source_bytes: *source_bytes,
                    reservation: reservation.clone(),
                },
            );
        }
        Entry::SpoolSettled { spool, outcome, .. } => {
            state.reserved.remove(spool);
            if let SpoolSettle::Materialized { bytes } = outcome {
                state.materialized.insert(spool.clone(), *bytes);
            }
        }
        Entry::UploadsRegistered {
            ticket,
            set_id,
            upload,
            objects,
        } => {
            state.tickets.insert(
                ticket.clone(),
                OpenTicket {
                    set_id: set_id.clone(),
                    upload: upload.clone(),
                    objects: objects.clone(),
                },
            );
        }
        Entry::UploadsSettled {
            ticket,
            confirmed,
            head,
        } => {
            let open = state.tickets.remove(ticket).expect("validated ticket");
            let advanced = matches!(head, HeadRecord::Advanced { .. });
            let objects: Vec<_> = open
                .objects
                .into_iter()
                .filter_map(|object| {
                    let confirmed = confirmed.contains(&object.name);
                    if advanced && confirmed {
                        None
                    } else {
                        Some(DebtObject { object, confirmed })
                    }
                })
                .collect();
            if !objects.is_empty() {
                state.debt.insert(
                    ticket.clone(),
                    DebtTicket {
                        set_id: open.set_id,
                        upload: open.upload,
                        head: head.clone(),
                        objects,
                    },
                );
            }
        }
        Entry::SpoolReclaimed { record } => {
            state.materialized.remove(&record.spool);
        }
    }
}

fn validate_state(state: &OpenState) -> Evidence<()> {
    let valid = state.items() <= MAX_OPEN_ITEMS
        && state.reserved.iter().all(|(spool, r)| {
            spool_name(spool)
                && bounded(&r.reservation.id, 256)
                && !state.materialized.contains_key(spool)
        })
        && state.materialized.keys().all(|s| spool_name(s))
        && state.tickets.iter().all(|(ticket, t)| {
            hex(ticket, 32)
                && bounded(&t.set_id, 256)
                && valid_objects(&t.objects)
                && !state.debt.contains_key(ticket)
        })
        && state.debt.iter().all(|(ticket, t)| {
            hex(ticket, 32)
                && bounded(&t.set_id, 256)
                && valid_head_record(&t.head)
                && valid_objects(
                    &t.objects
                        .iter()
                        .map(|o| o.object.clone())
                        .collect::<Vec<_>>(),
                )
                && (!matches!(t.head, HeadRecord::Advanced { .. })
                    || t.objects.iter().all(|o| !o.confirmed))
        });
    if valid { Ok(()) } else { Err(corrupt()) }
}

#[cfg(test)]
mod tests;
