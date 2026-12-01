use super::*;
use reqwest::blocking::Request;
use seed::filerest::{Reply, Transport, install};
use std::cell::{Cell, RefCell};

fn profile() -> Value {
    let mut p: Value = serde_json::from_slice(&declared(ENVIRONMENT, &[STORAGE], &[])).unwrap();
    p["resources"][1]["body"]["properties"]["azureFile"]["accountName"] = json!("seedaccount");
    let t = &mut p["resources"][0]["body"]["properties"]["template"];
    t["volumes"] = json!([{"name":"data","storageType":"AzureFile","storageName":"tenant-a-data"}]);
    let c = &mut t["containers"][0];
    c["volumeMounts"] = json!([{"volumeName":"data","mountPath":"/data"}]);
    c["command"] = json!(["/usr/local/bin/vlite-server"]);
    c["args"] = json!(["/data/vectors.vlite", "--serve-mode", "writer"]);
    p
}

fn setup(p: Value) -> (World, SeedReceipt) {
    seeded_in(world_in(
        true,
        &serde_json::to_vec(&p).unwrap(),
        &[WRITER, STORAGE],
    ))
}

struct Recording<F>(F);
impl<F: Fn(Request) -> Result<Reply, ApiError>> Transport for Recording<F> {
    fn send(&self, r: Request, limit: u64) -> Result<Reply, ApiError> {
        assert_eq!(limit, MAX_BYTES);
        assert_eq!(r.headers()["x-ms-file-request-intent"], "backup");
        assert_eq!(
            r.url().host_str(),
            Some("seedaccount.file.core.windows.net")
        );
        assert_eq!(r.url().scheme(), "https");
        (self.0)(r)
    }
}

fn reply(status: u16, bytes: Vec<u8>) -> Reply {
    Reply {
        status,
        bytes,
        error_code: (status == 404).then(|| "ResourceNotFound".to_owned()),
    }
}

/// The fence the owning attempt currently holds (a same-owner claim writes nothing).
fn owner(w: &World) -> Fence {
    w.ops.claim(w.op(), ATTEMPT, None).unwrap()
}

fn run(w: &World, fence: &Fence, files: &dyn Transport) -> Result<SeedReceipt, ApiError> {
    let ops = Operations::new(w.memory.clone(), "provisioning");
    install(
        &ops,
        &w.objects,
        w.op(),
        fence,
        w.dir.path(),
        &key_source::right(),
        files,
    )
}

