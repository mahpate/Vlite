use super::*;
use crate::server::cloud_backup::{ObjectStore, fake::Memory, sha_hex};
use std::sync::Arc;

const BYTES: &[u8] = br#"{"account":"account","container":"data","prefix":"seed/"}"#;

const TENANT: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";

/// A complete seed publication's arguments with `tail` appended. No path is
/// read: every case here refuses before the target.
fn seed_args(tail: &[&str]) -> Vec<OsString> {
    [
        "seed-publish",
        "--target-file",
        "target.json",
        "--installation-id",
        "0123456789abcdef",
        "--scope-id",
        "scope",
        "--archive-policy-file",
        "policy.json",
        "--staging-dir",
        "staging",
        "--seed-id",
        "0123456789abcdef0123456789abcdef",
        "--dimensions",
        "3",
    ]
    .iter()
    .chain(tail)
    .map(OsString::from)
    .collect()
}

/// `args`' refusal, which must come before the target is connected.
fn refused_before_connect(args: &[OsString]) -> String {
    authority_command_with(args, |_, _| {
        panic!("a refused approval must not reach the target")
    })
    .unwrap_err()
}

fn usage(detail: &str) -> String {
    format!("invalid_arguments: {detail}; usage: {AUTHORITY_USAGE}")
}

/// WP-B1, design section 2: the approval is the explicit, versioned pair,
/// both or neither, checked before the target is connected. A refusal
/// names the flag and the form it needs, with the usage, and never the
/// value given.
#[test]
fn b1_cli_approval_pair_is_explicit_versioned_and_seed_only() {
    assert!(approval(&mut BTreeMap::new()).unwrap().is_none());
    let tenant = usage("--tenant-id must be 32 lowercase hexadecimal characters");
    for value in [
        TENANT.to_uppercase(),
        TENANT[1..].to_owned(),
        format!("{TENANT}0"),
        format!("g{}", &TENANT[1..]),
        String::new(),
        "not-a-tenant-secret".to_owned(),
    ] {
        let args = seed_args(&["--tenant-id", &value, "--approve-no-readers", "absent-v1"]);
        assert_eq!(refused_before_connect(&args), tenant, "{value:?}");
    }
    let version = usage("--approve-no-readers must be absent-v1");
    for value in [
        "absent-v2",
        "ABSENT-v1",
        "Absent-V1",
        "absent",
        " absent-v1",
        "absent-v1 ",
        "",
        "not-a-version-secret",
    ] {
        let args = seed_args(&["--tenant-id", TENANT, "--approve-no-readers", value]);
        assert_eq!(refused_before_connect(&args), version, "{value:?}");
    }
    let together = usage("--tenant-id and --approve-no-readers are required together");
    for tail in [
        ["--tenant-id", TENANT],
        ["--approve-no-readers", "absent-v1"],
    ] {
        assert_eq!(refused_before_connect(&seed_args(&tail)), together);
    }
    // Strictly parsed: a missing value or a repeated flag.
    assert_eq!(
        refused_before_connect(&seed_args(&["--tenant-id", TENANT, "--approve-no-readers"])),
        usage("--approve-no-readers needs a value")
    );
    assert_eq!(
        refused_before_connect(&seed_args(&[
            "--tenant-id",
            TENANT,
            "--tenant-id",
            TENANT,
            "--approve-no-readers",
            "absent-v1"
        ])),
        usage("--tenant-id is given more than once")
    );
    // Seed-only: on every other verb the pair is not an option (argument 3).
    for verb in ["init", "show", "prepare-transfer"] {
        let args = [
            verb,
            "--target-file",
            "target.json",
            "--tenant-id",
            TENANT,
            "--approve-no-readers",
            "absent-v1",
        ]
        .map(OsString::from);
        assert_eq!(
            refused_before_connect(&args),
            usage("argument 3 is not an option of this command"),
            "{verb}"
        );
    }
}

