//! DD-009 decision 41 W6: the transfer verbs of a drv job, whose request
//! names what `--request-file` or `--operation` names otherwise (the
//! section 1.8 addendum, sections A, D and E). Each verb reads its request
//! through the evidence pair and checks every anchor that needs only reads.
//! It then writes the request's single-use marker before its own first
//! write, so a refused request spends no `n`.

use super::*;

/// The run's evidence prefix (the harness's fixed `s8/`).
const EVIDENCE: &str = "s8/";
/// A tenant no operation here is for.
const OTHER: &str = "abcdef0123456789abcdef0123456789";

/// The run's evidence store, where the harness publishes each request and
/// the artifacts it references.
struct Evidence(Arc<Memory>);

impl Evidence {
    fn new() -> Self {
        Self(Arc::new(Memory::default()))
    }

    /// Retains `bytes` at their content address; their reference.
    fn artifact(&self, bytes: &[u8]) -> Value {
        let sha = cloud_backup::sha_hex(bytes);
        let name = format!("objects/{sha}");
        self.0.set_raw(&format!("{EVIDENCE}{name}"), bytes);
        let etag = self
            .0
            .get(&format!("{EVIDENCE}{name}"), u64::MAX)
            .unwrap()
            .etag;
        json!({
            "byte_length": bytes.len(), "media_type": "application/json", "name": name,
            "raw_sha256": sha, "retention_revision": etag,
        })
    }

    /// Publishes `step`'s request `n` for `tenant`, with `values`,
    /// canonically encoded.
    fn publish(&self, step: &str, n: u64, tenant: &str, values: Value) {
        let envelope = json!({
            "binding_digest": {
                "algorithm": "sha256", "domain": "vlite.s8-c4-binding/1", "value": "b1".repeat(32),
            },
            "n": n, "run_id": "0123456789ab", "schema": "vlite.s8-drv-request/1",
            "step": step, "tenant_id": tenant, "values": values,
        });
        self.0.set_raw(
            &format!("{EVIDENCE}requests/v1/{step}/{n}.json"),
            &serde_json::to_vec(&envelope).unwrap(),
        );
    }

    /// The raw SHA-256 of `step`'s request `n`.
    fn sha(&self, step: &str, n: u64) -> String {
        cloud_backup::sha_hex(
            &self
                .0
                .raw(&format!("{EVIDENCE}requests/v1/{step}/{n}.json"))
                .unwrap(),
        )
    }

    /// Request `n` of `tenant`, through this store.
    fn drv(&self, tenant: &str, n: u64) -> DrvRequest {
        DrvRequest {
            tenant: tenant.into(),
            n,
            evidence: self.0.clone(),
            prefix: EVIDENCE.into(),
        }
    }
}

/// The name of `step`'s marker for request `n`, under the operation
/// records' root.
fn marker_name(step: &str, n: u64) -> String {
    format!("{PREFIX}/requests/v1/consumed/{step}/{n}.json")
}

/// The control store's objects that `lab` holds now and did not hold in
/// `before`, by name. The target's store is unchanged.
fn written(lab: &Lab, before: &[Vec<(String, Vec<u8>)>; 2]) -> Vec<String> {
    let after = lab.objects();
    assert_eq!(after[1], before[1], "the target's store is unchanged");
    after[0]
        .iter()
        .filter(|object| !before[0].contains(object))
        .map(|(name, _)| name.clone())
        .collect()
}

fn transfer(lab: &Lab, request: RequestSource) -> Result<Value, ApiError> {
    run_on(
        &lab.control,
        Some(&lab.log()),
        Command::Transfer {
            tenant: SEEDED.into(),
            request,
            authority: authority(&lab.target, AUTHORITY),
        },
    )
}

