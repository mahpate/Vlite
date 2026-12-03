use super::*;

const BYTES: &[u8] = br#"{"account":"account","container":"data","prefix":"seed/"}"#;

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

#[test]
fn b1_cli_approval_pair_is_explicit_versioned_and_seed_only() {
    assert!(approval(&mut BTreeMap::new()).unwrap().is_none());
    for (tenant, version) in [
        (Some("11111111111111111111111111111111"), None),
        (None, Some("absent-v1")),
        (Some("11111111111111111111111111111111"), Some("absent-v2")),
        (Some("11111111111111111111111111111111"), Some("ABSENT-v1")),
        (Some("not-a-tenant-secret"), Some("absent-v1")),
    ] {
        let mut values = BTreeMap::new();
        if let Some(value) = tenant {
            values.insert("--tenant-id", OsString::from(value));
        }
        if let Some(value) = version {
            values.insert("--approve-no-readers", OsString::from(value));
        }
        let error = command(values, |_, _| panic!("must refuse before connect")).unwrap_err();
        assert!(error.starts_with("invalid_arguments:"));
        assert!(!error.contains("not-a-tenant-secret"));
    }
    for verb in ["init", "show", "prepare-transfer"] {
        let args = [
            verb,
            "--tenant-id",
            "11111111111111111111111111111111",
            "--approve-no-readers",
            "absent-v1",
        ]
        .map(OsString::from);
        assert!(authority_command_with(&args, |_, _| panic!("wrong verb connected")).is_err());
    }
    let args = [
        "seed-publish",
        "--tenant-id",
        "11111111111111111111111111111111",
        "--approve-no-readers",
        "absent-v1",
    ];
    for tail in [
        vec!["--approve-no-readers", "absent-v1"],
        vec!["--tenant-id", "11111111111111111111111111111111"],
        vec!["--lineage", "0000000000000001"],
    ] {
        let args: Vec<OsString> = args.iter().chain(tail.iter()).map(OsString::from).collect();
        assert!(authority_command_with(&args, |_, _| panic!("invalid flags connected")).is_err());
    }
    let args = args[..args.len() - 1]
        .iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    assert!(authority_command_with(&args, |_, _| panic!("missing value connected")).is_err());
}

#[cfg(windows)]
#[test]
fn b1_non_utf16_approval_refuses_before_connect() {
    use std::os::windows::ffi::OsStringExt;
    let values = BTreeMap::from([
        ("--tenant-id", OsString::from_wide(&[0xd800])),
        ("--approve-no-readers", OsString::from("absent-v1")),
    ]);
    assert!(command(values, |_, _| panic!("invalid UTF-16 connected")).is_err());
}

#[cfg(unix)]
#[test]
fn b1_non_utf8_approval_refuses_before_connect() {
    use std::os::unix::ffi::OsStringExt;
    let values = BTreeMap::from([
        ("--tenant-id", OsString::from_vec(vec![0xff])),
        ("--approve-no-readers", OsString::from("absent-v1")),
    ]);
    assert!(command(values, |_, _| panic!("invalid UTF-8 connected")).is_err());
}
