use super::*;
use crate::server::principal_envelope::tests as env;
use archive_target::tests::bound;

/// File-free modes are explicit and cannot carry connection overrides.
#[test]
fn ready_config_is_files_or_an_exact_named_mode() {
    let parse = |value: Value| serde_json::from_value::<Config>(value);
    let duplicate = r#"{"gateway_trust_file":"first","gateway_trust_file":"second","authority_target_file":"authority.json"}"#;
    assert!(serde_json::from_str::<Config>(duplicate).is_err());
    assert!(matches!(parse(json!("installed")), Ok(Config::Installed)));
    assert!(matches!(parse(json!("successor")), Ok(Config::Successor)));
    let files = parse(json!({"gateway_trust_file": "trust.json",
        "authority_target_file": "authority.json"}));
    assert!(matches!(
        files,
        Ok(Config::Files(Files {
            authority_key: None,
            ..
        }))
    ));
    for wrong in [
        json!("Successor"),
        json!("successor "),
        json!(["successor"]),
        json!({"successor":true}),
        json!("Installed"),
        json!(" installed"),
        json!("files"),
        json!(""),
        json!(null),
        json!(true),
        json!(0),
        json!(["installed"]),
        json!(["trust.json", "authority.json", null, null]),
        json!({"installed": true}),
        json!({"gateway_trust_file": "trust.json"}),
    ] {
        assert!(parse(wrong.clone()).is_err(), "{wrong}");
    }
}

const AUDIENCE: &str = "https://contoso-writer.example";

/// The record-bound archive and control projection of
/// `archive_target::tests::linked`.
const ARCHIVE: Location<'static> = (
    "contosoarchive",
    "sets",
    Some("coordination"),
    "tenants/contoso/",
);
const PROJECTION: Location<'static> = (
    "contosoarchive",
    "control-projection",
    Some("control-coordination"),
    "tenants/contoso/",
);

fn target_file(dir: &Path, name: &str, at: Location<'_>) -> PathBuf {
    let path = dir.join(name);
    let mut value = json!({"account": at.0, "container": at.1, "prefix": at.3});
    if let Some(coordination) = at.2 {
        value["coordination_container"] = json!(coordination);
    }
    std::fs::write(&path, value.to_string()).unwrap();
    path
}

/// A trust file in `dir` with `view` as its control view.
fn trust_file(dir: &Path, view: Value) -> PathBuf {
    let bundle = dir.join("bundle.json");
    std::fs::write(&bundle, env::public_bundle(&[&env::signer("k1", 1)], 1)).unwrap();
    let mut file = json!({"audience": AUDIENCE, "public_key_bundle_file": bundle,
        "s_ctl_ms": 30_000, "poll_interval_ms": 10, "skew_ms": 1_000,
        "max_lifetime_ms": 60_000, "readiness_propagation_ms": 0});
    for (name, value) in view.as_object().unwrap() {
        file[name] = value.clone();
    }
    let path = dir.join("trust.json");
    std::fs::write(&path, file.to_string()).unwrap();
    path
}

fn projection_view(projection_target: &Path, tenant: &str) -> Value {
    json!({"control_projection": {"store": {"target_file": projection_target,
        "object": "control/projection.json"}, "tenant": tenant}})
}

/// `ready` over the bound create `intent` with the given files. The control
/// target and the writer are never reached by any case here.
fn run(ops: &Operations, intent: &Intent, files: &Files) -> Result<Value, ApiError> {
    let control = control_state::Source {
        target_file: PathBuf::from("unreached-control-target.json"),
        object: "control/state.json".into(),
        shared_key_file: None,
    };
    let app = format!(
        "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{}",
        aca::bound_app_name(&intent.operation_id, "writer").unwrap()
    );
    ready(
        ops,
        &control,
        &intent.operation_id,
        &app,
        "abcdefgh2345",
        files,
        None,
        None,
        None,
    )
}

/// The trust file must be the create tenant's projection view, and both
/// target files must name exactly the stores the create's archive-target
/// record binds; every refusal comes before any store is contacted.
#[test]
fn ready_reads_only_the_bound_stores_of_the_create_tenant() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let (_memory, ops, intent, _) = bound();
    let authority = target_file(dir, "authority.json", ARCHIVE);
    let projection = target_file(dir, "projection.json", PROJECTION);
    let files = |trust: PathBuf, authority_target: PathBuf| Files {
        trust,
        authority_target,
        authority_key: None,
        validator_signer: None,
    };
    let code = |files: Files| run(&ops, &intent, &files).unwrap_err().code;

    // The full control state is not the tenant's view.
    let full = trust_file(
        dir,
        json!({"control_state": {"target_file": &projection, "object": "control/state.json"}}),
    );
    assert_eq!(code(files(full, authority.clone())), "ready_trust_unbound");
    // Another tenant's projection.
    let other = trust_file(
        dir,
        projection_view(&projection, "fedcba9876543210fedcba9876543210"),
    );
    assert_eq!(code(files(other, authority.clone())), "ready_trust_unbound");
    // An invalid trust file.
    let broken = dir.join("broken.json");
    std::fs::write(&broken, b"{}").unwrap();
    assert_eq!(
        code(files(broken, authority.clone())),
        "ready_trust_invalid"
    );

    let trust = trust_file(dir, projection_view(&projection, &intent.tenant_id));
    // An authority target outside the bound archive, field by field.
    for (at, location) in [
        (
            "sets",
            (
                "contosoother",
                "sets",
                Some("coordination"),
                "tenants/contoso/",
            ),
        ),
        (
            "container",
            (
                "contosoarchive",
                "other",
                Some("coordination"),
                "tenants/contoso/",
            ),
        ),
        (
            "coordination",
            ("contosoarchive", "sets", None, "tenants/contoso/"),
        ),
        (
            "prefix",
            (
                "contosoarchive",
                "sets",
                Some("coordination"),
                "tenants/other/",
            ),
        ),
        ("projection", PROJECTION),
    ] {
        let wrong = target_file(dir, "wrong-authority.json", location);
        assert_eq!(
            code(files(trust.clone(), wrong)),
            "ready_target_unbound",
            "{at}"
        );
    }
    let missing = dir.join("missing.json");
    assert_eq!(code(files(trust.clone(), missing)), "ready_target_unbound");
    // The bound authority, but the trust file's projection store is the
    // archive rather than the record's control projection.
    let misplaced = trust_file(dir, projection_view(&authority, &intent.tenant_id));
    assert_eq!(
        code(files(misplaced, authority.clone())),
        "ready_target_unbound"
    );
}