#[test]
fn b1_bind_target_requires_exact_consistent_bytes_and_connected_target() {
    use sha2::{Digest, Sha256};
    let target: Target = serde_json::from_slice(BYTES).unwrap();
    assert_eq!(
        bind_target(Some(BYTES), Some(BYTES), &target).unwrap(),
        <[u8; 32]>::from(Sha256::digest(BYTES))
    );
    let equivalent = [BYTES, b" "].concat();
    assert_eq!(
        serde_json::from_slice::<Target>(&equivalent).unwrap(),
        target
    );
    assert_eq!(
        bind_target(Some(BYTES), Some(&equivalent), &target).unwrap_err(),
        INCONSISTENT
    );
    assert_eq!(
        bind_target(Some(&equivalent), Some(&equivalent), &target).unwrap(),
        <[u8; 32]>::from(Sha256::digest(&equivalent))
    );
    let oversized = [BYTES, &vec![b' '; 65_537]].concat();
    assert_eq!(
        bind_target(Some(&oversized), Some(&oversized), &target).unwrap_err(),
        INCONSISTENT
    );
    let other: Target =
        serde_json::from_slice(br#"{"account":"other","container":"data","prefix":"seed/"}"#)
            .unwrap();
    for (before, after, retained) in [
        (Some(BYTES), Some(&b"{}"[..]), &target),
        (Some(BYTES), Some(BYTES), &other),
        (None, Some(BYTES), &target),
        (Some(BYTES), None, &target),
        (Some(&b"{"[..]), Some(&b"{"[..]), &target),
    ] {
        assert_eq!(
            bind_target(before, after, retained).unwrap_err(),
            INCONSISTENT
        );
    }
}

/// An argument that is not valid Unicode on this platform.
#[cfg(any(unix, windows))]
fn not_unicode() -> OsString {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[0xd800])
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![0xff])
    }
}

/// A pair value that is not Unicode is refused like any other malformed
/// value of its flag, before the target is connected.
#[cfg(any(unix, windows))]
#[test]
fn b1_an_approval_that_is_not_unicode_refuses_before_connect() {
    let pair = |tenant: OsString, version: OsString| {
        let mut args = seed_args(&[]);
        args.extend([
            OsString::from("--tenant-id"),
            tenant,
            OsString::from("--approve-no-readers"),
            version,
        ]);
        refused_before_connect(&args)
    };
    assert_eq!(
        pair(not_unicode(), "absent-v1".into()),
        usage("--tenant-id must be 32 lowercase hexadecimal characters")
    );
    assert_eq!(
        pair(TENANT.into(), not_unicode()),
        usage("--approve-no-readers must be absent-v1")
    );
}

/// S7a finding 1 (coordinator ruling): the seed's installation ID is the
/// one its disposable writers' archive runtime seeds, 16 lowercase
/// hexadecimal characters. Any other is refused with that runtime's text
/// before the target is connected, with or without the approval pair, so
/// nothing is seeded, approved or written, and the value is never echoed.
#[test]
fn an_installation_id_no_archive_runtime_can_seed_refuses_before_connect() {
    let refusal = usage("installation-id must be 16 lowercase hexadecimal characters");
    for installation in [
        "do-not-echo-this-secret",
        "installation",
        "0123456789ABCDEF",
        "0123456789abcde",
        "0123456789abcdef0",
        "0123456789abcdeg",
        "",
    ] {
        for tail in [
            &[][..],
            &["--tenant-id", TENANT, "--approve-no-readers", "absent-v1"],
        ] {
            let mut args = seed_args(tail);
            let at = args
                .iter()
                .position(|arg| arg == "--installation-id")
                .unwrap();
            args[at + 1] = installation.into();
            assert_eq!(
                refused_before_connect(&args),
                refusal,
                "{installation:?} {tail:?}"
            );
        }
    }
}

