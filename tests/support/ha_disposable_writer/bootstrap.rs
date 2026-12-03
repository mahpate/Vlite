//! The authentic bootstrap every scenario row starts from (coordinator
//! ruling, option (a)): E=1 to E=2 through the server binary's own operator
//! verbs. The harness never writes authority JSON, and each step's
//! expectations are the previous step's output, never constants.
//!
//! 1. `authority seed-publish` creates the disposable-v1 record, seeds an
//!    empty database, claims E=1 and publishes its baseline as H1. Its
//!    lineage and writer are outputs, so `authority init` is not run. The
//!    receipt it prints must equal the one it staged.
//! 2. `authority show` reads the record back: serving at E=1 with the
//!    receipt's head, no base, this fixture's identity and the profile.
//! 3. `authority prepare-transfer` (S2; `ha-fault-barriers` builds only)
//!    moves it to the next epoch, conditioned on the epoch, revision and
//!    ETag step 2 printed. Its CAS and its readback must be identical. An
//!    unknown outcome fails the bootstrap and is never retried.
//! 4. `authority show` again: R(E), recovering at the next epoch with H1
//!    frozen as the base, no head and no writer, exactly the transfer's
//!    record and ETag.
//!
//! [`check_seeded`], [`check_transferred`] and the parsers are pure, so a
//! self-test refuses each single-field mismatch on synthetic values.

use super::fixture::{AuthorityFiles, Fixture};
use super::{HarnessError, HarnessResult, Kind, fresh_bytes, hex};
use serde_json::{Map, Value};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

/// The seed's vector dimensions.
pub const SEED_DIMENSIONS: usize = 3;
pub const SEED_RECEIPT_SCHEMA: &str = "vlite.tenant-seed-publish-receipt/1";
pub const RECORD_SCHEMA: &str = "vlite.writer-authority/1";
pub const DISPOSABLE_V1: &str = "disposable-v1";
const MAX_RECEIPT_BYTES: u64 = 64 * 1024;
const MAX_ETAG: usize = 256;

/// The record's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Recovering,
    Serving,
}

/// One archived head, as the record names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub epoch: u64,
    pub set_id: String,
    pub manifest_sha256: String,
    pub index_sha256: Option<String>,
    pub sequence: u64,
    pub chain_sha256: String,
}

/// One authority record as `authority show` prints it: whether a writer is
/// present (not its ID), and no claim time. `etag` is the record's current
/// ETag, which a transfer is conditioned on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorityView {
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub epoch: u64,
    pub revision: String,
    pub phase: Phase,
    pub writer_present: bool,
    pub base: Option<Head>,
    pub head: Option<Head>,
    pub writer_profile: Option<String>,
    pub etag: Option<String>,
}

/// One observation the transfer prints, `{"record":…,"etag":…}`: the record
/// as `show` would print it, with its ETag, plus the writer's ID and the
/// claim time that `show` leaves out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub view: AuthorityView,
    pub writer_id: Option<String>,
    pub claimed_unix_ms: Option<u64>,
}

/// What `authority prepare-transfer` printed: its CAS and the readback
/// after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub cas: Observation,
    pub readback: Observation,
}

/// The receipt `authority seed-publish` prints and stages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedReceipt {
    pub seed_receipt_digest: String,
    pub writer_id: String,
    pub epoch: u64,
    pub head: Head,
}

/// One seed publication: its ID, its private staging directory and the
/// receipt it printed, which equals the one it staged.
#[derive(Clone, Debug)]
pub struct SeedPublication {
    pub seed_id: String,
    pub staging: PathBuf,
    pub receipt: SeedReceipt,
}

impl SeedPublication {
    /// The seed database H1 published: the staged file whose SHA-256 the
    /// server checked against the seed's receipt before uploading it. Read
    /// it only; copy it before any use that could change it. The seed is
    /// empty: seed publication supports only the empty initialization.
    pub fn database(&self) -> PathBuf {
        self.staging.join(format!("{}.vlite", self.seed_id))
    }
}

/// A bootstrapped authority: R(E) with H1 as its base.
#[derive(Clone, Debug)]
pub struct Bootstrap {
    pub seed: SeedPublication,
    /// E=1 after the seed publication, serving at H1.
    pub seeded: AuthorityView,
    pub transfer: Transfer,
    /// R(E), as `show` read it back after the transfer.
    pub recovering: AuthorityView,
}