/// A causal proof is reported with its activation refused, never eligible.
#[test]
fn a_causal_ready_proof_reports_activation_refused() {
    let proof = Proof {
        digest: "d".repeat(64),
        successor: None,
        operation_id: "0".repeat(32),
        route_digest: "r".repeat(64),
        epoch: 2,
        lineage: 0xabc,
        clocked: false,
        authenticated: false,
    };
    let route = Route {
        tenant: "0123456789abcdef0123456789abcdef".into(),
        kind: control_state::Kind::Dedicated,
        writer: "https://w.example".into(),
        reader: None,
        audience: AUDIENCE.into(),
        lineage: 0xabc,
        epoch: Some(2),
        authority_mode: None,
        binding_generation: 0,
        read_routing: control_state::ReadRouting::WriterOnly,
    };
    let value = report(&proof, &route);
    assert_eq!(value["proof"]["freshness"], "causal");
    assert_eq!(value["proof"]["lineage"], "0000000000000abc");
    assert_eq!(value["activation"]["state"], "refused");
    assert_eq!(value["activation"]["code"], "serving_freshness_unproven");
    assert_eq!(value["route"]["writer"], "https://w.example");
    assert_eq!(value["proof"]["validation"], "unauthenticated");

    // A clocked but unauthenticated proof is still refused, for its signer.
    let clocked = Proof {
        clocked: true,
        ..proof
    };
    let value = report(&clocked, &route);
    assert_eq!(value["activation"]["code"], "validator_signer_unproven");
    let value = report(
        &Proof {
            authenticated: true,
            ..clocked
        },
        &route,
    );
    assert_eq!(value["proof"]["validation"], "authenticated");
    assert_eq!(value["activation"]["state"], "eligible");
}

/// The validator signer file loads only a well-formed, bounded signer whose
/// seed matches its named key; defects never echo key material.
#[test]
fn the_validator_signer_file_loads_only_a_bounded_matching_key() {
    let dir = tempfile::tempdir().unwrap();
    let kid = ValidatorSigner::kid_for("0123456789abcdef0123456789abcdef");
    let (seed, bundle) = crate::server::principal_envelope::generate(&kid, 1).unwrap();
    let (_, other_bundle) = crate::server::principal_envelope::generate(&kid, 1).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let seed_file = write("validator.seed", seed.as_bytes());
    let bundle_file = write("validator-bundle.json", bundle.to_string().as_bytes());
    let other_file = write("other-bundle.json", other_bundle.to_string().as_bytes());
    // Each case writes its own file, so no case can overwrite another's input.
    let signer = |name: &str, bundle: &Path, kid: &str, lifetime: u64| {
        write(
            &format!("{name}.json"),
            json!({"public_key_bundle_file": bundle, "active_kid": kid,
                "signing_key_file": seed_file, "lifetime_ms": lifetime})
            .to_string()
            .as_bytes(),
        )
    };

    let loaded = load_validator_signer(&signer("valid", &bundle_file, &kid, 30_000)).unwrap();
    assert_eq!(loaded.signer.metadata().active_kid, kid);
    assert_eq!(loaded.lifetime_ms, 30_000);

    let lifetime = format!("lifetime_ms must be 1..={MAX_VALIDATOR_LIFETIME_MS}");
    let cases = [
        ("zero lifetime", signer("zero", &bundle_file, &kid, 0)),
        (
            "long lifetime",
            signer("long", &bundle_file, &kid, MAX_VALIDATOR_LIFETIME_MS + 1),
        ),
        (
            "unknown kid",
            signer("kid", &bundle_file, "validator-other", 30_000),
        ),
        (
            "foreign public key",
            signer("foreign", &other_file, &kid, 30_000),
        ),
        ("missing file", dir.path().join("absent.json")),
        ("not a signer", write("extra.json", br#"{"extra":1}"#)),
    ];
    let mut messages = Vec::new();
    for (case, path) in &cases {
        let error = load_validator_signer(path).err().expect(case);
        assert_eq!(error.code, "validator_signer_invalid", "{case}");
        assert!(!error.message.contains(seed.trim()), "{case}");
        messages.push(error.message);
    }
    // Each defect is refused for its own reason, not as malformed JSON.
    let not_a_signer = "the validator signer file is not a signer file";
    assert_eq!(messages[0], lifetime);
    assert_eq!(messages[1], lifetime);
    for (i, message) in messages.iter().enumerate().take(5) {
        assert_ne!(message, not_a_signer, "{}", cases[i].0);
    }
    assert!(messages[2] != lifetime && messages[3] != lifetime);
    assert_ne!(messages[2], messages[4]);
    assert_ne!(messages[3], messages[4]);
    assert_eq!(messages[5], not_a_signer);
}