/// W6's flags: `--request <n>` replaces `--request-file` or `--operation`,
/// and `work`'s `--suffix-request <n>` replaces `--operation` and the staged
/// run's flags. Either excludes the other, admits no staged run's flag, and
/// needs `--tenant` (32 lowercase hex), the evidence target and the
/// authority target. Without one, `work` and `transfer-stage` take no
/// `--tenant`, `transfer` and `transfer-stage` take no evidence target, no
/// other verb takes `--request`, and no verb but `work` takes
/// `--suffix-request`. Each refusal is `invalid_arguments`, before any file,
/// lock or store is touched, and never echoes a value.
#[test]
fn w6_request_flags_refuse_their_misuse() {
    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    const UPPER: &str = "ABCDEF0123456789ABCDEF0123456789";
    let rows: [(&[&str], &str); 25] = [
        (
            &["work", "--request", "0", "--suffix-request", "0"],
            "--request excludes --suffix-request",
        ),
        (
            &["work", "--suffix-request", "10"],
            "--suffix-request must be one ASCII digit",
        ),
        (
            &["work", "--suffix-request", "0"],
            "--suffix-request needs --tenant",
        ),
        (
            &["work", "--suffix-request", "0", "--tenant", UPPER],
            "--tenant must be 32 lowercase hex",
        ),
        (
            &["work", "--suffix-request", "0", "--tenant", TENANT],
            "--suffix-request needs --evidence-target-file",
        ),
        (
            &[
                "work",
                "--suffix-request",
                "0",
                "--tenant",
                TENANT,
                "--evidence-target-file",
                "e",
            ],
            "--suffix-request needs --authority-target-file",
        ),
        (
            &["transfer", "--suffix-request", "0"],
            "argument 1 is not an option of this command",
        ),
        (
            &["transfer-stage", "--suffix-request", "0"],
            "argument 1 is not an option of this command",
        ),
        (
            &["status", "--suffix-request", "0"],
            "argument 1 is not an option of this command",
        ),
        (
            &["transfer", "--request", "0", "--request-file", "x"],
            "--request excludes --request-file",
        ),
        (
            &["transfer-stage", "--request", "0", "--operation", "x"],
            "--request excludes --operation",
        ),
        (
            &["work", "--request", "0", "--operation", "x"],
            "--request excludes --operation",
        ),
        (
            &["work", "--request", "0", "--suffix-attempt", "a"],
            "--request excludes --suffix-attempt",
        ),
        (
            &["work", "--request", "0", "--successor-route-file", "r"],
            "--request excludes --successor-route-file",
        ),
        (
            &["work", "--request", "10"],
            "--request must be one ASCII digit",
        ),
        (
            &["transfer", "--request", "a"],
            "--request must be one ASCII digit",
        ),
        (&["work", "--request", "0"], "--request needs --tenant"),
        (
            &["work", "--request", "0", "--tenant", UPPER],
            "--tenant must be 32 lowercase hex",
        ),
        (
            &["work", "--request", "0", "--tenant", TENANT],
            "--request needs --evidence-target-file",
        ),
        (
            &[
                "work",
                "--request",
                "0",
                "--tenant",
                TENANT,
                "--evidence-target-file",
                "e",
            ],
            "--request needs --authority-target-file",
        ),
        (
            &["transfer-stage", "--operation", "x", "--tenant", TENANT],
            "--tenant applies to transfer-stage only with --request",
        ),
        (
            &["work", "--operation", "x", "--tenant", TENANT],
            "--tenant applies to work only with --request or --suffix-request",
        ),
        (
            &[
                "transfer",
                "--tenant",
                TENANT,
                "--evidence-target-file",
                "e",
            ],
            "--evidence-target-file applies only with --request",
        ),
        (
            &[
                "transfer-stage",
                "--operation",
                "x",
                "--evidence-shared-key-file",
                "k",
            ],
            "--evidence-shared-key-file applies only with --request",
        ),
        (
            &["status", "--request", "0"],
            "argument 1 is not an option of this command",
        ),
    ];
    let excluded = [
        "--operation",
        "--suffix-attempt",
        "--suffix-fence",
        "--campaign-binding-file",
        "--c4-foundation-file",
        "--c4-live-file",
        "--successor-route-file",
    ]
    .map(|flag| {
        (
            vec!["work", "--suffix-request", "0", flag, "x"],
            format!("--suffix-request excludes {flag}"),
        )
    });
    let rows = rows
        .iter()
        .map(|(args, expected)| (args.to_vec(), expected.to_string()))
        .chain(excluded);
    for (args, expected) in rows {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let error = tenant_deployment_command(&args).unwrap_err();
        assert!(
            error.starts_with(&format!("invalid_arguments: {expected};")),
            "{args:?}: {error}"
        );
        assert!(!error.contains(UPPER), "{error}");
    }
}