impl Bootstrap {
    /// E, the recovering epoch the rows' writers start at.
    pub fn epoch(&self) -> u64 {
        self.recovering.epoch
    }

    /// H1, the frozen base the rows' writers restore.
    pub fn base(&self) -> &Head {
        self.recovering
            .base
            .as_ref()
            .expect("check_transferred requires the base")
    }

    /// The seed's lineage: an output of the publication, not the files'.
    pub fn lineage(&self) -> &str {
        &self.recovering.lineage
    }
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Recovering => "recovering",
            Self::Serving => "serving",
        }
    }

    fn parse(value: &Value) -> Result<Self, String> {
        match value.as_str() {
            Some("recovering") => Ok(Self::Recovering),
            Some("serving") => Ok(Self::Serving),
            _ => Err(format!("phase {value} is neither recovering nor serving")),
        }
    }
}

impl Head {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let map = fields(
            value,
            &[
                "epoch",
                "set_id",
                "manifest_sha256",
                "index_sha256",
                "sequence",
                "chain_sha256",
            ],
            &[],
        )?;
        let set_id = text(map, "set_id")?;
        if !valid_set_id(&set_id) {
            return Err(format!(
                "set_id {set_id:?} is not <yyyymmdd>T<hhmmss>Z-<16 lowercase hex>"
            ));
        }
        Ok(Self {
            epoch: positive(map, "epoch")?,
            set_id,
            manifest_sha256: hex_field(map, "manifest_sha256", 64)?,
            index_sha256: nullable(map, "index_sha256", |value| hex_value(value, 64))?,
            sequence: number(map, "sequence")?,
            chain_sha256: hex_field(map, "chain_sha256", 64)?,
        })
    }
}

const SUMMARY_FIELDS: [&str; 10] = [
    "schema",
    "installation_id",
    "scope_id",
    "lineage",
    "epoch",
    "revision",
    "phase",
    "writer_present",
    "base",
    "head",
];

const RECORD_FIELDS: [&str; 11] = [
    "schema",
    "installation_id",
    "scope_id",
    "lineage",
    "writer_id",
    "epoch",
    "revision",
    "phase",
    "base",
    "head",
    "claimed_unix_ms",
];

impl AuthorityView {
    /// Parses what `authority show` printed. Every field must be present
    /// and valid, and no other may be; `writer_profile` and `etag` are
    /// optional.
    pub fn parse(value: &Value) -> Result<Self, String> {
        let map = fields(value, &SUMMARY_FIELDS, &["writer_profile", "etag"])?;
        let writer_present = map["writer_present"]
            .as_bool()
            .ok_or("writer_present is not a boolean")?;
        let etag = match map.get("etag") {
            None => None,
            Some(etag) => Some(etag_value(etag)?),
        };
        Self::common(map, writer_present, etag)
    }

    /// The fields `show` and the record share.
    fn common(
        map: &Map<String, Value>,
        writer_present: bool,
        etag: Option<String>,
    ) -> Result<Self, String> {
        if map["schema"] != RECORD_SCHEMA {
            return Err(format!("schema {} is not {RECORD_SCHEMA}", map["schema"]));
        }
        let writer_profile = match map.get("writer_profile") {
            None => None,
            Some(Value::String(profile)) if profile == DISPOSABLE_V1 => Some(profile.clone()),
            Some(profile) => {
                return Err(format!("writer_profile {profile} is not {DISPOSABLE_V1}"));
            }
        };
        let head = |key: &str| {
            nullable(map, key, |value| {
                Head::parse(value).map_err(|error| format!("{key}: {error}"))
            })
        };
        Ok(Self {
            installation_id: id(map, "installation_id")?,
            scope_id: id(map, "scope_id")?,
            lineage: hex_field(map, "lineage", 16)?,
            epoch: positive(map, "epoch")?,
            revision: hex_field(map, "revision", 32)?,
            phase: Phase::parse(&map["phase"])?,
            writer_present,
            base: head("base")?,
            head: head("head")?,
            writer_profile,
            etag,
        })
    }
}

