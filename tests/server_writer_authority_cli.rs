#![cfg(feature = "server")]

use serde_json::Value;
use std::process::Command;

/// Starts the server with `args` and `env` (with the token, serve-mode,
/// admin-directory and writer-profile settings cleared first), expects a
/// failed start, and returns its last stderr line, the JSON refusal.
fn startup_line(args: &[&str], env: &[(&str, &str)]) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .args(args)
        .env_remove("VLITE_SERVE_MODE")
        .env_remove("VLITE_ADMIN_DIR")
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env_remove("VLITE_WRITER_PROFILE");
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stderr.contains("do-not-echo-this-secret"), "{stderr}");
    serde_json::from_str(stderr.lines().last().unwrap())
        .unwrap_or_else(|_| panic!("no JSON error: {stderr}"))
}

/// [`startup_line`]'s `error`.
fn startup_error(args: &[&str], env: &[(&str, &str)]) -> String {
    let line = startup_line(args, env);
    line["error"]
        .as_str()
        .unwrap_or_else(|| panic!("{line}"))
        .to_owned()
}

fn refused(args: &[&str], code: &str) {
    let error = startup_error(args, &[]);
    assert!(error.starts_with(&format!("{code}: ")), "{error}");
}

/// A well-formed measured capacity profile (`vlite.writer-image-capacity/1`,
/// decision 24(d)) whose platform is no real one: it parses, and any start
/// that reaches its platform comparison refuses it.
fn capacity_document() -> Value {
    serde_json::json!({
        "schema": "vlite.writer-image-capacity/1",
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "cli-fixture.1",
        "measurement_sha256": "c".repeat(64),
        "platform": {"os": "none", "architecture": "none", "filesystem": "none",
            "binary_sha256": "0".repeat(64)},
        "budget_bytes": 1u64 << 40, "overhead_bytes": 1u64 << 20,
        "free_reserve_bytes": 1u64 << 20,
        "restore_envelope": {
            "max_database_bytes": 1u64 << 30, "max_bundle_bytes": 1u64 << 30,
            "max_replay_segment_bytes": 1u64 << 30, "max_restored_bytes": 1u64 << 31,
            "additional_peak_bytes": 1u64 << 32, "additional_peak_inodes": 64
        }
    })
}