/// W6, from the command line: each verb reads request `n` of its own step
/// first (`work --suffix-request`'s step is `suffix`). It reads it from the
/// evidence store `--evidence-target-file` names, connected with
/// `--evidence-shared-key-file`, under that target's prefix, before any
/// other object. Here every target is one loopback endpoint that answers
/// 404, so each verb stops at its missing request. An evidence key file
/// that cannot be read refuses before anything is read.
#[test]
fn w6_each_verb_reads_its_request_first_through_its_evidence_target() {
    use crate::server::tenant_provisioning::transfer::tests::{Stop, not_found};
    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/devstoreaccount1", listener.local_addr().unwrap());
    let (lines, stop) = (
        std::sync::Mutex::new(Vec::new()),
        std::sync::atomic::AtomicBool::new(false),
    );
    let directory = tempfile::tempdir().unwrap();
    let file = |name: &str, contents: String| {
        let path = directory.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let target = |container: &str, coordination: Option<&str>, prefix: &str| {
        let mut target = json!({"account": "devstoreaccount1", "container": container,
            "prefix": prefix, "endpoint": endpoint, "auth": "emulator_shared_key"});
        if let Some(name) = coordination {
            target["coordination_container"] = name.into();
        }
        target.to_string()
    };
    let key = file("key", "c2VjcmV0LWtleS1ub3QtZWNob2Vk".into());
    let control = file("control.json", target("data", Some("coord"), "p/"));
    let authority = file(
        "authority.json",
        target("data", Some("authority"), "authority/"),
    );
    let evidence = file("evidence.json", target("evidence", None, "s8/"));
    let absent = directory.path().join("absent-key");
    let absent = absent.to_str().unwrap();
    let admin = directory.path().join("admin");
    std::fs::create_dir(&admin).unwrap();
    let admin = admin.to_str().unwrap();
    std::thread::scope(|scope| {
        let _stop = Stop(&stop);
        scope.spawn(|| not_found(listener, &lines, &stop));
        for (verb, flag, step) in [
            ("transfer", "--request", "xfer"),
            ("transfer-stage", "--request", "stage"),
            ("work", "--request", "work"),
            ("work", "--suffix-request", "suffix"),
        ] {
            let run = |evidence_key: &str| {
                let args = [
                    verb,
                    flag,
                    "7",
                    "--tenant",
                    TENANT,
                    "--evidence-target-file",
                    &evidence,
                    "--evidence-shared-key-file",
                    evidence_key,
                    "--authority-target-file",
                    &authority,
                    "--authority-shared-key-file",
                    &key,
                    "--target-file",
                    &control,
                    "--object",
                    "control/state.json",
                    "--admin-dir",
                    admin,
                    "--shared-key-file",
                    &key,
                ];
                let before = lines.lock().unwrap().len();
                let error = tenant_deployment_command(&args.map(OsString::from)).unwrap_err();
                (error, lines.lock().unwrap()[before..].to_vec())
            };
            let (error, sent) = run(&key);
            assert_eq!(
                error,
                format!(
                    "drv_request_missing: DD-009 W6 request {step}/7: request object is missing"
                ),
                "{verb}"
            );
            assert_eq!(
                sent,
                [format!(
                    "GET /devstoreaccount1/evidence/s8/requests/v1/{step}/7.json HTTP/1.1"
                )],
                "{verb}"
            );
            let (error, sent) = run(absent);
            assert!(
                error.starts_with("invalid_shared_key: cannot read the shared key file"),
                "{verb}: {error}"
            );
            assert_eq!(sent, Vec::<String>::new(), "{verb}");
        }
    });
}

/// The W6 review's finding 1, from the command line: `verb flag 7` with a
/// malformed `--object` refuses 400 `invalid_arguments` for the object,
/// before the verb reads or connects any target file. Here none of them
/// exists, so a read would refuse with the target's error instead. The
/// admin directory stays empty: no lock, no audit log.
fn a_malformed_object_refuses_before_any_target_file(verb: &str, flag: &str) {
    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    let directory = tempfile::tempdir().unwrap();
    let absent = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    let admin = directory.path().join("admin");
    std::fs::create_dir(&admin).unwrap();
    let (evidence, authority, control) = (
        absent("evidence.json"),
        absent("authority.json"),
        absent("control.json"),
    );
    let args = [
        verb,
        flag,
        "7",
        "--tenant",
        TENANT,
        "--evidence-target-file",
        &evidence,
        "--authority-target-file",
        &authority,
        "--target-file",
        &control,
        "--object",
        "../state.json",
        "--admin-dir",
        admin.to_str().unwrap(),
    ];
    let error = tenant_deployment_command(&args.map(OsString::from)).unwrap_err();
    assert_eq!(
        error,
        "invalid_arguments: control_state.object must be a relative [a-z0-9._/-] name outside the set protocol",
        "{verb} {flag}"
    );
    assert_eq!(
        std::fs::read_dir(&admin).unwrap().count(),
        0,
        "{verb} {flag}: nothing in the admin directory"
    );
}

#[test]
fn w6_transfer_request_refuses_a_malformed_object_before_any_target_file() {
    a_malformed_object_refuses_before_any_target_file("transfer", "--request");
}

#[test]
fn w6_transfer_stage_request_refuses_a_malformed_object_before_any_target_file() {
    a_malformed_object_refuses_before_any_target_file("transfer-stage", "--request");
}

#[test]
fn w6_work_request_refuses_a_malformed_object_before_any_target_file() {
    a_malformed_object_refuses_before_any_target_file("work", "--request");
}

#[test]
fn w6_work_suffix_request_refuses_a_malformed_object_before_any_target_file() {
    a_malformed_object_refuses_before_any_target_file("work", "--suffix-request");
}

/// W6, `xfer`: `transfer --request <n>` runs the transfer over the exact
/// TransferRequest bytes its request references, as `--request-file`
/// does. The request's marker names its raw SHA-256. The same `n` again is
/// `drv_request_consumed` and writes nothing. The next `n`, for the same
/// TransferRequest, is the transfer's idempotent replay.
#[test]
fn w6_transfer_runs_over_the_bytes_its_xfer_request_references() {
    let lab = Lab::managed();
    let evidence = Evidence::new();
    let request = request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap());
    let reference = evidence.artifact(request.to_string().as_bytes());
    for n in [0, 1] {
        evidence.publish("xfer", n, SEEDED, json!({"request": reference}));
    }
    let before = lab.objects();
    let submitted = transfer(&lab, RequestSource::Drv(evidence.drv(SEEDED, 0))).unwrap();
    assert_eq!(submitted["duplicate"], false);
    assert_eq!(submitted["operation"]["phase"], "reserved");
    let id = submitted["operation"]["operation_id"].as_str().unwrap();
    let binding = lab.deployments().ops.binding(id).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&binding.target).unwrap(),
        request["request"]["target"]
    );
    assert!(written(&lab, &before).contains(&marker_name("xfer", 0)));
    let marker: Value =
        serde_json::from_slice(&lab.control.raw(&marker_name("xfer", 0)).unwrap()).unwrap();
    assert_eq!(
        marker,
        json!({"n": 0, "request_sha256": evidence.sha("xfer", 0),
            "schema": "vlite.s8-drv-request-consumed/1", "step": "xfer"})
    );

    let objects = lab.objects();
    let error = transfer(&lab, RequestSource::Drv(evidence.drv(SEEDED, 0))).unwrap_err();
    assert_eq!(error.code, "drv_request_consumed", "{}", error.message);
    assert_eq!(lab.objects(), objects, "a consumed n writes nothing");
    let again = transfer(&lab, RequestSource::Drv(evidence.drv(SEEDED, 1))).unwrap();
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["operation"]["operation_id"], id);
    assert_eq!(written(&lab, &objects), [marker_name("xfer", 1)]);
}