impl Observation {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let outer = fields(value, &["record", "etag"], &[])?;
        let etag = etag_value(&outer["etag"])?;
        let map = fields(&outer["record"], &RECORD_FIELDS, &["writer_profile"])
            .map_err(|error| format!("record: {error}"))?;
        let writer_id = nullable(map, "writer_id", |value| hex_value(value, 32))?;
        let claimed_unix_ms = nullable(map, "claimed_unix_ms", |value| {
            value
                .as_u64()
                .ok_or_else(|| format!("claimed_unix_ms {value} is not a count"))
        })?;
        let view = AuthorityView::common(map, writer_id.is_some(), Some(etag))
            .map_err(|error| format!("record: {error}"))?;
        Ok(Self {
            view,
            writer_id,
            claimed_unix_ms,
        })
    }
}

impl Transfer {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let map = fields(value, &["cas", "readback"], &[])?;
        Ok(Self {
            cas: Observation::parse(&map["cas"]).map_err(|error| format!("cas: {error}"))?,
            readback: Observation::parse(&map["readback"])
                .map_err(|error| format!("readback: {error}"))?,
        })
    }
}

impl SeedReceipt {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let map = fields(
            value,
            &[
                "schema",
                "seed_receipt_digest",
                "writer_id",
                "epoch",
                "head",
            ],
            &[],
        )?;
        if map["schema"] != SEED_RECEIPT_SCHEMA {
            return Err(format!(
                "schema {} is not {SEED_RECEIPT_SCHEMA}",
                map["schema"]
            ));
        }
        Ok(Self {
            seed_receipt_digest: hex_field(map, "seed_receipt_digest", 64)?,
            writer_id: hex_field(map, "writer_id", 32)?,
            epoch: positive(map, "epoch")?,
            head: Head::parse(&map["head"]).map_err(|error| format!("head: {error}"))?,
        })
    }
}

/// The receipt a seed publication printed, which must equal the one it
/// staged, byte for byte once parsed.
pub fn staged_receipt(printed: &Value, staged: &[u8]) -> Result<SeedReceipt, String> {
    let receipt = SeedReceipt::parse(printed)?;
    let staged: Value = serde_json::from_slice(staged)
        .map_err(|error| format!("the staged receipt is not JSON: {error}"))?;
    if &staged != printed {
        return Err("the staged receipt differs from the printed one".into());
    }
    Ok(receipt)
}

/// Step 2: the record a fresh seed publication left, read back by `show`.
pub fn check_seeded(
    installation_id: &str,
    scope_id: &str,
    receipt: &SeedReceipt,
    seeded: &AuthorityView,
) -> Result<(), String> {
    let checks = [
        (
            seeded.installation_id == installation_id,
            "the installation is not the fixture's",
        ),
        (
            seeded.scope_id == scope_id,
            "the scope is not the fixture's",
        ),
        (
            seeded.writer_profile.as_deref() == Some(DISPOSABLE_V1),
            "the record is not marked disposable-v1",
        ),
        (seeded.epoch == 1, "a fresh seed is published at E=1"),
        (
            seeded.epoch == receipt.epoch,
            "the epoch is not the receipt's",
        ),
        (
            receipt.head.epoch == receipt.epoch,
            "the receipt's head is not of its epoch",
        ),
        (seeded.phase == Phase::Serving, "the record is not serving"),
        (seeded.writer_present, "the record names no writer"),
        (seeded.base.is_none(), "a seed has no base"),
        (
            seeded.head.as_ref() == Some(&receipt.head),
            "the head is not the receipt's",
        ),
    ];
    first_failure(&checks)
}

/// Steps 3 and 4, and any later transfer (CLI or control): the transfer's
/// CAS equals its readback and is exactly the successor of `seeded`, the
/// record it was conditioned on: the next epoch, its head (else its base)
/// frozen as the base, no head, no writer, no claim time, the same identity
/// and profile, a new revision and ETag. `show` then reads it back exactly.
pub fn check_transferred(
    seeded: &AuthorityView,
    transfer: &Transfer,
    recovering: &AuthorityView,
) -> Result<(), String> {
    let cas = &transfer.cas;
    let next = &cas.view;
    let frozen = seeded.head.clone().or_else(|| seeded.base.clone());
    let checks = [
        (
            transfer.cas == transfer.readback,
            "the readback differs from the CAS",
        ),
        (
            next.installation_id == seeded.installation_id
                && next.scope_id == seeded.scope_id
                && next.lineage == seeded.lineage
                && next.writer_profile == seeded.writer_profile,
            "the identity or the profile changed",
        ),
        (
            seeded.epoch.checked_add(1) == Some(next.epoch),
            "the epoch is not the next one",
        ),
        (
            next.phase == Phase::Recovering,
            "the record is not recovering",
        ),
        (
            cas.writer_id.is_none() && !next.writer_present,
            "the record still names a writer",
        ),
        (
            cas.claimed_unix_ms.is_none(),
            "the record keeps a claim time",
        ),
        (next.head.is_none(), "the record keeps a head"),
        (
            frozen.is_some() && next.base == frozen,
            "the base is not the seeded head",
        ),
        (
            next.revision != seeded.revision,
            "the revision did not change",
        ),
        (
            next.etag.is_some() && next.etag != seeded.etag,
            "the ETag did not change",
        ),
        (
            recovering == next,
            "show does not read back the transfer's record and ETag",
        ),
    ];
    first_failure(&checks)
}