#[test]
fn authority_cli_refuses_arguments_and_invalid_targets_without_side_effects() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("missing.json");
    let target = target.to_str().unwrap();
    for args in [
        vec!["authority"],
        vec!["authority", "unknown"],
        vec!["authority", "init"],
        vec!["authority", "show"],
        vec!["authority", "show", "--lineage", "do-not-echo-this-secret"],
        vec![
            "authority",
            "show",
            "--target-file",
            target,
            "--target-file",
            target,
        ],
        vec![
            "authority",
            "init",
            "--target-file",
            target,
            "--installation-id",
            "id",
        ],
    ] {
        refused(&args, "invalid_arguments");
    }
    refused(
        &["authority", "show", "--target-file", target],
        "invalid_target",
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

/// CR-S5-S2b: `authority init --writer-profile legacy|disposable-v1` is
/// validated before the target is read. A bad, repeated or missing value is
/// `invalid_arguments` and is never echoed, `show` refuses the flag, and both
/// values get as far as reading the target (missing here: `invalid_target`).
#[test]
fn authority_init_writer_profile_is_validated_before_the_target_is_read() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("missing.json");
    let target = target.to_str().unwrap();
    let init = [
        "authority",
        "init",
        "--target-file",
        target,
        "--installation-id",
        "fedcba9876543210",
        "--scope-id",
        "scope",
        "--lineage",
        "0123456789abcdef",
    ];
    let expect = |args: &[&str], code: &str, says: &str| {
        let error = startup_error(args, &[]);
        assert!(
            error.starts_with(&format!("{code}: ")) && error.contains(says),
            "{args:?}: {error}"
        );
    };
    for value in ["legacy", "disposable-v1"] {
        expect(
            &[&init[..], &["--writer-profile", value]].concat(),
            "invalid_target",
            "",
        );
    }
    let bad = "--writer-profile must be legacy or disposable-v1";
    for value in ["bogus", "Disposable-v1", "", "do-not-echo-this-secret"] {
        expect(
            &[&init[..], &["--writer-profile", value]].concat(),
            "invalid_arguments",
            bad,
        );
    }
    expect(
        &[&init[..], &["--writer-profile"]].concat(),
        "invalid_arguments",
        "--writer-profile needs a value",
    );
    expect(
        &[
            &init[..],
            &["--writer-profile", "legacy", "--writer-profile", "legacy"],
        ]
        .concat(),
        "invalid_arguments",
        "--writer-profile is given more than once",
    );
    expect(
        &[
            "authority",
            "show",
            "--target-file",
            target,
            "--writer-profile",
            "legacy",
        ],
        "invalid_arguments",
        "is not an option of this command",
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

/// S7a finding 1 (coordinator ruling): a `disposable-v1` target's
/// installation ID is its writer's archive runtime's, 16 lowercase
/// hexadecimal characters. `init` refuses any other before the target is
/// read, with the runtime's own text and without echoing the value. A legacy
/// target keeps the general ID rule.
#[test]
fn a_disposable_init_refuses_an_installation_id_its_archive_cannot_seed() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("missing.json");
    let target = target.to_str().unwrap();
    let init = |installation: &str, profile: &[&str]| {
        let args = [
            "authority",
            "init",
            "--target-file",
            target,
            "--installation-id",
            installation,
            "--scope-id",
            "scope",
            "--lineage",
            "0123456789abcdef",
        ];
        startup_error(&[&args[..], profile].concat(), &[])
    };
    let disposable = ["--writer-profile", "disposable-v1"];
    for installation in [
        "do-not-echo-this-secret",
        "installation",
        "0123456789ABCDEF",
        "0123456789abcde",
        "0123456789abcdef0",
        "0123456789abcdeg",
        "",
    ] {
        let error = init(installation, &disposable);
        assert!(
            error.starts_with(
                "invalid_arguments: installation-id must be 16 lowercase hexadecimal characters; usage: "
            ),
            "{installation:?}: {error}"
        );
        assert!(!error.contains("do-not-echo-this-secret"), "{error}");
    }
    let reaches_the_target = |error: String| {
        assert!(error.starts_with("invalid_target: "), "{error}");
    };
    reaches_the_target(init("0123456789abcdef", &disposable));
    for profile in [&[][..], &["--writer-profile", "legacy"]] {
        reaches_the_target(init("installation", profile));
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn startup_authority_options_are_validated_before_creating_a_database() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("never-created.vlite");
    let missing = directory.path().join("missing-target.json");
    let base = [
        database.to_str().unwrap(),
        "--insecure-local",
        "--create-if-missing",
        "1",
        "--authority-target-file",
        missing.to_str().unwrap(),
    ];
    for extra in [
        vec![],
        vec!["--serve-mode", "reader"],
        vec!["--serve-mode", "writer", "--grpc-bind", "127.0.0.1:0"],
        vec!["--serve-mode", "writer", "--authority-recheck-ms", "499"],
        vec!["--serve-mode", "writer", "--authority-recheck-ms", "60001"],
        vec![
            "--serve-mode",
            "writer",
            "--authority-recheck-ms",
            "do-not-echo-this-secret",
        ],
    ] {
        refused(
            &[base.as_slice(), extra.as_slice()].concat(),
            "invalid_arguments",
        );
    }

    // A writer without durable commits has no archived base to restore from.
    refused(
        &[
            base.as_slice(),
            &["--serve-mode", "writer", "--durability", "none"],
        ]
        .concat(),
        "writer_authority_base_unverified",
    );
    refused(
        &[base.as_slice(), &["--serve-mode", "writer"]].concat(),
        "invalid_target",
    );
    for extra in [
        vec!["--authority-recheck-ms", "500"],
        vec!["--authority-shared-key-file", "do-not-echo-this-secret"],
        vec!["--authority-target-file"],
    ] {
        refused(
            &[&base[..4], &["--serve-mode", "writer"], extra.as_slice()].concat(),
            "invalid_arguments",
        );
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn archive_policy_startup_refusals_precede_listening_and_database_creation() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("never-created.vlite");
    let target = directory.path().join("target.json");
    let policy = directory.path().join("policy.json");
    let key = directory.path().join("emulator.key");
    std::fs::write(
        &key,
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
    )
    .unwrap();
    let target_value = serde_json::json!({
        "account":"devstoreaccount1", "container":"data",
        "coordination_container":"coordination", "prefix":"writer/",
        "endpoint":"http://127.0.0.1:10010/devstoreaccount1", "auth":"emulator_shared_key"
    });
    std::fs::write(&target, target_value.to_string()).unwrap();
    let base = [
        database.to_str().unwrap(),
        "--insecure-local",
        "--archive-policy-file",
        policy.to_str().unwrap(),
    ];
    refused(&base, "invalid_arguments");
    refused(
        &[base.as_slice(), &["--serve-mode", "writer"]].concat(),
        "invalid_arguments",
    );
    refused(
        &[
            base.as_slice(),
            &["--authority-target-file", target.to_str().unwrap()],
        ]
        .concat(),
        "invalid_arguments",
    );
    let args = [
        base.as_slice(),
        &[
            "--serve-mode",
            "writer",
            "--authority-target-file",
            target.to_str().unwrap(),
            "--authority-shared-key-file",
            key.to_str().unwrap(),
        ],
    ]
    .concat();
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args(&args)
        .env("VLITE_ADMIN_DIR", directory.path().join("admin"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--archive-policy-file is for writers without VLITE_ADMIN_DIR")
    );
    refused(&args, "invalid_arguments");
    for contents in [
            "{".to_owned(),
            serde_json::json!({"target":target_value,"enabled":true,"unknown":true}).to_string(),
            serde_json::json!({"target":target_value,"enabled":true,"archive":{"enabled":false}}).to_string(),
            serde_json::json!({"target":target_value,"enabled":false,"archive":{"enabled":true}}).to_string(),
            serde_json::json!({"target":target_value,"enabled":true,"interval_secs":299,"archive":{"enabled":true}}).to_string(),
            " ".repeat(65537),
        ] {
            std::fs::write(&policy, contents).unwrap();
            refused(&args, "invalid_arguments");
        }
    let mut changed = target_value.clone();
    changed["prefix"] = serde_json::json!("other/");
    std::fs::write(
        &policy,
        serde_json::json!({
            "target":changed,"enabled":true,"archive":{"enabled":true}
        })
        .to_string(),
    )
    .unwrap();
    refused(&args, "writer_authority_target_mismatch");
    assert!(!database.exists());
    assert!(!directory.path().join("admin").exists());
}

/// DD-009 S2 section 1 and decisions 11 and 22c: the writer profile and its
/// image root are validated before any side effect. The flag wins over
/// `VLITE_WRITER_PROFILE`; `disposable-v1` takes no database path, never
/// creates one, and needs its image root, the writer authority, an archive
/// policy (its budget) and, from slice C (decision 24(d)), its capacity file;
/// the image root and the capacity file are refused without it. A complete
/// start whose root cannot be verified (its parent is missing) refuses with
/// its typed status before the authority store is contacted, anything is
/// created or any listener binds.
#[test]
fn writer_profile_is_validated_before_any_side_effect() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    let (root, target, policy, key, database, capacity) = (
        path("missing/writer-images"),
        path("target.json"),
        path("policy.json"),
        path("emulator.key"),
        path("never-created.vlite"),
        path("capacity.json"),
    );
    // A well-formed capacity file: the root is refused before its platform
    // is compared.
    std::fs::write(&capacity, capacity_document().to_string()).unwrap();
    // Never contacted: every case stops before the authority is read.
    let target_value = serde_json::json!({
        "account":"devstoreaccount1", "container":"data",
        "coordination_container":"coordination", "prefix":"writer/",
        "endpoint":"http://127.0.0.1:10010/devstoreaccount1", "auth":"emulator_shared_key"
    });
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(
        &key,
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
    )
    .unwrap();
    let budget = serde_json::json!({"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576});
    let disposable_policy = serde_json::json!({
        "target": target_value, "enabled": true, "drill_every": 0,
        "archive": {"enabled": true}, "disposable_writer": budget,
    });
    std::fs::write(&policy, disposable_policy.to_string()).unwrap();
    // A port this test holds: a start that bound a listener before its
    // refusal would fail with that bind instead.
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = held.local_addr().unwrap().to_string();
    let profile = ["--writer-profile", "disposable-v1"];
    let image = [
        "--writer-image-root",
        root.as_str(),
        "--writer-image-capacity-file",
        capacity.as_str(),
    ];
    let rest = [
        "--serve-mode",
        "writer",
        "--insecure-local",
        "--authority-target-file",
        target.as_str(),
        "--archive-policy-file",
        policy.as_str(),
        "--authority-shared-key-file",
        key.as_str(),
        "--bind",
        bind.as_str(),
    ];
    let complete = [&profile[..], &image, &rest].concat();
    let expect = |args: &[&str], env: &[(&str, &str)], code: &str, says: &str| {
        let error = startup_error(args, env);
        assert!(
            error.starts_with(&format!("{code}: ")) && error.contains(says),
            "{args:?} {env:?}: {error}"
        );
    };
    let unverified = "writer_image_root_unverified";
    let invalid = "invalid_arguments";

    // Selected by the flag or the environment, a complete start refuses the
    // unverifiable root, typed.
    let by_env = [&image[..], &rest].concat();
    let env = [("VLITE_WRITER_PROFILE", "disposable-v1")];
    for (args, env) in [(&complete, &[][..]), (&by_env, &env[..])] {
        let line = startup_line(args, env);
        assert_eq!(line["code"], unverified, "{line}");
        assert_eq!(line["status"], 409, "{line}");
        assert!(
            line["error"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{unverified}: "))
        );
    }

    // Values: exactly legacy or disposable-v1, once, never echoed.
    let bad_value = "--writer-profile must be legacy or disposable-v1";
    for value in [
        "bogus",
        "Disposable-v1",
        "disposable-v2",
        "",
        "do-not-echo-this-secret",
    ] {
        let args = [&["--writer-profile", value][..], &image, &rest].concat();
        expect(&args, &[], invalid, bad_value);
    }
    expect(&["--writer-profile"], &[], invalid, "needs a value");
    for repeated in [&profile[..], &image[..2], &image[2..]] {
        expect(
            &[&complete[..], repeated].concat(),
            &[],
            invalid,
            "duplicate",
        );
    }
    for flag in ["--writer-image-root", "--writer-image-capacity-file"] {
        expect(
            &[&complete[..], &[flag]].concat(),
            &[],
            invalid,
            "needs a value",
        );
    }
    let bad_env = "VLITE_WRITER_PROFILE must be legacy or disposable-v1";
    for value in ["bogus", "do-not-echo-this-secret"] {
        let env = [("VLITE_WRITER_PROFILE", value)];
        expect(
            &[database.as_str(), "--insecure-local"],
            &env,
            invalid,
            bad_env,
        );
        expect(&by_env, &env, invalid, bad_env);
        // The flag wins: the environment is not read.
        expect(&complete, &env, unverified, "");
    }
    // The image root needs disposable-v1.
    let legacy_writer = [
        database.as_str(),
        "--insecure-local",
        "--serve-mode",
        "writer",
        "--authority-target-file",
        target.as_str(),
    ];
    let says = "--writer-image-root needs --writer-profile disposable-v1";
    let legacy = [&legacy_writer[..], &image[..2]].concat();
    expect(&legacy, &[], invalid, says);
    expect(
        &legacy,
        &[("VLITE_WRITER_PROFILE", "legacy")],
        invalid,
        says,
    );
    let flag_legacy = [&legacy[..], &["--writer-profile", "legacy"]].concat();
    expect(&flag_legacy, &env, invalid, says);
    // So does the capacity file (slice C): a legacy writer never reads one.
    let says = "--writer-image-capacity-file needs --writer-profile disposable-v1";
    let legacy = [&legacy_writer[..], &image[2..]].concat();
    expect(&legacy, &[], invalid, says);
    let flag_legacy = [&legacy[..], &["--writer-profile", "legacy"]].concat();
    expect(&flag_legacy, &env, invalid, says);
    // Legacy keeps its database path first.
    let no_path = "the legacy writer profile needs <database-path> first";
    expect(
        &["--writer-profile", "legacy", "--insecure-local"],
        &[],
        invalid,
        no_path,
    );
    let flag_legacy = [&image[..], &rest, &["--writer-profile", "legacy"]].concat();
    expect(&flag_legacy, &env, invalid, "");

    // What disposable-v1 refuses and requires.
    let no_database = "disposable-v1 takes no <database-path>";
    expect(
        &[&[database.as_str()][..], &complete].concat(),
        &[],
        invalid,
        no_database,
    );
    expect(
        &[&[database.as_str()][..], &by_env].concat(),
        &env,
        invalid,
        no_database,
    );
    let creates = "disposable-v1 cannot be used with --create-if-missing/--create-format";
    for extra in [&["--create-if-missing", "1"][..], &["--create-format", "5"]] {
        expect(&[&complete[..], extra].concat(), &[], invalid, creates);
    }
    expect(
        &[&profile[..], &rest].concat(),
        &[],
        invalid,
        "requires --writer-image-root",
    );
    expect(
        &[&profile[..], &image[..2], &rest].concat(),
        &[],
        invalid,
        "requires --writer-image-capacity-file",
    );
    let without_policy = [&profile[..], &image, &rest[..5]].concat();
    expect(
        &without_policy,
        &[],
        invalid,
        "requires --archive-policy-file",
    );
    let without_target = [&profile[..], &image, &rest[..3], &rest[5..]].concat();
    expect(
        &without_target,
        &[],
        invalid,
        "require --authority-target-file",
    );
    let standalone = [&profile[..], &image, &rest[2..]].concat();
    expect(&standalone, &[], invalid, "require --serve-mode writer");
    let reader = [&standalone[..], &["--serve-mode", "reader"]].concat();
    expect(&reader, &[], invalid, "require --serve-mode writer");
    let grpc = [&complete[..], &["--grpc-bind", "127.0.0.1:0"]].concat();
    expect(&grpc, &[], invalid, "--grpc-bind");
    let in_memory = [&complete[..], &["--durability", "none"]].concat();
    expect(
        &in_memory,
        &[],
        "writer_authority_base_unverified",
        "--durability none",
    );
    drop(held);
    let mut left: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "capacity.json",
            "emulator.key",
            "policy.json",
            "target.json"
        ],
        "nothing was created"
    );
}

/// Decision 27: DD-009 v1 tenants are not memory tenants. A disposable-v1
/// start with a memory-bindings file, from `--memory-bindings-file` or
/// `VLITE_MEMORY_BINDINGS_FILE` (the profile from the flag or the
/// environment), refuses with its typed 409 before the image root is
/// created, the authority store is contacted or any listener binds; neither
/// the bindings file nor the capacity file is read.
#[test]
fn disposable_writers_refuse_memory_bindings_before_any_side_effect() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    let (root, target, policy, key, bindings, capacity) = (
        path("writer-images"),
        path("target.json"),
        path("policy.json"),
        path("emulator.key"),
        path("bindings.json"),
        path("never-read-capacity.json"),
    );
    // Never contacted: every case stops before the authority is read.
    let target_value = serde_json::json!({
        "account":"devstoreaccount1", "container":"data",
        "coordination_container":"coordination", "prefix":"writer/",
        "endpoint":"http://127.0.0.1:10010/devstoreaccount1", "auth":"emulator_shared_key"
    });
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(
        &key,
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
    )
    .unwrap();
    let disposable_policy = serde_json::json!({
        "target": target_value, "enabled": true, "drill_every": 0,
        "archive": {"enabled": true},
        "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576},
    });
    std::fs::write(&policy, disposable_policy.to_string()).unwrap();
    std::fs::write(&bindings, "do-not-echo-this-secret").unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = held.local_addr().unwrap().to_string();
    let rest = [
        "--writer-image-root",
        root.as_str(),
        "--writer-image-capacity-file",
        capacity.as_str(),
        "--serve-mode",
        "writer",
        "--insecure-local",
        "--authority-target-file",
        target.as_str(),
        "--archive-policy-file",
        policy.as_str(),
        "--authority-shared-key-file",
        key.as_str(),
        "--bind",
        bind.as_str(),
    ];
    let complete = [&["--writer-profile", "disposable-v1"][..], &rest].concat();
    let flag = [
        &complete[..],
        &["--memory-bindings-file", bindings.as_str()],
    ]
    .concat();
    let profile = ("VLITE_WRITER_PROFILE", "disposable-v1");
    let file = ("VLITE_MEMORY_BINDINGS_FILE", bindings.as_str());
    for (args, env) in [
        (&flag[..], &[][..]),
        (&complete[..], &[file][..]),
        (&rest[..], &[profile, file][..]),
    ] {
        let line = startup_line(args, env);
        assert_eq!(
            line["code"], "writer_memory_bindings_unsupported",
            "{args:?} {env:?}: {line}"
        );
        assert_eq!(line["status"], 409, "{line}");
    }
    drop(held);
    let mut left: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "bindings.json",
            "emulator.key",
            "policy.json",
            "target.json"
        ],
        "nothing was created"
    );
}

/// Decision 24(d), slice C: a disposable-v1 start loads its capacity file at
/// the precheck, and compares the file's platform with this binary on the
/// root's filesystem, both before the authority store is contacted or any
/// listener binds. Each refusal is `writer_image_capacity_invalid` (409) and
/// never echoes the file.
/// - A missing, non-regular, malformed or oversized file refuses before the
///   root exists.
/// - A well-formed file for another platform refuses once the root has
///   validated, before the volume's capacity ledger exists. Only where a
///   root can validate: Linux, and fault-barrier builds.
#[test]
fn disposable_capacity_files_are_checked_before_the_authority_is_read() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    let (root, target, policy, key, capacity) = (
        path("writer-images"),
        path("target.json"),
        path("policy.json"),
        path("emulator.key"),
        path("capacity.json"),
    );
    // Never contacted: every case stops before the authority is read.
    let target_value = serde_json::json!({
        "account":"devstoreaccount1", "container":"data",
        "coordination_container":"coordination", "prefix":"writer/",
        "endpoint":"http://127.0.0.1:10010/devstoreaccount1", "auth":"emulator_shared_key"
    });
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(
        &key,
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
    )
    .unwrap();
    let disposable_policy = serde_json::json!({
        "target": target_value, "enabled": true, "drill_every": 0,
        "archive": {"enabled": true},
        "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576},
    });
    std::fs::write(&policy, disposable_policy.to_string()).unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = held.local_addr().unwrap().to_string();
    let args = [
        "--writer-profile",
        "disposable-v1",
        "--writer-image-root",
        root.as_str(),
        "--writer-image-capacity-file",
        capacity.as_str(),
        "--serve-mode",
        "writer",
        "--insecure-local",
        "--authority-target-file",
        target.as_str(),
        "--archive-policy-file",
        policy.as_str(),
        "--authority-shared-key-file",
        key.as_str(),
        "--bind",
        bind.as_str(),
    ];
    let capacity_refused = |case: &str| {
        let line = startup_line(&args, &[]);
        assert_eq!(
            line["code"], "writer_image_capacity_invalid",
            "{case}: {line}"
        );
        assert_eq!(line["status"], 409, "{case}: {line}");
    };
    capacity_refused("missing");
    std::fs::create_dir(&capacity).unwrap();
    capacity_refused("a directory");
    std::fs::remove_dir(&capacity).unwrap();
    let mut unknown = capacity_document();
    unknown["platform"]["secret"] = serde_json::json!("do-not-echo-this-secret");
    for (case, bytes) in [
        ("malformed", b"{\"do-not-echo-this-secret\"".to_vec()),
        ("oversized", vec![b' '; 16 * 1024 + 1]),
        ("an unknown field", unknown.to_string().into_bytes()),
    ] {
        std::fs::write(&capacity, bytes).unwrap();
        capacity_refused(case);
    }
    assert!(
        !std::path::Path::new(&root).exists(),
        "the root is not created"
    );
    #[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
    {
        std::fs::write(&capacity, capacity_document().to_string()).unwrap();
        capacity_refused("another platform");
        let created: Vec<_> = std::fs::read_dir(&root).unwrap().collect();
        assert!(created.is_empty(), "no capacity ledger: {created:?}");
    }
    drop(held);
}