/// W6, `xfer`: each refusal before the marker writes nothing at all, so
/// its `n` is not spent:
/// - another tenant's request, or none at `n`;
/// - a referenced TransferRequest that is not retained, or not its bytes;
/// - a TransferRequest refused as `--request-file`'s would be: another
///   tenant's, or naming another authority (`transfer::check`).
///
/// A marker that cannot be written refuses before anything else is.
#[test]
fn w6_a_refused_xfer_request_writes_nothing() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit, Option<&str>); 6] = [
        (
            "another tenant's request",
            OTHER,
            |_| {},
            Some("drv_request_mismatch"),
        ),
        ("no request", "", |_| {}, Some("drv_request_missing")),
        (
            "an unretained TransferRequest",
            SEEDED,
            |_| {},
            Some("drv_request_invalid"),
        ),
        (
            "another tenant's TransferRequest",
            SEEDED,
            |request| request["request"]["tenant_id"] = json!(OTHER),
            None,
        ),
        (
            "another authority",
            SEEDED,
            |request| request["request"]["target"]["authority_prefix"] = json!("other/"),
            None,
        ),
        (
            "an unwritable marker",
            SEEDED,
            |_| {},
            Some("drv_request_unavailable"),
        ),
    ];
    for (what, tenant, edit, code) in rows {
        let lab = Lab::managed();
        let evidence = Evidence::new();
        let mut request = request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap());
        edit(&mut request);
        let bytes = request.to_string().into_bytes();
        let reference = evidence.artifact(&bytes);
        if what == "an unretained TransferRequest" {
            evidence
                .0
                .delete(&format!(
                    "{EVIDENCE}{}",
                    reference["name"].as_str().unwrap()
                ))
                .unwrap();
        }
        if !tenant.is_empty() {
            evidence.publish("xfer", 0, tenant, json!({"request": reference}));
        }
        if what == "an unwritable marker" {
            lab.control
                .fault(Op::Put, "/requests/v1/consumed/", Fault::Refuse, 0, 1);
        }
        let before = lab.objects();
        let error = transfer(&lab, RequestSource::Drv(evidence.drv(SEEDED, 0))).unwrap_err();
        let expected = match code {
            Some(code) => code.to_owned(),
            // As `--request-file`'s bytes: the same refusal, before any write.
            None => transfer(&lab, RequestSource::File(bytes))
                .unwrap_err()
                .code
                .to_owned(),
        };
        assert_eq!(error.code, expected, "{what}: {}", error.message);
        assert_eq!(written(&lab, &before), Vec::<String>::new(), "{what}");
    }
}