fn first_failure(checks: &[(bool, &str)]) -> Result<(), String> {
    match checks.iter().find(|(ok, _)| !ok) {
        Some((_, why)) => Err((*why).to_owned()),
        None => Ok(()),
    }
}

fn protocol(what: &str, why: String) -> HarnessError {
    HarnessError::new(Kind::Protocol, format!("{what}: {why}"))
}

impl Fixture {
    /// Step 1: the real `authority seed-publish` for `files`, with a fresh
    /// seed ID and a private staging directory under `files.dir`.
    pub fn seed_publish(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
    ) -> HarnessResult<SeedPublication> {
        let staging = files.dir.join("seed-staging");
        DirBuilder::new()
            .mode(0o700)
            .create(&staging)
            .map_err(|error| HarnessError::io(Kind::Fixture, "create the seed staging", &error))?;
        let seed_id = hex(&fresh_bytes::<16>(Kind::Fixture)?);
        let dimensions = SEED_DIMENSIONS.to_string();
        let mut args: Vec<OsString> = vec!["authority".into(), "seed-publish".into()];
        args.extend(files.store_args());
        args.extend(
            [
                "--installation-id",
                files.installation_id.as_str(),
                "--scope-id",
                files.scope_id.as_str(),
                "--seed-id",
                seed_id.as_str(),
                "--dimensions",
                dimensions.as_str(),
            ]
            .map(OsString::from),
        );
        args.extend([
            OsString::from("--archive-policy-file"),
            files.policy.clone().into(),
            OsString::from("--staging-dir"),
            staging.clone().into(),
        ]);
        let printed = self.operator(label, &args)?;
        let staged = read_bounded(&staging.join(format!("{seed_id}.seed-publish-receipt.json")))?;
        let receipt =
            staged_receipt(&printed, &staged).map_err(|why| protocol("seed-publish", why))?;
        Ok(SeedPublication {
            seed_id,
            staging,
            receipt,
        })
    }

    /// `authority show`, parsed strictly.
    pub fn show(&mut self, label: &str, files: &AuthorityFiles) -> HarnessResult<AuthorityView> {
        let printed = self.show_authority(label, files)?;
        AuthorityView::parse(&printed).map_err(|why| protocol("authority show", why))
    }

    /// Step 3: the real `authority prepare-transfer`, conditioned on the
    /// epoch, revision and ETag of `current`, as `show` printed them. One
    /// shot: a failure, including an unknown outcome, is never retried.
    pub fn prepare_transfer(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
        current: &AuthorityView,
    ) -> HarnessResult<Transfer> {
        let Some(etag) = current.etag.as_deref() else {
            return Err(HarnessError::new(
                Kind::Fixture,
                "authority show printed no etag, and a transfer is conditioned on one",
            ));
        };
        let expected_epoch = current.epoch.to_string();
        let mut args: Vec<OsString> = vec!["authority".into(), "prepare-transfer".into()];
        args.extend(files.store_args());
        args.extend(
            [
                "--expected-epoch",
                expected_epoch.as_str(),
                "--expected-revision",
                current.revision.as_str(),
                "--expected-etag",
                etag,
            ]
            .map(OsString::from),
        );
        let printed = self.operator(label, &args)?;
        Transfer::parse(&printed).map_err(|why| protocol("authority prepare-transfer", why))
    }