#[test]
fn lost_rename_ack_reconciles_exact_target_without_a_second_write() {
    for ack_lost in [true, false] {
        let (w, receipt) = setup(profile());
        let bytes = std::fs::read(files(w.dir.path(), w.op()).0).unwrap();
        let dir = format!("/tenant-data/vlite-stage-{}", w.op());
        let stage = format!("{dir}/seed.vlite");
        let final_path = "/tenant-data/vectors.vlite";
        let published = Cell::new(false);
        let writes = RefCell::new(Vec::new());
        let service = Recording(|r: Request| {
            let path = r.url().path();
            let query = r.url().query();
            let step = w.ops.journal(w.op()).unwrap().steps.pop().unwrap();
            assert_eq!(
                step.action.resource,
                format!(
                    "https://seedaccount.file.core.windows.net{}",
                    match step.action.operation.as_str() {
                        "stage_seed_filerest_v1" => &stage,
                        "install_seed_filerest_v1" => final_path,
                        op => panic!("unexpected action {op}"),
                    }
                )
            );
            if r.method() == reqwest::Method::GET {
                assert!(query.is_none());
                assert!(path == stage || path == final_path);
                if (path == stage && !published.get() && writes.borrow().len() >= 3)
                    || (path == final_path && published.get())
                {
                    return Ok(reply(200, bytes.clone()));
                }
                return Ok(reply(404, vec![]));
            }
            assert_eq!(r.method(), reqwest::Method::PUT);
            assert_eq!(step.outcome, StepOutcome::Uncertain {});
            writes
                .borrow_mut()
                .push((path.to_owned(), query.map(str::to_owned)));
            match query {
                Some("restype=directory") => assert_eq!(path, dir),
                None => {
                    assert_eq!(path, stage);
                    assert_eq!(
                        r.headers()["x-ms-content-length"].to_str().unwrap(),
                        bytes.len().to_string()
                    );
                }
                Some("comp=range") => {
                    assert_eq!(path, stage);
                    assert_eq!(
                        r.headers()["x-ms-range"].to_str().unwrap(),
                        format!("bytes=0-{}", bytes.len() - 1)
                    );
                    assert_eq!(r.body().unwrap().as_bytes().unwrap(), bytes);
                }
                Some("comp=rename") => {
                    assert_eq!(path, final_path);
                    assert_eq!(
                        r.headers()["x-ms-file-rename-source"].to_str().unwrap(),
                        format!("https://seedaccount.file.core.windows.net{stage}")
                    );
                    assert_eq!(r.headers()["x-ms-file-rename-replace-if-exists"], "false");
                    assert!(!published.replace(true));
                    if ack_lost {
                        return Err(invalid("lost acknowledgement"));
                    }
                    return Ok(reply(200, vec![]));
                }
                other => panic!("unexpected query {other:?}"),
            }
            Ok(reply(201, vec![]))
        });
        if ack_lost {
            assert_eq!(
                run(&w, &owner(&w), &service).unwrap_err().code,
                "seed_install_unconfirmed"
            );
            assert_eq!(
                w.ops.journal(w.op()).unwrap().steps.last().unwrap().outcome,
                StepOutcome::Uncertain {}
            );
            published.set(false);
            assert_eq!(
                run(&w, &owner(&w), &service).unwrap_err().code,
                "seed_install_unconfirmed"
            );
            published.set(true);
        }
        assert_eq!(run(&w, &owner(&w), &service).unwrap(), receipt);
        assert_eq!(run(&w, &owner(&w), &service).unwrap(), receipt);
        assert_eq!(
            *writes.borrow(),
            vec![
                (dir, Some("restype=directory".into())),
                (stage.clone(), None),
                (stage, Some("comp=range".into())),
                (final_path.into(), Some("comp=rename".into()))
            ]
        );
    }
}

#[test]
fn mutation_acks_and_matching_competitors_cannot_substitute_for_observing_the_move() {
    let conflict = "seed_install_conflict";
    let unknown = "seed_install_unconfirmed";
    let denied = "seed_rename_unauthorized";
    for (fault, first, resumed) in [
        ("occupied", conflict, unknown),
        ("occupied_stage", conflict, unknown),
        ("partial_stage", conflict, unknown),
        ("forbidden", denied, denied),
        ("collision", conflict, conflict),
        ("wrong_final", conflict, conflict),
        ("source_remains", unknown, unknown),
        ("source_404_parent", unknown, unknown),
    ] {
        let (w, _) = setup(profile());
        let bytes = std::fs::read(files(w.dir.path(), w.op()).0).unwrap();
        let rename = Cell::new(false);
        let allocated = Cell::new(false);
        let replay = Cell::new(false);
        let service = Recording(|r: Request| {
            let stage = r.url().path().ends_with("/seed.vlite");
            let target = r.url().path() == "/tenant-data/vectors.vlite";
            if r.method() == reqwest::Method::GET {
                assert!(stage || target);
                let present = if target {
                    fault == "occupied" || rename.get() || replay.get()
                } else {
                    fault == "occupied_stage"
                        || allocated.get()
                            && (!rename.get() && !replay.get() || fault == "source_remains")
                };
                if !present {
                    if stage && rename.get() && fault == "source_404_parent" {
                        return Ok(Reply {
                            error_code: Some("ParentNotFound".into()),
                            ..reply(404, vec![])
                        });
                    }
                    return Ok(reply(404, vec![]));
                }
                // Same length, not the verified image: allocation or a partial range
                // (or a foreign final) must not pass even after a successful PUT.
                let mut observed = bytes.clone();
                if stage && fault == "partial_stage" || target && fault == "wrong_final" {
                    *observed.last_mut().unwrap() ^= 1;
                }
                return Ok(reply(200, observed));
            }
            assert!(!replay.get(), "mutating replay after {fault}");
            match r.url().query() {
                Some("restype=directory") => assert!(!stage && !target),
                None => assert!(stage && fault != "occupied_stage" && !allocated.replace(true)),
                Some("comp=range") => assert!(stage && allocated.get()),
                Some("comp=rename") => {
                    assert!(target && !rename.replace(true));
                    assert_eq!(r.headers()["x-ms-file-rename-replace-if-exists"], "false");
                    return Ok(match fault {
                        "forbidden" => reply(403, vec![]),
                        "collision" => Reply {
                            error_code: Some("ResourceAlreadyExists".into()),
                            ..reply(409, vec![])
                        },
                        _ => reply(200, vec![]),
                    });
                }
                other => panic!("unexpected {other:?}"),
            }
            Ok(reply(201, vec![]))
        });
        assert_eq!(
            run(&w, &owner(&w), &service).unwrap_err().code,
            first,
            "{fault}"
        );
        assert_eq!(
            rename.get(),
            !matches!(fault, "occupied" | "occupied_stage" | "partial_stage")
        );
        replay.set(true);
        assert_eq!(
            run(&w, &owner(&w), &service).unwrap_err().code,
            resumed,
            "{fault}"
        );
    }
}