/// Review 28357fb0 F2 (Amendment 1): with the real connector, an approved
/// publication refuses every target file the connection cannot read with
/// exactly `connect`'s consistency text: a malformed file, one with an
/// unknown field and one that is not a valid target. A credential refusal
/// keeps its own code, and the unapproved publication's diagnostics are
/// unchanged.
#[test]
fn b1_an_approved_publication_refuses_every_unreadable_target_with_one_text() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    let run = |approved: bool, key: Option<&Path>| {
        let mut values = BTreeMap::from([
            ("--target-file", target.clone().into_os_string()),
            ("--installation-id", OsString::from("0123456789abcdef")),
            ("--scope-id", OsString::from("scope")),
            (
                "--archive-policy-file",
                dir.path().join("policy.json").into_os_string(),
            ),
            ("--staging-dir", dir.path().as_os_str().to_owned()),
            (
                "--seed-id",
                OsString::from("0123456789abcdef0123456789abcdef"),
            ),
            ("--dimensions", OsString::from("3")),
        ]);
        if approved {
            values.insert("--tenant-id", OsString::from(TENANT));
            values.insert("--approve-no-readers", OsString::from("absent-v1"));
        }
        if let Some(key) = key {
            values.insert("--shared-key-file", key.as_os_str().to_owned());
        }
        command(values, WriterAuthority::connect).unwrap_err()
    };
    for bytes in [
        &b"{"[..],
        br#"{"account":"account","container":"data","prefix":"seed/","extra":1}"#,
        br#"{"account":"","container":"data","prefix":"seed/"}"#,
    ] {
        let case = String::from_utf8_lossy(bytes);
        std::fs::write(&target, bytes).unwrap();
        assert_eq!(run(true, None), INCONSISTENT, "{case}");
        let legacy = run(false, None);
        assert!(
            legacy.starts_with("invalid_target: ") && legacy != INCONSISTENT,
            "{case}: {legacy}"
        );
    }
    // A credential refusal is not the target's.
    std::fs::write(&target, BYTES).unwrap();
    let error = run(true, Some(&dir.path().join("missing.key")));
    assert!(error.starts_with("invalid_shared_key: "), "{error}");
}

/// A fake emulator target (coordination prefix `test/`) over in-memory
/// stores, as the authority tests' seeding fixture: its target file, a
/// disposable writer's archive policy for it and an empty staging
/// directory.
struct Fake {
    dir: tempfile::TempDir,
    meta: Arc<Memory>,
    data: Arc<Memory>,
}

fn fake_target() -> Value {
    json!({"account":"devstoreaccount1","container":"vlite-data",
        "coordination_container":"vlite-meta","prefix":"test/",
        "endpoint":"http://127.0.0.1:1/devstoreaccount1","auth":"emulator_shared_key"})
}