/// W6, `stage`: `transfer-stage --request <n>` reads the stage of the
/// operation its request names, and the request's marker is its only
/// write. A request naming another tenant's operation, or no operation, is
/// refused before the marker.
#[test]
fn w6_transfer_stage_reads_the_operation_its_stage_request_names() {
    let lab = Lab::managed();
    let evidence = Evidence::new();
    let id = lab.reserved(&request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap()));
    unqualified(&lab, &id, "worker-1");
    let stage = |tenant: &str, n: u64| {
        run_on(
            &lab.control,
            None,
            Command::TransferStage {
                operation: OperationSource::Drv(evidence.drv(tenant, n)),
                attempt: "worker-0123456789abcdef0123456789abcdef".into(),
                authority: authority(&lab.target, AUTHORITY),
            },
        )
    };
    let before = lab.objects();
    evidence.publish("stage", 0, OTHER, json!({"operation_id": id}));
    let error = stage(OTHER, 0).unwrap_err();
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "drv_request_mismatch",
            "DD-009 W6 request stage/0: the operation's tenant differs from trusted input"
        )
    );
    evidence.publish("stage", 1, SEEDED, json!({"operation_id": "f".repeat(32)}));
    assert_eq!(stage(SEEDED, 1).unwrap_err().code, "operation_not_found");
    assert_eq!(written(&lab, &before), Vec::<String>::new());

    evidence.publish("stage", 2, SEEDED, json!({"operation_id": id}));
    let staged = stage(SEEDED, 2).unwrap();
    assert_eq!(staged["operation_id"], id.as_str());
    assert_eq!(
        staged["attempt_id"],
        "worker-0123456789abcdef0123456789abcdef"
    );
    assert_eq!(written(&lab, &before), [marker_name("stage", 2)]);
}

/// W6, `work` (T, unstaged): `work --request <n>` runs the transfer its
/// request names, as `--operation` does: T lands, and the suffix, which the
/// command line never runs unqualified, keeps custody. The marker is
/// written before `work` sweeps, claims or writes anything: when it cannot
/// be written, nothing is. A request naming another tenant's operation is
/// refused before the marker.
#[test]
fn w6_work_runs_t_for_the_transfer_its_work_request_names() {
    let lab = Lab::managed();
    let evidence = Evidence::new();
    let id = lab.reserved(&request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap()));
    let work = |tenant: &str, n: u64| {
        run_on(
            &lab.control,
            Some(&lab.log()),
            Command::TransferWork {
                work: TransferWorkSource::Drv(evidence.drv(tenant, n)),
                attempt: "worker-1".into(),
                authority: authority(&lab.target, AUTHORITY),
            },
        )
    };
    let before = lab.objects();
    evidence.publish("work", 0, OTHER, json!({"operation_id": id}));
    assert_eq!(work(OTHER, 0).unwrap_err().code, "drv_request_mismatch");
    evidence.publish("work", 1, SEEDED, json!({"operation_id": id}));
    lab.control
        .fault(Op::Put, "/requests/v1/consumed/", Fault::Refuse, 0, 1);
    assert_eq!(work(SEEDED, 1).unwrap_err().code, "drv_request_unavailable");
    assert_eq!(written(&lab, &before), Vec::<String>::new());

    evidence.publish("work", 2, SEEDED, json!({"operation_id": id}));
    let error = work(SEEDED, 2).unwrap_err();
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error.message.ends_with(&format!(
            "; T landed and is recorded, but the transfer did not end; operation {id}, attempt worker-1, outcome transferred"
        )),
        "{}",
        error.message
    );
    assert_eq!(lab.status(&id)["transfer"]["stage"], "landed");
    assert!(lab.control.raw(&marker_name("work", 2)).is_some());
}

