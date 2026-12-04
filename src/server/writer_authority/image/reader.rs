//! Read-only inspection of DD-009 attempt witnesses.

use std::{
    fs::{self, Metadata},
    io::ErrorKind,
    path::Path,
};

use super::{
    IMAGE_FILE, INTENTS, QUARANTINE_FILE, RECEIPT_FILE, epoch_name, fingerprint,
    witness::{self, Image, Intent, Quarantine, Receipt, Stage, Witness},
};

#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptView {
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub epoch: u64,
    pub nonce: String,
    pub base_set_id: String,
    pub base_epoch: u64,
    pub base_sequence: u64,
    pub outcome: AttemptOutcome,
}

#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttemptOutcome {
    Claimed(AttemptClaim),
    Quarantined {
        reason: String,
        stage: String,
        claim: Option<AttemptClaim>,
        quarantined_unix_ms: u64,
    },
    Unresolved {
        stage: Option<String>,
    },
}

#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptClaim {
    pub claim_epoch: u64,
    pub claim_revision: String,
    pub writer_id_prefix: String,
    pub claimed_unix_ms: u64,
}

#[doc(hidden)]
pub fn read_attempt(
    root: &Path,
    installation_id: &str,
    scope_id: &str,
    lineage: &str,
    epoch: u64,
    nonce: &str,
) -> Result<AttemptView, String> {
    validate(installation_id, scope_id, lineage, epoch)?;
    validate_nonce(nonce)?;
    let epoch_dir = root
        .join(fingerprint(installation_id, scope_id, lineage))
        .join(epoch_name(epoch));
    if !directories(root, &epoch_dir.join(INTENTS))? {
        return Err(invalid("the attempt intent is missing"));
    }
    let intent: Intent =
        optional_witness(&epoch_dir.join(INTENTS).join(format!("a-{nonce}.json")))?
            .ok_or_else(|| invalid("the attempt intent is missing"))?;
    let identity = &intent.attempt;
    if identity.installation_id != installation_id
        || identity.scope_id != scope_id
        || identity.lineage != lineage
        || identity.epoch != epoch
        || identity.nonce != nonce
    {
        return Err(invalid("the intent does not match the requested attempt"));
    }
    let dir = epoch_dir.join(format!("a-{nonce}"));
    let (image, receipt, quarantine): (Option<Image>, Option<Receipt>, Option<Quarantine>) =
        if directories(root, &dir)? {
            (
                optional_witness(&dir.join(IMAGE_FILE))?,
                optional_witness(&dir.join(RECEIPT_FILE))?,
                optional_witness(&dir.join(QUARANTINE_FILE))?,
            )
        } else {
            (None, None, None)
        };
    for attempt in [
        image.as_ref().map(|value| &value.attempt),
        receipt.as_ref().map(|value| &value.attempt),
        quarantine.as_ref().map(|value| &value.attempt),
    ]
    .into_iter()
    .flatten()
    {
        if attempt != identity {
            return Err(invalid("a witness does not match the attempt intent"));
        }
    }
    let stage = image.as_ref().map(|value| value.stage);
    if receipt.is_some()
        && quarantine.is_none()
        && !matches!(stage, Some(Stage::Restored | Stage::Claimed))
    {
        return Err(invalid("a receipt requires a restored or claimed image"));
    }
    if quarantine
        .as_ref()
        .is_some_and(|q| q.stage == Stage::Claimed)
        && receipt.is_none()
    {
        return Err(invalid("a claimed quarantine requires a receipt"));
    }
    if receipt.is_some()
        && quarantine
            .as_ref()
            .is_some_and(|q| q.stage != Stage::Claimed)
    {
        return Err(invalid("a receipt requires a claimed quarantine"));
    }
    if stage == Some(Stage::Claimed) && receipt.is_none() {
        return Err(invalid("a claimed image requires a receipt"));
    }
    if stage == Some(Stage::Quarantined) && quarantine.is_none() {
        return Err(invalid("a quarantined image requires a quarantine witness"));
    }
    let claim = receipt.map(|receipt| AttemptClaim {
        claim_epoch: receipt.claim_epoch,
        claim_revision: receipt.claim_revision,
        writer_id_prefix: receipt.writer_id[..8].into(),
        claimed_unix_ms: receipt.claimed_unix_ms,
    });
    let outcome = if let Some(quarantine) = quarantine {
        AttemptOutcome::Quarantined {
            reason: quarantine.reason,
            stage: stage_name(quarantine.stage).into(),
            claim,
            quarantined_unix_ms: quarantine.quarantined_unix_ms,
        }
    } else if let Some(claim) = claim {
        AttemptOutcome::Claimed(claim)
    } else {
        AttemptOutcome::Unresolved {
            stage: stage.map(|stage| stage_name(stage).into()),
        }
    };
    Ok(AttemptView {
        installation_id: identity.installation_id.clone(),
        scope_id: identity.scope_id.clone(),
        lineage: identity.lineage.clone(),
        epoch: identity.epoch,
        nonce: identity.nonce.clone(),
        base_set_id: identity.base.set_id.clone(),
        base_epoch: identity.base.epoch,
        base_sequence: identity.base.sequence,
        outcome,
    })
}