    /// Steps 1 to 4: a fresh seed at E=1, transferred to R(E) with H1 as
    /// its base. Its operator children are labelled `<label>-seed`,
    /// `<label>-seeded`, `<label>-transfer` and `<label>-recovering`.
    pub fn bootstrap(&mut self, label: &str, files: &AuthorityFiles) -> HarnessResult<Bootstrap> {
        let seed = self.seed_publish(&format!("{label}-seed"), files)?;
        let seeded = self.show(&format!("{label}-seeded"), files)?;
        check_seeded(
            &files.installation_id,
            &files.scope_id,
            &seed.receipt,
            &seeded,
        )
        .map_err(|why| protocol("the seeded authority", why))?;
        let transfer = self.prepare_transfer(&format!("{label}-transfer"), files, &seeded)?;
        let recovering = self.show(&format!("{label}-recovering"), files)?;
        check_transferred(&seeded, &transfer, &recovering)
            .map_err(|why| protocol("the transferred authority", why))?;
        Ok(Bootstrap {
            seed,
            seeded,
            transfer,
            recovering,
        })
    }
}

fn read_bounded(path: &Path) -> HarnessResult<Vec<u8>> {
    let file = File::open(path)
        .map_err(|error| HarnessError::io(Kind::Protocol, "open the staged receipt", &error))?;
    let meta = fs::symlink_metadata(path)
        .map_err(|error| HarnessError::io(Kind::Protocol, "inspect the staged receipt", &error))?;
    if !meta.is_file() {
        return Err(HarnessError::new(
            Kind::Protocol,
            "the staged receipt is not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECEIPT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| HarnessError::io(Kind::Protocol, "read the staged receipt", &error))?;
    if bytes.len() as u64 > MAX_RECEIPT_BYTES {
        return Err(HarnessError::new(
            Kind::Protocol,
            "the staged receipt exceeds 64 KiB",
        ));
    }
    Ok(bytes)
}

/// The server's set ID: `<yyyymmdd>T<hhmmss>Z-<16 lowercase hex>`.
fn valid_set_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 33
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'T'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'Z'
        && bytes[16] == b'-'
        && bytes[17..]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
}

/// `value` as an object with every `required` field and no field outside
/// `required` and `optional`.
fn fields<'a>(
    value: &'a Value,
    required: &[&str],
    optional: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("{value} is not an object"))?;
    if let Some(extra) = map
        .keys()
        .find(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return Err(format!("unexpected field {extra:?}"));
    }
    if let Some(missing) = required.iter().find(|key| !map.contains_key(**key)) {
        return Err(format!("missing field {missing:?}"));
    }
    Ok(map)
}

fn text(map: &Map<String, Value>, key: &str) -> Result<String, String> {
    map[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{key} is not a string"))
}

fn id(map: &Map<String, Value>, key: &str) -> Result<String, String> {
    let value = text(map, key)?;
    let valid = (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
    if valid {
        Ok(value)
    } else {
        Err(format!("{key} {value:?} is not 1-128 of [A-Za-z0-9._-]"))
    }
}

fn number(map: &Map<String, Value>, key: &str) -> Result<u64, String> {
    map[key]
        .as_u64()
        .ok_or_else(|| format!("{key} {} is not a count", map[key]))
}

fn positive(map: &Map<String, Value>, key: &str) -> Result<u64, String> {
    match number(map, key)? {
        0 => Err(format!("{key} is zero")),
        value => Ok(value),
    }
}

fn hex_value(value: &Value, length: usize) -> Result<String, String> {
    match value.as_str() {
        Some(text)
            if text.len() == length
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
        {
            Ok(text.to_owned())
        }
        _ => Err(format!("{value} is not {length} lowercase hex digits")),
    }
}

fn hex_field(map: &Map<String, Value>, key: &str, length: usize) -> Result<String, String> {
    hex_value(&map[key], length).map_err(|error| format!("{key}: {error}"))
}

fn etag_value(value: &Value) -> Result<String, String> {
    match value.as_str() {
        Some(etag)
            if !etag.is_empty()
                && etag.len() <= MAX_ETAG
                && etag.bytes().all(|byte| byte.is_ascii_graphic()) =>
        {
            Ok(etag.to_owned())
        }
        _ => Err(format!(
            "etag {value} is not 1-{MAX_ETAG} printable characters"
        )),
    }
}

/// `None` for `null`, else `parse` of the value.
fn nullable<T>(
    map: &Map<String, Value>,
    key: &str,
    parse: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match &map[key] {
        Value::Null => Ok(None),
        value => parse(value).map(Some),
    }
}