/// Decision 41 amendment A: `work --request` writes its line first and
/// only, on every outcome. A request naming another tenant's operation
/// refuses before the operation is named: the line carries its code alone.
/// A transfer whose T lands but whose suffix the command line cannot run
/// refuses `qualification_missing` (exit 1), and the line says T landed at
/// E+1, is journaled and did not end, as the audited attempt does.
#[test]
fn dd009_a1_work_request_lines_every_outcome() {
    let lab = Lab::managed();
    let evidence = Evidence::new();
    let id = lab.reserved(&request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap()));
    let work = |tenant: &str, n: u64| {
        evidence.publish("work", n, tenant, json!({"operation_id": id}));
        let (result, lines) = run_lined(
            &lab,
            Command::TransferWork {
                work: TransferWorkSource::Drv(evidence.drv(tenant, n)),
                attempt: "worker-1".into(),
                authority: authority(&lab.target, AUTHORITY),
            },
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        (result.unwrap_err(), drv_work_line(&lines[0]))
    };
    let (error, line) = work(OTHER, 0);
    assert_eq!(error.code, "drv_request_mismatch");
    assert_eq!(
        line,
        json!({
            "attempt": null, "code": "drv_request_mismatch", "operation_id": null, "outcome": null,
            "schema": "vlite.dd009-drv-work/1", "tenant_id": null, "transfer": null,
        })
    );

    let (error, line) = work(SEEDED, 1);
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    let attempt = last_attempt(&lab);
    assert_eq!(
        line,
        json!({
            "attempt": "worker-1", "code": "qualification_missing", "operation_id": id,
            "outcome": "transferred", "schema": "vlite.dd009-drv-work/1", "tenant_id": SEEDED,
            "transfer": {
                "ended": false,
                "epoch": attempt["epoch"],
                "journal_recorded": true,
                "phase_two_operation_id": lab.status(&id)["transfer"]["phase_two_operation_id"],
                "receipt_digest": attempt["receipt_digest"],
                "suffix_pending": null,
            },
        })
    );
    assert_eq!(
        (&line["transfer"]["epoch"], &attempt["ended"]),
        (&json!(2), &json!(false))
    );
}

/// Amendment A: a headless transfer of a never-routed tenant ends in its
/// `work --request` (exit 0). The line's `code` is null, and it says T
/// landed, is journaled and ended, as the report `work` returns does.
#[test]
fn dd009_a1_work_request_line_of_a_transfer_that_ends() {
    let lab = Lab::headless();
    let evidence = Evidence::new();
    let id = lab.reserved(&request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap()));
    evidence.publish("work", 0, SEEDED, json!({"operation_id": id}));
    let (result, lines) = run_lined(
        &lab,
        Command::TransferWork {
            work: TransferWorkSource::Drv(evidence.drv(SEEDED, 0)),
            attempt: "worker-1".into(),
            authority: authority(&lab.target, AUTHORITY),
        },
    );
    let worked = result.unwrap();
    let transfer = &worked["transfer"];
    assert_eq!(
        (&worked["outcome"], &transfer["ended"]),
        (&json!("transferred"), &json!(true))
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        drv_work_line(&lines[0]),
        json!({
            "attempt": "worker-1", "code": null, "operation_id": id, "outcome": "transferred",
            "schema": "vlite.dd009-drv-work/1", "tenant_id": SEEDED,
            "transfer": {
                "ended": true,
                "epoch": transfer["epoch"],
                "journal_recorded": true,
                "phase_two_operation_id": transfer["phase_two_operation_id"],
                "receipt_digest": transfer["receipt_digest"],
                "suffix_pending": null,
            },
        })
    );
}