impl Fake {
    fn new() -> Self {
        let fake = Self {
            dir: tempfile::tempdir().unwrap(),
            meta: Arc::new(Memory::default()),
            data: Arc::new(Memory::default()),
        };
        std::fs::create_dir(fake.dir.path().join("staging")).unwrap();
        std::fs::write(fake.path("target.json"), fake_target().to_string()).unwrap();
        let policy = json!({"target": fake_target(), "enabled": true, "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": 60},
            "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576}});
        std::fs::write(fake.path("policy.json"), policy.to_string()).unwrap();
        fake
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// What `WriterAuthority::connect` builds for [`fake_target`].
    fn connected(&self) -> WriterAuthority {
        WriterAuthority {
            store: AuthorityStore::new(self.meta.clone(), "test/".into()),
            target: serde_json::from_value(fake_target()).unwrap(),
            sets: Sets::new(self.meta.clone(), self.data.clone(), false, "test/".into()),
            prepared: None,
            policy: None,
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: None,
            encryption_key: None,
        }
    }

    /// A valid publication's arguments, with the approval pair or without.
    fn args(&self, approved: bool) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![
            "seed-publish".into(),
            "--target-file".into(),
            self.path("target.json").into(),
            "--installation-id".into(),
            "0123456789abcdef".into(),
            "--scope-id".into(),
            "scope".into(),
            "--archive-policy-file".into(),
            self.path("policy.json").into(),
            "--staging-dir".into(),
            self.path("staging").into(),
            "--seed-id".into(),
            "0123456789abcdef0123456789abcdef".into(),
            "--dimensions".into(),
            "3".into(),
        ];
        if approved {
            args.extend(
                ["--tenant-id", TENANT, "--approve-no-readers", "absent-v1"].map(OsString::from),
            );
        }
        args
    }

    /// Nothing was seeded or written: the staging directory and both stores
    /// are still empty.
    fn untouched(&self) -> bool {
        std::fs::read_dir(self.path("staging"))
            .unwrap()
            .next()
            .is_none()
            && self.meta.names().is_empty()
            && self.data.names().is_empty()
    }
}

/// Amendment 1, through the command: with the explicit pair, seed
/// publication captures the ABSENT origin bound to the exact bytes of the
/// target file it connected with (never a re-serialization of the target),
/// and prints the `/2` receipt. Without the pair it is the unchanged `/1`
/// publication, and no origin is written.
#[test]
fn b1_an_approved_publication_binds_the_target_bytes_it_connected_with() {
    let fake = Fake::new();
    // The same target in other bytes: only the file's own bytes bind.
    let bytes = serde_json::to_vec_pretty(&fake_target()).unwrap();
    std::fs::write(fake.path("target.json"), &bytes).unwrap();
    let printed = authority_command_with(&fake.args(true), |_, _| Ok(fake.connected())).unwrap();
    assert_eq!(printed["schema"], "vlite.tenant-seed-publish-receipt/2");
    let origin = format!("test/seed-origins/v1/{TENANT}/");
    let request = fake
        .meta
        .names()
        .into_iter()
        .filter(|name| name.starts_with(&origin))
        .map(|name| {
            serde_json::from_slice::<Value>(&fake.meta.get(&name, 1 << 16).unwrap().bytes).unwrap()
        })
        .find(|record| record["schema"] == "vlite.seed-absent-request/1")
        .expect("the approval request is retained");
    assert_eq!(request["tenant_id"], TENANT);
    assert_eq!(request["archive_target_sha256"], sha_hex(&bytes));

    let legacy = Fake::new();
    let printed =
        authority_command_with(&legacy.args(false), |_, _| Ok(legacy.connected())).unwrap();
    assert_eq!(printed["schema"], "vlite.tenant-seed-publish-receipt/1");
    let names = legacy.meta.names();
    assert!(
        names
            .iter()
            .all(|name| !name.starts_with("test/seed-origins/")),
        "{names:?}"
    );
}

/// Amendment 1, through the command: an approved publication refuses with
/// `connect`'s own text, before anything is seeded or written, when the
/// target file is not the one it connected with: rewritten during the
/// connection, removed during it, or swapped and restored around it, so the
/// bytes match but the connected target does not.
#[test]
fn b1_an_approved_publication_refuses_a_target_that_changes_while_it_connects() {
    let other = || {
        let mut target = fake_target();
        target["prefix"] = json!("other/");
        target
    };
    for case in ["rewritten", "removed", "swapped and restored"] {
        let fake = Fake::new();
        let file = fake.path("target.json");
        let error = authority_command_with(&fake.args(true), |_, _| {
            let mut authority = fake.connected();
            match case {
                "rewritten" => std::fs::write(&file, other().to_string()).unwrap(),
                "removed" => std::fs::remove_file(&file).unwrap(),
                _ => authority.target = serde_json::from_value(other()).unwrap(),
            }
            Ok(authority)
        })
        .unwrap_err();
        assert_eq!(error, INCONSISTENT, "{case}");
        assert!(fake.untouched(), "{case}");
    }
}