#[doc(hidden)]
pub fn read_attempts(
    root: &Path,
    installation_id: &str,
    scope_id: &str,
    lineage: &str,
    epoch: u64,
) -> Result<Vec<AttemptView>, String> {
    validate(installation_id, scope_id, lineage, epoch)?;
    let intents = root
        .join(fingerprint(installation_id, scope_id, lineage))
        .join(epoch_name(epoch))
        .join(INTENTS);
    if !directories(root, &intents)? {
        return Ok(Vec::new());
    }
    let mut nonces = Vec::new();
    for entry in fs::read_dir(&intents).map_err(|_| invalid("cannot list attempt intents"))? {
        let entry = entry.map_err(|_| invalid("cannot inspect an attempt intent entry"))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(nonce) = name
            .strip_prefix("a-")
            .and_then(|name| name.strip_suffix(".json"))
        {
            validate_nonce(nonce)?;
            nonces.push(nonce.to_owned());
        }
    }
    nonces.sort();
    nonces
        .into_iter()
        .map(|nonce| read_attempt(root, installation_id, scope_id, lineage, epoch, &nonce))
        .collect()
}

fn invalid(message: &str) -> String {
    format!("invalid_input: {message}")
}

fn validate(
    installation_id: &str,
    scope_id: &str,
    lineage: &str,
    epoch: u64,
) -> Result<(), String> {
    let id = |value: &str| {
        (1..=128).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    if !id(installation_id) || !id(scope_id) || !hex(lineage, 16) || epoch == 0 {
        return Err(invalid("invalid attempt identity"));
    }
    Ok(())
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_nonce(nonce: &str) -> Result<(), String> {
    if !hex(nonce, 32) || nonce.bytes().all(|b| b == b'0') {
        return Err(invalid("invalid attempt nonce"));
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid("cannot inspect an attempt path")),
    }
}

pub(super) fn linked(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn directories(root: &Path, path: &Path) -> Result<bool, String> {
    let mut current = root.to_path_buf();
    let mut components = path
        .strip_prefix(root)
        .expect("attempt paths are below the supplied root")
        .components();
    loop {
        let Some(metadata) = metadata(&current)? else {
            return Ok(false);
        };
        if linked(&metadata) || !metadata.is_dir() {
            return Err(invalid("an attempt path is not a real directory"));
        }
        let Some(component) = components.next() else {
            return Ok(true);
        };
        current.push(component);
    }
}

fn optional_witness<T: Witness>(path: &Path) -> Result<Option<T>, String> {
    let Some(metadata) = metadata(path)? else {
        return Ok(None);
    };
    if linked(&metadata) || !metadata.is_file() {
        return Err(invalid("an attempt witness is not a regular file"));
    }
    witness::read(path).map(Some)
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Intent => "intent",
        Stage::Restored => "restored",
        Stage::Claimed => "claimed",
        Stage::Quarantined => "quarantined",
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use crate::server::writer_authority::image::{
        IMAGE_FILE, INTENTS, QUARANTINE_FILE, RECEIPT_FILE, epoch_name, fingerprint,
        witness::{
            self, AttemptRecord, BaseRef, Image, Intent, Quarantine, Receipt, Restored, Stage,
            Witness,
        },
    };

    const INSTALL: &str = "install";
    const SCOPE: &str = "scope";
    const LINEAGE: &str = "0123456789abcdef";
    const NONCE: &str = "11111111111111111111111111111111";

    struct Layout {
        temp: tempfile::TempDir,
        root: PathBuf,
        epoch: PathBuf,
        dir: PathBuf,
        intent: Intent,
    }

    impl Layout {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().to_path_buf();
            Self::with_root(temp, root)
        }

        fn with_root(temp: tempfile::TempDir, root: PathBuf) -> Self {
            let epoch = root
                .join(fingerprint(INSTALL, SCOPE, LINEAGE))
                .join(epoch_name(2));
            let dir = epoch.join(format!("a-{NONCE}"));
            fs::create_dir_all(epoch.join(INTENTS)).unwrap();
            fs::create_dir(&dir).unwrap();
            let intent = Intent {
                schema: witness::INTENT_SCHEMA.into(),
                attempt: AttemptRecord {
                    installation_id: INSTALL.into(),
                    scope_id: SCOPE.into(),
                    lineage: LINEAGE.into(),
                    target: serde_json::from_value(serde_json::json!({
                        "account": "vlitebackup", "container": "vlite-data",
                        "coordination_container": "vlite-meta", "prefix": "vlite/prod/"
                    }))
                    .unwrap(),
                    epoch: 2,
                    nonce: NONCE.into(),
                    revision: "b".repeat(32),
                    etag: "etag".into(),
                    base: BaseRef {
                        set_id: "20261202T000000Z-0123456789abcdef".into(),
                        epoch: 1,
                        sequence: 4,
                        manifest_sha256: "c".repeat(64),
                    },
                },
                created_unix_ms: 10,
            };
            let layout = Self {
                temp,
                root,
                epoch,
                dir,
                intent,
            };
            layout.write_intent();
            layout
        }

        fn intent_path(&self) -> PathBuf {
            self.epoch.join(INTENTS).join(format!("a-{NONCE}.json"))
        }

        fn write_intent(&self) {
            fs::write(self.intent_path(), witness::encode(&self.intent).unwrap()).unwrap();
        }

        fn put<T: Witness>(&self, name: &str, value: &T) {
            fs::write(self.dir.join(name), witness::encode(value).unwrap()).unwrap();
        }

        fn image(&self, stage: Stage) -> Image {
            Image {
                schema: witness::IMAGE_SCHEMA.into(),
                attempt: self.intent.attempt.clone(),
                stage,
                restored: matches!(stage, Stage::Restored | Stage::Claimed).then(|| Restored {
                    commits: 4,
                    bytes: 42,
                    database_sha256: "d".repeat(64),
                }),
                created_unix_ms: 10,
            }
        }

        fn receipt(&self) -> Receipt {
            Receipt {
                schema: witness::RECEIPT_SCHEMA.into(),
                attempt: self.intent.attempt.clone(),
                writer_id: "e".repeat(32),
                claim_epoch: self.intent.attempt.epoch,
                claim_revision: "f".repeat(32),
                claimed_unix_ms: 20,
            }
        }

        fn quarantine(&self, stage: Stage) -> Quarantine {
            Quarantine {
                schema: witness::QUARANTINE_SCHEMA.into(),
                attempt: self.intent.attempt.clone(),
                reason: "writer_fenced".into(),
                stage,
                quarantined_unix_ms: 30,
            }
        }

        fn read(&self) -> Result<AttemptView, String> {
            read_attempt(&self.root, INSTALL, SCOPE, LINEAGE, 2, NONCE)
        }
    }

    fn refuses<T: std::fmt::Debug>(result: Result<T, String>) {
        assert!(result.unwrap_err().starts_with("invalid_input: "));
    }

    fn expected_claim() -> AttemptClaim {
        AttemptClaim {
            claim_epoch: 2,
            claim_revision: "f".repeat(32),
            writer_id_prefix: "e".repeat(8),
            claimed_unix_ms: 20,
        }
    }

    #[test]
    fn outcomes_and_crash_windows() {
        let l = Layout::new();
        fs::remove_dir(&l.dir).unwrap();
        let initial = l.read().unwrap();
        assert_eq!(
            initial,
            AttemptView {
                installation_id: INSTALL.into(),
                scope_id: SCOPE.into(),
                lineage: LINEAGE.into(),
                epoch: 2,
                nonce: NONCE.into(),
                base_set_id: l.intent.attempt.base.set_id.clone(),
                base_epoch: 1,
                base_sequence: 4,
                outcome: AttemptOutcome::Unresolved { stage: None },
            }
        );
        fs::create_dir(&l.dir).unwrap();
        for stage in [Stage::Intent, Stage::Restored] {
            l.put(IMAGE_FILE, &l.image(stage));
            assert_eq!(
                l.read().unwrap().outcome,
                AttemptOutcome::Unresolved {
                    stage: Some(
                        if stage == Stage::Intent {
                            "intent"
                        } else {
                            "restored"
                        }
                        .into()
                    ),
                }
            );
        }
        l.put(RECEIPT_FILE, &l.receipt());
        for stage in [Stage::Restored, Stage::Claimed] {
            l.put(IMAGE_FILE, &l.image(stage));
            assert_eq!(
                l.read().unwrap().outcome,
                AttemptOutcome::Claimed(expected_claim())
            );
        }
        l.put(QUARANTINE_FILE, &l.quarantine(Stage::Claimed));
        for stage in [Stage::Claimed, Stage::Quarantined] {
            l.put(IMAGE_FILE, &l.image(stage));
            assert_eq!(
                l.read().unwrap().outcome,
                AttemptOutcome::Quarantined {
                    reason: "writer_fenced".into(),
                    stage: "claimed".into(),
                    claim: Some(expected_claim()),
                    quarantined_unix_ms: 30,
                }
            );
        }
        fs::remove_file(l.dir.join(RECEIPT_FILE)).unwrap();
        for stage in [Stage::Intent, Stage::Restored] {
            l.put(QUARANTINE_FILE, &l.quarantine(stage));
            assert_eq!(
                l.read().unwrap().outcome,
                AttemptOutcome::Quarantined {
                    reason: "writer_fenced".into(),
                    stage: if stage == Stage::Intent {
                        "intent"
                    } else {
                        "restored"
                    }
                    .into(),
                    claim: None,
                    quarantined_unix_ms: 30,
                }
            );
        }
    }

    #[test]
    fn rejects_inconsistent_witness_combinations() {
        for (stage, receipt, quarantine) in [
            (None, true, None),
            (Some(Stage::Intent), true, None),
            (Some(Stage::Quarantined), true, None),
            (None, false, Some(Stage::Claimed)),
            (Some(Stage::Restored), true, Some(Stage::Intent)),
            (Some(Stage::Restored), true, Some(Stage::Restored)),
            (Some(Stage::Claimed), false, None),
            (Some(Stage::Claimed), false, Some(Stage::Intent)),
            (Some(Stage::Quarantined), false, None),
        ] {
            let l = Layout::new();
            if let Some(stage) = stage {
                l.put(IMAGE_FILE, &l.image(stage));
            }
            if receipt {
                l.put(RECEIPT_FILE, &l.receipt());
            }
            if let Some(stage) = quarantine {
                l.put(QUARANTINE_FILE, &l.quarantine(stage));
            }
            refuses(l.read());
        }
    }

    fn change_identity(a: &mut AttemptRecord, field: usize) {
        match field {
            0 => a.installation_id.push('x'),
            1 => a.scope_id.push('x'),
            2 => a.lineage = "a".repeat(16),
            3 => a.epoch = 3,
            4 => a.nonce = "2".repeat(32),
            5 => a.target.prefix = "other/".into(),
            6 => a.revision = "a".repeat(32),
            7 => a.etag.push('x'),
            8 => a.base.set_id = "20261203T000000Z-0123456789abcdef".into(),
            9 => a.base.epoch = 2,
            10 => a.base.sequence += 1,
            11 => a.base.manifest_sha256 = "a".repeat(64),
            _ => unreachable!(),
        }
    }

    #[test]
    fn identities_must_match_requested_path_and_every_witness() {
        for field in 0..5 {
            let mut l = Layout::new();
            change_identity(&mut l.intent.attempt, field);
            l.write_intent();
            refuses(l.read());
        }
        for field in 0..12 {
            for kind in 0..3 {
                let mut l = Layout::new();
                if field == 9 {
                    let epoch = l.epoch.with_file_name(epoch_name(3));
                    fs::rename(&l.epoch, &epoch).unwrap();
                    l.epoch = epoch;
                    l.dir = l.epoch.join(format!("a-{NONCE}"));
                    l.intent.attempt.epoch = 3;
                    l.write_intent();
                }
                match kind {
                    0 => {
                        let mut image = l.image(Stage::Intent);
                        change_identity(&mut image.attempt, field);
                        l.put(IMAGE_FILE, &image);
                    }
                    1 => {
                        l.put(IMAGE_FILE, &l.image(Stage::Restored));
                        let mut receipt = l.receipt();
                        change_identity(&mut receipt.attempt, field);
                        receipt.claim_epoch = receipt.attempt.epoch;
                        l.put(RECEIPT_FILE, &receipt);
                    }
                    _ => {
                        let mut quarantine = l.quarantine(Stage::Intent);
                        change_identity(&mut quarantine.attempt, field);
                        l.put(QUARANTINE_FILE, &quarantine);
                    }
                }
                refuses(read_attempt(
                    l.temp.path(),
                    INSTALL,
                    SCOPE,
                    LINEAGE,
                    l.intent.attempt.epoch,
                    NONCE,
                ));
            }
        }
    }

    #[test]
    fn intent_required_and_listing_sorted_skipping_foreign_directories() {
        let l = Layout::new();
        fs::remove_file(l.intent_path()).unwrap();
        refuses(l.read());
        assert!(
            read_attempts(l.temp.path(), INSTALL, SCOPE, LINEAGE, 2)
                .unwrap()
                .is_empty()
        );
        for nonce in ["3".repeat(32), "2".repeat(32), NONCE.into()] {
            let mut intent = l.intent.clone();
            intent.attempt.nonce = nonce.clone();
            fs::write(
                l.epoch.join(INTENTS).join(format!("a-{nonce}.json")),
                witness::encode(&intent).unwrap(),
            )
            .unwrap();
        }
        fs::create_dir(l.epoch.join(format!("a-{}", "4".repeat(32)))).unwrap();
        fs::write(l.epoch.join(INTENTS).join("unrelated"), b"foreign").unwrap();
        let views = read_attempts(l.temp.path(), INSTALL, SCOPE, LINEAGE, 2).unwrap();
        assert_eq!(
            views.iter().map(|v| v.nonce.clone()).collect::<Vec<_>>(),
            [NONCE.into(), "2".repeat(32), "3".repeat(32)]
        );
        assert!(
            read_attempts(l.temp.path(), INSTALL, SCOPE, LINEAGE, 3)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn validates_inputs_before_touching_missing_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("missing");
        for id in [
            "".into(),
            "x".repeat(129),
            "a/b".into(),
            "a\\b".into(),
            "\u{e9}".into(),
        ] {
            refuses(read_attempt(&root, &id, SCOPE, LINEAGE, 2, NONCE));
            refuses(read_attempt(&root, INSTALL, &id, LINEAGE, 2, NONCE));
            refuses(read_attempts(&root, &id, SCOPE, LINEAGE, 2));
            refuses(read_attempts(&root, INSTALL, &id, LINEAGE, 2));
        }
        for lineage in ["a", "ABCDEF0123456789", "../0123456789abc"] {
            refuses(read_attempt(&root, INSTALL, SCOPE, lineage, 2, NONCE));
            refuses(read_attempts(&root, INSTALL, SCOPE, lineage, 2));
        }
        for nonce in [
            "0".repeat(32),
            "A".repeat(32),
            "1".repeat(31),
            "../x".into(),
        ] {
            refuses(read_attempt(&root, INSTALL, SCOPE, LINEAGE, 2, &nonce));
        }
        refuses(read_attempt(&root, INSTALL, SCOPE, LINEAGE, 0, NONCE));
        refuses(read_attempts(&root, INSTALL, SCOPE, LINEAGE, 0));
        assert_eq!(
            read_attempt(&root, INSTALL, SCOPE, LINEAGE, 2, NONCE).unwrap_err(),
            "invalid_input: the attempt intent is missing"
        );
        assert_eq!(
            read_attempts(&root, INSTALL, SCOPE, LINEAGE, 2).unwrap(),
            Vec::new()
        );
        assert!(!root.exists());
    }

    #[test]
    fn refuses_nonregular_witnesses_and_nondirectories() {
        let l = Layout::new();
        for name in [IMAGE_FILE, RECEIPT_FILE, QUARANTINE_FILE] {
            fs::create_dir(l.dir.join(name)).unwrap();
            refuses(l.read());
            fs::remove_dir(l.dir.join(name)).unwrap();
        }
        fs::remove_file(l.intent_path()).unwrap();
        fs::create_dir(l.intent_path()).unwrap();
        refuses(l.read());
        refuses(read_attempts(l.temp.path(), INSTALL, SCOPE, LINEAGE, 2));
        fs::remove_dir(l.intent_path()).unwrap();
        l.write_intent();
        fs::remove_dir(&l.dir).unwrap();
        fs::write(&l.dir, b"not a directory").unwrap();
        refuses(l.read());
    }

    #[cfg(any(unix, windows))]
    fn link(source: &Path, destination: &Path, directory: bool) -> bool {
        #[cfg(unix)]
        {
            let _ = directory;
            std::os::unix::fs::symlink(source, destination).unwrap();
            true
        }
        #[cfg(windows)]
        {
            let result = if directory {
                std::os::windows::fs::symlink_dir(source, destination)
            } else {
                std::os::windows::fs::symlink_file(source, destination)
            };
            match result {
                Ok(()) => true,
                Err(error) if error.raw_os_error() == Some(1314) => {
                    eprintln!("SKIP symlink test: Windows symlink privilege unavailable");
                    false
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn accepts_linked_ancestors_above_root() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        fs::create_dir(&real).unwrap();
        let ancestor = temp.path().join("link");
        if !link(&real, &ancestor, true) {
            return;
        }
        let root = ancestor.join("root");
        let linked = Layout::with_root(temp, root);
        let unlinked = Layout::new();
        for claimed in [false, true] {
            if claimed {
                for layout in [&linked, &unlinked] {
                    layout.put(IMAGE_FILE, &layout.image(Stage::Claimed));
                    layout.put(RECEIPT_FILE, &layout.receipt());
                }
            }
            let expected = unlinked.read().unwrap();
            assert_eq!(
                expected.outcome,
                if claimed {
                    AttemptOutcome::Claimed(expected_claim())
                } else {
                    AttemptOutcome::Unresolved { stage: None }
                }
            );
            assert_eq!(linked.read().unwrap(), expected);
            assert_eq!(
                read_attempts(&linked.root, INSTALL, SCOPE, LINEAGE, 2).unwrap(),
                read_attempts(&unlinked.root, INSTALL, SCOPE, LINEAGE, 2).unwrap()
            );
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn refuses_linked_directories_and_witnesses() {
        for component in 0..5 {
            let l = Layout::new();
            let path = match component {
                0 => l.temp.path().to_path_buf(),
                1 => l.epoch.parent().unwrap().to_path_buf(),
                2 => l.epoch.clone(),
                3 => l.epoch.join(INTENTS),
                _ => l.dir.clone(),
            };
            let moved = tempfile::tempdir().unwrap();
            let target = moved.path().join("real");
            fs::rename(&path, &target).unwrap();
            if !link(&target, &path, true) {
                fs::rename(&target, &path).unwrap();
                return;
            }
            refuses(l.read());
            if component != 4 {
                refuses(read_attempts(l.temp.path(), INSTALL, SCOPE, LINEAGE, 2));
            }
        }
        for name in ["intent", IMAGE_FILE, RECEIPT_FILE, QUARANTINE_FILE] {
            let l = Layout::new();
            let path = if name == "intent" {
                l.intent_path()
            } else {
                l.dir.join(name)
            };
            if path.exists() {
                fs::remove_file(&path).unwrap();
            }
            let target = l.temp.path().join("real.json");
            fs::write(&target, witness::encode(&l.intent).unwrap()).unwrap();
            if !link(&target, &path, false) {
                return;
            }
            refuses(l.read());
        }
    }

    #[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
    #[test]
    fn real_attempt_round_trip() {
        use crate::server::writer_authority::image;
        let temp = tempfile::tempdir().unwrap();
        let root = image::root::validate_root(&temp.path().join("images")).unwrap();
        let l = Layout::new();
        let read = || {
            read_attempt(root.path(), INSTALL, SCOPE, LINEAGE, 2, NONCE)
                .unwrap()
                .outcome
        };
        let mut attempt = image::Attempt::allocate(&root, l.intent.attempt.clone(), 10).unwrap();
        assert_eq!(
            read(),
            AttemptOutcome::Unresolved {
                stage: Some("intent".into())
            }
        );
        attempt
            .restored(l.image(Stage::Restored).restored.unwrap())
            .unwrap();
        assert_eq!(
            read(),
            AttemptOutcome::Unresolved {
                stage: Some("restored".into())
            }
        );
        let receipt = attempt
            .receipt(
                &crate::server::authority::Claim {
                    writer_id: "e".repeat(32),
                    epoch: 2,
                    revision: "f".repeat(32),
                },
                20,
            )
            .unwrap();
        attempt.claimed(&receipt).unwrap();
        assert_eq!(read(), AttemptOutcome::Claimed(expected_claim()));
        attempt.quarantine("writer_fenced: stopped".into(), 30);
        assert_eq!(
            read(),
            AttemptOutcome::Quarantined {
                reason: "writer_fenced".into(),
                stage: "claimed".into(),
                claim: Some(expected_claim()),
                quarantined_unix_ms: 30,
            }
        );
    }
}