/// Decision 41 amendment A: `transfer-report` writes its line first and
/// only: the report's acknowledgement in a transfer request's form, the six
/// target fields and the tenant's state, beside the loss report itself,
/// each as the report it returns has it. A request built from the report
/// acknowledges and binds exactly what the line says, and is accepted. The
/// bootstrap's values are epoch 1, generation 1, neither routed nor
/// reserved; once reserved, the next generation, reserved, at the same
/// epoch. A legacy target's line says so.
#[test]
fn dd009_a1_transfer_report_prints_its_line_first() {
    let reported = |lab: &Lab| {
        let (result, lines) = run_lined(
            lab,
            Command::TransferReport {
                tenant: SEEDED.into(),
                authority: authority(&lab.target, AUTHORITY),
            },
        );
        assert_eq!(lines.len(), 1, "{lines:?}");
        let report = result.unwrap();
        let line = report_line(&lines[0]);
        assert_eq!(
            line,
            json!({
                "acknowledgement": {
                    "expected_epoch": report["report"]["epoch"].to_string(),
                    "expected_revision": report["report"]["revision"],
                    "report_id": report["report"]["report_id"],
                },
                "code": null,
                "profile": report["profile"],
                "report": report["report"],
                "schema": "vlite.dd009-transfer-report/1",
                "target": report["target"],
                "tenant": report["tenant"],
                "tenant_id": SEEDED,
            })
        );
        (report, line)
    };
    let lab = Lab::managed();
    let (report, line) = reported(&lab);
    assert_eq!(
        (
            &line["profile"],
            &line["acknowledgement"]["expected_epoch"],
            &line["target"]["lifecycle_generation"],
            &line["tenant"],
        ),
        (
            &json!("disposable-v1"),
            &json!("1"),
            &json!("1"),
            &json!({"reserved": false, "routed": false}),
        )
    );
    let built = request("transfer-1", SEEDED, &report);
    assert_eq!(built["request"]["acknowledgement"], line["acknowledgement"]);
    for field in [
        "installation_id",
        "scope_id",
        "lineage",
        "authority_store_id",
        "authority_prefix",
        "lifecycle_generation",
    ] {
        assert_eq!(
            built["request"]["target"][field], line["target"][field],
            "{field}"
        );
    }
    lab.reserved(&built);
    let (_, line) = reported(&lab);
    assert_eq!(
        (
            &line["acknowledgement"]["expected_epoch"],
            &line["target"]["lifecycle_generation"],
            &line["tenant"]["reserved"],
        ),
        (&json!("1"), &json!("2"), &json!(true))
    );
    assert_eq!(reported(&Lab::new(None)).1["profile"], "legacy");
}

/// Amendment A: a `transfer-report` that refuses writes the refusal's
/// line: its code, every other member null.
#[test]
fn dd009_a1_a_refused_transfer_report_writes_its_code() {
    let lab = Lab::managed();
    let (result, lines) = run_lined(
        &lab,
        Command::TransferReport {
            tenant: "x".into(),
            authority: authority(&lab.target, AUTHORITY),
        },
    );
    let error = result.unwrap_err();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        report_line(&lines[0]),
        json!({
            "acknowledgement": null, "code": error.code, "profile": null, "report": null,
            "schema": "vlite.dd009-transfer-report/1", "target": null, "tenant": null,
            "tenant_id": null,
        })
    );
}

/// A writer whose every write fails.
struct Broken;

impl std::io::Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("closed"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::other("closed"))
    }
}

/// Amendment A: exit 0 means the line was written. A report, or a transfer
/// that ends, whose line cannot be written fails `internal_error`, and the
/// work stands: the transfer ended. A refusal keeps its own code.
#[test]
fn dd009_a1_a_line_that_cannot_be_written_fails_a_success() {
    let lab = Lab::headless();
    let run = |command: Command| {
        run_to(
            &lab.deployments(),
            &tenants::Store::for_test(Vec::new()),
            Some(&lab.log()),
            command,
            NOW,
            &mut Broken,
        )
    };
    let report = |tenant: &str| {
        run(Command::TransferReport {
            tenant: tenant.into(),
            authority: authority(&lab.target, AUTHORITY),
        })
    };
    assert_eq!(report(SEEDED).unwrap_err().code, "internal_error");
    assert_eq!(
        report("x").unwrap_err().code,
        lab.report("x").unwrap_err().code
    );
    let evidence = Evidence::new();
    let id = lab.reserved(&request("transfer-1", SEEDED, &lab.report(SEEDED).unwrap()));
    evidence.publish("work", 0, SEEDED, json!({"operation_id": id}));
    let error = run(Command::TransferWork {
        work: TransferWorkSource::Drv(evidence.drv(SEEDED, 0)),
        attempt: "worker-1".into(),
        authority: authority(&lab.target, AUTHORITY),
    })
    .unwrap_err();
    assert_eq!(error.code, "internal_error", "{}", error.message);
    assert!(lab.terminal(&id).is_some(), "the transfer ended");
}