#[test]
fn partial_or_foreign_stage_is_never_reopened_and_cancellation_stops_before_upload() {
    for cancel in [false, true] {
        let (w, _) = setup(profile());
        let puts = Cell::new(0);
        let service = Recording(|r: Request| {
            if r.method() == reqwest::Method::GET {
                assert_eq!(r.url().path(), "/tenant-data/vectors.vlite");
                return Ok(reply(404, vec![]));
            }
            assert_eq!(puts.replace(1), 0);
            assert_eq!(r.url().query(), Some("restype=directory"));
            if cancel {
                request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
            }
            Ok(reply(if cancel { 201 } else { 409 }, vec![]))
        });
        let expected = if cancel {
            "operation_not_provisionable"
        } else {
            "seed_install_unconfirmed"
        };
        assert_eq!(run(&w, &owner(&w), &service).unwrap_err().code, expected);
        assert_eq!(run(&w, &owner(&w), &service).unwrap_err().code, expected);
        assert_eq!(puts.get(), 1);
        assert_eq!(
            w.ops.journal(w.op()).unwrap().steps.last().unwrap().outcome,
            StepOutcome::Uncertain {}
        );
    }
}

#[test]
fn existing_foreign_final_and_misbound_profiles_cannot_dispatch() {
    let (w, _) = setup(profile());
    let foreign = Recording(|r: Request| {
        assert_eq!(r.method(), reqwest::Method::GET);
        assert_eq!(r.url().path(), "/tenant-data/vectors.vlite");
        Ok(reply(200, b"different database".to_vec()))
    });
    let foreign_fence = Fence {
        attempt: "not-the-owner".into(),
        epoch: owner(&w).epoch,
    };
    assert_eq!(
        run(&w, &foreign_fence, &foreign).unwrap_err().code,
        "actuator_not_owner"
    );
    assert_eq!(
        run(&w, &owner(&w), &foreign).unwrap_err().code,
        "seed_install_conflict"
    );
    let changes: &[fn(&mut Value)] = &[
        |p| p["resources"][0]["body"]["properties"]["template"]["initContainers"] = json!([]),
        |p| p["resources"][1]["body"]["properties"]["azureFile"]["accessMode"] = json!("ReadOnly"),
        |p| p["resources"][1]["body"]["properties"]["azureFile"]["shareName"] = json!("../another"),
        |p| p["resources"][1]["body"]["properties"]["azureFile"]["accountName"] = Value::Null,
        |p| {
            p["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                [0]["subPath"] = json!("unrelated")
        },
        |p| {
            p["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageName"] =
                json!("other")
        },
        |p| {
            p["resources"][0]["body"]["properties"]["template"]["containers"][0]["args"][0] =
                json!("/other/vectors.vlite")
        },
    ];
    for change in changes {
        let mut p = profile();
        change(&mut p);
        let (w, _) = setup(p);
        let journal = w.ops.journal(w.op()).unwrap();
        assert_eq!(
            run(
                &w,
                &owner(&w),
                &Recording(|_| panic!("sent before binding"))
            )
            .unwrap_err()
            .code,
            "seed_share_unbound"
        );
        assert_eq!(w.ops.journal(w.op()).unwrap(), journal);
    }
}

/// The installer holds the fence generation it was claimed at. After the
/// owner changes and even returns (A/1 -> B/2 -> A/3), a retained A/1
/// installer is refused `actuator_fence_stale` before any request, and
/// journals nothing; the attempt name alone does not admit it.
#[test]
fn a_superseded_installer_fence_sends_nothing_even_after_its_owner_returns() {
    let (w, _) = setup(profile());
    let old = w.ops.claim(w.op(), ATTEMPT, None).unwrap();
    assert_eq!(old.epoch, 1);
    let stopped = |attempt: &str, fence| ActuatorStopped::proven_for_test(attempt, fence);
    w.ops
        .claim(w.op(), "worker-b", Some(&stopped(ATTEMPT, 1)))
        .unwrap();
    let back = w
        .ops
        .claim(w.op(), ATTEMPT, Some(&stopped("worker-b", 2)))
        .unwrap();
    assert_eq!(back.epoch, 3);
    let journal = w.ops.journal(w.op()).unwrap();
    let sent = Cell::new(0);
    let service = Recording(|_| {
        sent.set(sent.get() + 1);
        Ok(reply(404, vec![]))
    });
    assert_eq!(
        run(&w, &old, &service).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(sent.get(), 0);
    assert_eq!(w.ops.journal(w.op()).unwrap(), journal);
}

/// A supersession while a request is in flight is not revoked by the
/// journal (a resource-side storage fence is still required), but the
/// installer's next request admission is: no further PUT is sent, and the
/// new owner reconciles the uncertain stage instead of replaying it.
#[test]
fn an_installer_superseded_mid_flight_admits_no_further_request() {
    let (w, _) = setup(profile());
    let old = w.ops.claim(w.op(), ATTEMPT, None).unwrap();
    let puts = Cell::new(0);
    let service = Recording(|r: Request| {
        if r.method() == reqwest::Method::GET {
            return Ok(reply(404, vec![]));
        }
        puts.set(puts.get() + 1);
        if puts.get() == 1 {
            assert_eq!(r.url().query(), Some("restype=directory"));
            let stopped = |attempt: &str, fence| ActuatorStopped::proven_for_test(attempt, fence);
            w.ops
                .claim(w.op(), "worker-b", Some(&stopped(ATTEMPT, 1)))
                .unwrap();
            w.ops
                .claim(w.op(), ATTEMPT, Some(&stopped("worker-b", 2)))
                .unwrap();
        }
        Ok(reply(201, vec![]))
    });
    assert_eq!(
        run(&w, &old, &service).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(puts.get(), 1);
    let step = w.ops.journal(w.op()).unwrap().steps.pop().unwrap();
    assert_eq!(step.action.operation, "stage_seed_filerest_v1");
    assert_eq!(step.outcome, StepOutcome::Uncertain {});
    let current = owner(&w);
    assert_eq!(current.epoch, 3);
    assert_eq!(
        run(&w, &current, &service).unwrap_err().code,
        "seed_install_unconfirmed"
    );
    assert_eq!(puts.get(), 1);
}