/// Amendment A from the command line: a lined verb that refuses before it
/// runs writes the refusal's line, with only its own code: an argument
/// (`invalid_arguments`), a target file it cannot read (`invalid_target`),
/// or the admin directory another command holds (`admin_dir_busy`). Other
/// verbs' refusals write nothing, and so does `work` whose `--request` is
/// another flag's value.
#[test]
fn dd009_a1_a_refusal_before_the_verb_runs_writes_its_code() {
    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    let (evidence, absent, authority, control, admin) = (
        path("evidence.json"),
        path("absent.json"),
        path("authority.json"),
        path("control.json"),
        path("admin"),
    );
    std::fs::write(
        &authority,
        json!({"account": "vlitetarget", "container": "vlite-data",
            "coordination_container": "vlite-coord", "prefix": "tenants/a/"})
        .to_string(),
    )
    .unwrap();
    std::fs::create_dir(&admin).unwrap();
    let run = |args: &[&str]| {
        let mut out = Vec::new();
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let error = tenant_deployment_command_to(&args, &mut out).unwrap_err();
        (error, lines_of(out))
    };
    let work = |flag: &str, evidence: &str, object: &str| {
        run(&[
            "work",
            flag,
            "7",
            "--tenant",
            TENANT,
            "--evidence-target-file",
            evidence,
            "--authority-target-file",
            &authority,
            "--target-file",
            &control,
            "--object",
            object,
            "--admin-dir",
            &admin,
        ])
    };
    let refused = |code: &str| {
        json!({
            "attempt": null, "code": code, "operation_id": null, "outcome": null,
            "schema": "vlite.dd009-drv-work/1", "tenant_id": null, "transfer": null,
        })
    };
    for (flag, evidence, object, code) in [
        ("--request", &evidence, "../state.json", "invalid_arguments"),
        (
            "--suffix-request",
            &evidence,
            "../state.json",
            "invalid_arguments",
        ),
        ("--request", &absent, "control/state.json", "invalid_target"),
    ] {
        let (error, lines) = work(flag, evidence, object);
        assert!(error.starts_with(&format!("{code}: ")), "{flag}: {error}");
        assert_eq!(lines.len(), 1, "{flag}: {lines:?}");
        assert_eq!(drv_work_line(&lines[0]), refused(code), "{flag} {object}");
    }

    let report = |authority: &str, object: &str| {
        run(&[
            "transfer-report",
            "--tenant",
            TENANT,
            "--authority-target-file",
            authority,
            "--target-file",
            &control,
            "--object",
            object,
            "--admin-dir",
            &admin,
        ])
    };
    let check = |(error, lines): (String, Vec<String>), code: &str| {
        assert!(error.starts_with(&format!("{code}: ")), "{error}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            report_line(&lines[0]),
            json!({
                "acknowledgement": null, "code": code, "profile": null, "report": null,
                "schema": "vlite.dd009-transfer-report/1", "target": null, "tenant": null,
                "tenant_id": null,
            })
        );
    };
    check(report(&authority, "../state.json"), "invalid_arguments");
    check(report(&absent, "control/state.json"), "invalid_target");
    let held = hold_admin_dir(std::path::Path::new(&admin), USAGE).unwrap();
    check(report(&authority, "control/state.json"), "admin_dir_busy");
    drop(held);

    for args in [
        &[
            "transfer",
            "--request",
            "7",
            "--tenant",
            TENANT,
            "--evidence-target-file",
            &evidence,
            "--authority-target-file",
            &authority,
            "--target-file",
            &control,
            "--object",
            "../state.json",
            "--admin-dir",
            &admin,
        ][..],
        &[
            "work",
            "--operation",
            TENANT,
            "--authority-target-file",
            &authority,
            "--target-file",
            &control,
            "--object",
            "../state.json",
            "--admin-dir",
            &admin,
        ],
        &[
            "work",
            "--aca-job",
            "--request",
            "--target-file",
            &control,
            "--object",
            "control/state.json",
            "--admin-dir",
            &admin,
        ],
    ] {
        let (error, lines) = run(args);
        assert!(
            error.starts_with("invalid_arguments: "),
            "{args:?}: {error}"
        );
        assert_eq!(lines, Vec::<String>::new(), "{args:?}");
    }
}
