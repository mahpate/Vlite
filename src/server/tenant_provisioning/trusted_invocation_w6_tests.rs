//! DD-009 decision 41 W6, step `suffix`: the staged run `work
//! --suffix-request <n>` runs (`suffix_context::RequestedSuffix`), over
//! item 8's world. Its request names the transfer, the stage, the campaign
//! binding, the C4 pair and the successor route. The bytes it references
//! are retained in the run's evidence store, and the run reads each through
//! its connection's evidence pair. Every anchor that needs only reads is
//! checked before the request's single-use marker is written, and the
//! marker is written before B's C4 (the section 1.8 addendum, sections D
//! and E).

use super::*;
use crate::server::cloud_backup::{Cond, fake::Fault};
use crate::server::tenant_provisioning::{
    suffix_context::{RequestedC4, RequestedSuffix, SuffixConnection},
    trusted_invocation::DrvFiles,
};
use qualification::{ArtifactRef, TaggedDigest};

/// A tenant no binding or operation here is for.
const OTHER: &str = "abcdef0123456789abcdef0123456789";

/// The world as a requested staged run's connection: its evidence store
/// under the evidence prefix, and the invocation of the binding and C4 pair
/// it is given, over the world's stores, beside the landed transfer's
/// control state and operation records. It records what it assembles.
struct Connection<'a> {
    world: &'a World,
    assembled: std::cell::RefCell<Vec<(CampaignBinding, C4Refs)>>,
}

impl<'a> Connection<'a> {
    fn new(world: &'a World) -> Self {
        Self {
            world,
            assembled: std::cell::RefCell::default(),
        }
    }
}

impl SuffixConnection for Connection<'_> {
    fn evidence_pair(&self) -> (&dyn ObjectStore, &str) {
        (self.world.evidence.as_ref(), EVIDENCE_PREFIX)
    }

    fn staged(
        &self,
        binding: CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
    ) -> Result<(Control, TrustedInvocation), ApiError> {
        let c4 = C4Refs::for_test(foundation.clone(), live.clone());
        self.assembled
            .borrow_mut()
            .push((binding.clone(), c4.clone()));
        Ok((
            Control::for_test(self.world.records(), "control/state.json", "ops"),
            self.world.invocation_with(binding, c4, |_, _| {})?,
        ))
    }
}

/// A binding digest of a request's form: `value` × 32 under the C4 binding
/// domain.
fn digest(value: &str) -> TaggedDigest {
    TaggedDigest {
        algorithm: "sha256".into(),
        domain: "vlite.s8-c4-binding/1".into(),
        value: value.repeat(32),
    }
}

/// Retains `bytes` once, at their content address under the evidence
/// prefix, and returns their reference.
fn retained(world: &World, bytes: &[u8]) -> ArtifactRef {
    let raw_sha256 = sha_hex(bytes);
    let name = format!("objects/{raw_sha256}");
    let key = format!("{EVIDENCE_PREFIX}{name}");
    let retention_revision = match world.evidence.get(&key, u64::MAX) {
        Ok(blob) => blob.etag,
        Err(_) => world.evidence.put(&key, bytes, Cond::Create).unwrap(),
    };
    ArtifactRef {
        name,
        raw_sha256,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision,
    }
}

/// One suffix request: its envelope's fields and the bytes its values
/// reference.
struct Request {
    tenant: String,
    run_id: String,
    binding_digest: TaggedDigest,
    operation: String,
    attempt: String,
    fence: u64,
    binding: Vec<u8>,
    route: Vec<u8>,
}

/// What [`Request::publish`] retained: the C4 pair, and the binding's and
/// the route's references.
struct Published {
    c4: C4Refs,
    binding: ArtifactRef,
    route: ArtifactRef,
}

impl Request {
    /// The request for the world's landed transfer at stage `stage-1`,
    /// fence 2, with G's S8-domain binding and the route CR-I8-2's checks
    /// accept.
    fn new(world: &World) -> Self {
        let binding = binding(s8_domain);
        Self {
            tenant: TENANT.into(),
            run_id: binding.run_id.clone(),
            binding_digest: digest("b1"),
            operation: world.lab.intent().operation_id.clone(),
            attempt: "stage-1".into(),
            fence: 2,
            binding: serde_json::to_vec(&binding).unwrap(),
            route: serde_json::to_vec(&successor_route(world)).unwrap(),
        }
    }

    /// Retains the bytes this request references in the world's evidence
    /// store and publishes the request as `n`, canonically encoded.
    fn publish(&self, world: &World, n: u64) -> Published {
        let published = Published {
            c4: C4Refs::for_test(
                retained(world, br#"{"c4":"foundation"}"#),
                retained(world, br#"{"c4":"live"}"#),
            ),
            binding: retained(world, &self.binding),
            route: retained(world, &self.route),
        };
        let envelope = json!({
            "binding_digest": self.binding_digest, "n": n, "run_id": self.run_id,
            "schema": "vlite.s8-drv-request/1", "step": "suffix", "tenant_id": self.tenant,
            "values": {
                "c4_foundation": published.c4.foundation(), "c4_live": published.c4.live(),
                "campaign_binding": published.binding, "operation_id": self.operation,
                "successor_route": published.route, "suffix_attempt": self.attempt,
                "suffix_fence": self.fence,
            },
        });
        world
            .evidence
            .put(
                &format!("{EVIDENCE_PREFIX}requests/v1/suffix/{n}.json"),
                &serde_json::to_vec(&envelope).unwrap(),
                Cond::Create,
            )
            .unwrap();
        published
    }
}

/// The staged run of request `n` for `--tenant` `tenant`, over `connection`
/// with B's C4 `c4`: the transfer it names, or its refusal. Its files are
/// never read here.
fn run(
    tenant: &str,
    n: u64,
    connection: &Connection<'_>,
    c4: RequestedC4<'_>,
) -> Result<String, ApiError> {
    let files = DrvFiles {
        control_target: "control.json".into(),
        control_key: None,
        object: "state.json".into(),
        authority_target: "authority.json".into(),
        authority_key: None,
        evidence_target: "evidence.json".into(),
        evidence_key: None,
    };
    RequestedSuffix {
        tenant: tenant.into(),
        n,
        files,
    }
    .runner_over(connection, c4)
    .map(|(operation, _, _)| operation)
}

/// The marker of suffix request `n` under the operation records' root.
fn marker(n: u64) -> String {
    format!("ops/requests/v1/consumed/suffix/{n}.json")
}

/// W6, step `suffix`: the run is the stage its request names. The
/// invocation holds the binding and the C4 pair the request references, B
/// is asked for the request's operation, attempt and fence, and G then
/// qualifies (here it refuses at its acceptance read-back, for none was
/// published). The request's marker, naming its raw SHA-256, is written
/// before B is asked. The same `n` again is `drv_request_consumed`, and B
/// is not asked. A binding digest B verified that is not the request's is
/// `drv_request_mismatch` after B, before G, and its marker stays.
#[test]
fn w6_a_suffix_request_qualifies_its_stage_and_writes_its_marker_before_b() {
    let world = World::new();
    let request = Request::new(&world);
    let published = request.publish(&world, 1);
    let connection = Connection::new(&world);
    let asked = std::cell::Cell::new(0);
    let verified = std::cell::Cell::new("b1");
    let b = |ops: &Operations,
             invocation: &TrustedInvocation,
             intent: &Intent,
             claim: &transfer::StagedClaim| {
        asked.set(asked.get() + 1);
        assert!(
            world.lab.memory().raw(&marker(asked.get())).is_some(),
            "the marker is written before B is asked"
        );
        assert!(Arc::ptr_eq(&ops.store, &world.records()));
        assert_eq!(invocation.binding(), &binding(s8_domain));
        assert_eq!(invocation.c4(), &published.c4);
        assert_eq!(intent.operation_id, request.operation);
        assert_eq!(
            *claim,
            transfer::StagedClaim {
                attempt: request.attempt.clone(),
                fence: request.fence,
            }
        );
        Ok(VerifiedCampaignC4::for_test(
            digest("f0"),
            digest(verified.get()),
            digest("1e"),
            artifact(),
            suffix_live(&intent.operation_id, &claim.attempt, claim.fence),
        ))
    };
    let error = refused(run(TENANT, 1, &connection, &b));
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error.message.contains("packet G") && error.message.contains("acceptance read-back"),
        "G runs after B: {}",
        error.message
    );
    assert_eq!(asked.get(), 1);
    assert_eq!(
        *connection.assembled.borrow(),
        [(binding(s8_domain), published.c4.clone())]
    );
    let request_sha256 = sha_hex(
        &world
            .evidence
            .get(
                &format!("{EVIDENCE_PREFIX}requests/v1/suffix/1.json"),
                u64::MAX,
            )
            .unwrap()
            .bytes,
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&world.lab.memory().raw(&marker(1)).unwrap()).unwrap(),
        json!({"n": 1, "request_sha256": request_sha256,
            "schema": "vlite.s8-drv-request-consumed/1", "step": "suffix"})
    );

    let before = objects(world.lab.memory());
    let error = refused(run(TENANT, 1, &connection, &b));
    assert_eq!(error.code, "drv_request_consumed", "{}", error.message);
    assert_eq!(asked.get(), 1, "B is not asked for a consumed n");
    assert_eq!(objects(world.lab.memory()), before);

    request.publish(&world, 2);
    verified.set("b2");
    let error = refused(run(TENANT, 2, &connection, &b));
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "drv_request_mismatch",
            "DD-009 W6 request suffix/2: binding_digest differs from trusted input"
        )
    );
    assert_eq!(asked.get(), 2);
    assert!(world.lab.memory().raw(&marker(2)).is_some());
}

/// W6, step `suffix`: each refusal before the marker writes nothing, so its
/// `n` is not spent, and B is never asked:
/// - no request at `n`, or another tenant's;
/// - a successor route or a campaign binding that is not retained, or not
///   what it must decode to;
/// - another tenant's binding, or another run's (section D);
/// - after the invocation is assembled: an operation that is not the
///   landed transfer, and a route CR-I8-2's checks refuse;
/// - a marker that cannot be written.
#[test]
fn w6_a_refused_suffix_request_spends_no_n_and_never_asks_b() {
    type Edit = fn(&World, &mut Request);
    type After = fn(&World, &Published);
    /// What a row refuses, its edits, whether the invocation is assembled
    /// first, and its code and message fragment.
    type Row = (
        &'static str,
        Edit,
        Option<After>,
        bool,
        &'static str,
        &'static str,
    );
    let none: After = |_, _| {};
    let rows: [Row; 11] = [
        (
            "no request",
            |_, _| {},
            None,
            false,
            "drv_request_missing",
            "request object is missing",
        ),
        (
            "another tenant's request",
            |_, request| request.tenant = OTHER.into(),
            Some(none),
            false,
            "drv_request_mismatch",
            "tenant_id differs from trusted input",
        ),
        (
            "an unretained successor route",
            |_, _| {},
            Some(|world, published| {
                world
                    .evidence
                    .delete(&format!("{EVIDENCE_PREFIX}{}", published.route.name))
                    .unwrap()
            }),
            false,
            "drv_request_invalid",
            "successor_route: the referenced artifact is missing",
        ),
        (
            "a successor route that is not a route",
            |_, request| request.route = br#"{"tenant":"x"}"#.to_vec(),
            Some(none),
            false,
            "invocation_file_invalid",
            "the suffix request's successor_route: invalid route JSON",
        ),
        (
            "an unretained campaign binding",
            |_, _| {},
            Some(|world, published| {
                world
                    .evidence
                    .delete(&format!("{EVIDENCE_PREFIX}{}", published.binding.name))
                    .unwrap()
            }),
            false,
            "drv_request_invalid",
            "campaign_binding: the referenced artifact is missing",
        ),
        (
            "a campaign binding that is not a binding",
            |_, request| request.binding = br#"{"run_id":"0123456789ab"}"#.to_vec(),
            Some(none),
            false,
            "drv_request_invalid",
            "campaign_binding is not a campaign binding",
        ),
        (
            "another tenant's campaign binding",
            |_, request| {
                request.binding = serde_json::to_vec(&binding(|binding| {
                    s8_domain(binding);
                    binding["scope"]["tenant_id"] = OTHER.into();
                }))
                .unwrap()
            },
            Some(none),
            false,
            "drv_request_mismatch",
            "the campaign binding's tenant differs from trusted input",
        ),
        (
            "another run's campaign binding",
            |_, request| request.run_id = "ba9876543210".into(),
            Some(none),
            false,
            "drv_request_mismatch",
            "run_id differs from trusted input",
        ),
        (
            "an operation that is not the landed transfer",
            |_, request| request.operation = "f".repeat(32),
            Some(none),
            true,
            "operation_not_found",
            "",
        ),
        (
            "a route CR-I8-2's checks refuse",
            |world, request| {
                let mut route = successor_route(world);
                route.epoch = route.epoch.map(|epoch| epoch + 1);
                request.route = serde_json::to_vec(&route).unwrap();
            },
            Some(none),
            true,
            "invocation_binding_mismatch",
            "",
        ),
        (
            "a marker that cannot be written",
            |world, _| {
                world
                    .lab
                    .memory()
                    .fault(Op::Put, "/requests/v1/consumed/", Fault::Refuse, 0, 1)
            },
            Some(none),
            true,
            "drv_request_unavailable",
            "marker create was not confirmed",
        ),
    ];
    for (row, edit, after, assembled, code, fragment) in rows {
        let world = World::new();
        let mut request = Request::new(&world);
        edit(&world, &mut request);
        if let Some(after) = after {
            let published = request.publish(&world, 0);
            after(&world, &published);
        }
        let connection = Connection::new(&world);
        let before = objects(world.lab.memory());
        let asked = std::cell::Cell::new(0);
        let error = refused(run(TENANT, 0, &connection, &|_, _, _, _| {
            asked.set(asked.get() + 1);
            Err(Outcome::Unsupported {
                reason: "B is not asked".into(),
            })
        }));
        assert_eq!(error.code, code, "{row}: {}", error.message);
        assert!(error.message.contains(fragment), "{row}: {}", error.message);
        assert_eq!(asked.get(), 0, "{row}: B is never asked");
        assert_eq!(
            objects(world.lab.memory()),
            before,
            "{row}: nothing written"
        );
        assert_eq!(
            connection.assembled.borrow().len(),
            usize::from(assembled),
            "{row}: assembled only once the request's reads pass"
        );
    }
}

/// W6, step `suffix`: the production connection (`DrvConnected`) assembles
/// a requested staged run's invocation from its request's binding and C4
/// pair, at `work`'s call point, over the control target it read: its
/// operation records are the invocation's operations pair. Its evidence
/// pair is the evidence store under the target's prefix. A binding whose
/// product half is not the live one refuses, naming the request's binding.
#[test]
fn w6_drv_connected_assembles_a_requested_run_at_work() {
    let live = Live::new();
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let files = DrvFiles {
        control_target: file("control.json", CONTROL_TARGET),
        control_key: None,
        object: "state.json".into(),
        authority_target: file("authority.json", AUTHORITY_TARGET),
        authority_key: None,
        evidence_target: file("evidence.json", EVIDENCE_TARGET),
        evidence_key: None,
    };
    let control: Arc<dyn ObjectStore> = live.ops.store.clone();
    let connector = |target: &Target, _: Option<Vec<u8>>| {
        let store: Arc<dyn ObjectStore> = match (
            target.container.as_str(),
            target.coordination_container.as_deref(),
        ) {
            ("s8-control-data", Some("s8-control")) => control.clone(),
            ("s8-data", Some("s8-authority")) => live.authority.clone(),
            ("s8-data", None) => live.archive.clone(),
            ("s8-evidence", None) => live.evidence.clone(),
            other => panic!("another target: {other:?}"),
        };
        Ok(store)
    };
    let connected = DrvConnected::connect_with(
        &files,
        &connector,
        Box::new(|_: &Target| -> Result<ManagedIdentityClaims, ApiError> {
            panic!("a staged run reads no claims")
        }),
        Arc::new(|| Ok(NOW)),
    )
    .unwrap();
    let (evidence, prefix) = connected.evidence_pair();
    assert!(std::ptr::addr_eq(evidence, live.evidence.as_ref()));
    assert_eq!(prefix, EVIDENCE_PREFIX);

    let binding = live.binding();
    let c4 = c4();
    let (staged_control, invocation) = connected
        .staged(binding.clone(), c4.foundation(), c4.live())
        .unwrap();
    assert_eq!(invocation.binding(), &binding);
    assert_eq!(invocation.c4(), &c4);
    assert_eq!(invocation.call_point(), CallPoint::Work);
    assert_eq!(invocation.retained_capacity(), None);
    assert_eq!(invocation.now_unix_ms().unwrap(), NOW);
    assert!(Arc::ptr_eq(invocation.operations().store(), &control));
    let ops = staged_control.ops();
    assert!(Arc::ptr_eq(&ops.store, &control));
    assert_eq!(ops.prefix, OPERATIONS);

    let mut other = binding;
    other.scope.lineage = "f".repeat(16);
    let error = refused(connected.staged(other, c4.foundation(), c4.live()));
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "invocation_binding_mismatch",
            "DD-009 E7 amendment 3: the suffix request's campaign binding's product half is not the live one"
        )
    );
}

/// The W6 review's M19, through the command line's own parse
/// (`admin::parse_command`): `work --suffix-request` routes each target
/// file to its role, so the requested run's production connection reads
/// the authority target as its authority, and assembles over that file's
/// bytes and store. Given the control target as its authority target, whose
/// scope and bytes differ from the binding's, the run refuses at assembly,
/// before its request's marker, and writes nothing: at the authority read
/// where the control target's root holds no authority record, or else at
/// the product half, whose archive-target digest is over the authority
/// target's bytes. Targets of identical bytes would pass assembly instead
/// (section 17, W6b-M19).
#[test]
fn w6_the_command_line_routes_a_requested_run_to_its_authority_target() {
    use crate::server::tenant_provisioning::admin::{self, Command, TransferWorkSource};
    let live = Live::new();
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let (control, authority, evidence) = (
        file("control.json", CONTROL_TARGET),
        file("authority.json", AUTHORITY_TARGET),
        file("evidence.json", EVIDENCE_TARGET),
    );
    let admin_dir = dir.path().join("admin");
    std::fs::create_dir(&admin_dir).unwrap();
    let parsed = |authority_target: &str| {
        let args = [
            "work",
            "--suffix-request",
            "7",
            "--tenant",
            TENANT,
            "--evidence-target-file",
            &evidence,
            "--authority-target-file",
            authority_target,
            "--target-file",
            &control,
            "--object",
            "state.json",
            "--admin-dir",
            admin_dir.to_str().unwrap(),
        ]
        .map(std::ffi::OsString::from);
        match admin::parse_command(&args).unwrap() {
            (
                Command::TransferWork {
                    work: TransferWorkSource::Suffix(requested),
                    ..
                },
                _,
                _,
            ) => *requested,
            _ => panic!("work --suffix-request is a requested staged run"),
        }
    };
    let path = std::path::PathBuf::from;
    let requested = parsed(&authority);
    assert_eq!((requested.tenant.as_str(), requested.n), (TENANT, 7));
    let files = &requested.files;
    assert_eq!(
        (
            &files.control_target,
            &files.authority_target,
            &files.evidence_target,
            files.object.as_str()
        ),
        (
            &path(&control),
            &path(&authority),
            &path(&evidence),
            "state.json"
        )
    );

    let control_store = Arc::new(Memory::default());
    let control_archive = Arc::new(Memory::default());
    let connect = |files: &DrvFiles| {
        let connector = |target: &Target, _: Option<Vec<u8>>| {
            let store: Arc<dyn ObjectStore> = match (
                target.container.as_str(),
                target.coordination_container.as_deref(),
            ) {
                ("s8-control-data", Some("s8-control")) => control_store.clone(),
                // The control target in the authority role: its data
                // container as the archive store.
                ("s8-control-data", None) => control_archive.clone(),
                ("s8-data", Some("s8-authority")) => live.authority.clone(),
                ("s8-data", None) => live.archive.clone(),
                ("s8-evidence", None) => live.evidence.clone(),
                other => panic!("another target: {other:?}"),
            };
            Ok(store)
        };
        DrvConnected::connect_with(
            files,
            &connector,
            Box::new(|_: &Target| -> Result<ManagedIdentityClaims, ApiError> {
                panic!("a staged run reads no claims")
            }),
            Arc::new(|| Ok(NOW)),
        )
        .unwrap()
    };
    let binding = live.binding();
    let c4 = c4();
    let (_, invocation) = connect(files)
        .staged(binding.clone(), c4.foundation(), c4.live())
        .unwrap();
    assert_eq!(
        invocation.archive_target_bytes(),
        AUTHORITY_TARGET.as_bytes()
    );
    let authority_store: Arc<dyn ObjectStore> = live.authority.clone();
    assert!(Arc::ptr_eq(
        invocation.authority().store(),
        &authority_store
    ));

    let crossed = parsed(&control);
    assert_eq!(crossed.files.authority_target, path(&control));
    let stores = [
        &control_store,
        &control_archive,
        &live.authority,
        &live.archive,
        &live.evidence,
    ];
    let snapshot = || {
        stores.map(|store| {
            let names = store.names();
            names
                .into_iter()
                .map(|name| {
                    let bytes = store.raw(&name);
                    (name, bytes)
                })
                .collect::<Vec<_>>()
        })
    };
    let before = snapshot();
    let error =
        refused(connect(&crossed.files).staged(binding.clone(), c4.foundation(), c4.live()));
    assert_eq!(error.code, "writer_authority_missing", "{}", error.message);
    assert_eq!(snapshot(), before, "nothing is written");

    AuthorityStore::new(control_store.clone(), "control/".into())
        .create_profiled(
            "installation",
            "scope",
            LINEAGE,
            Some(WriterProfile::DisposableV1),
        )
        .unwrap();
    let before = snapshot();
    let error = refused(connect(&crossed.files).staged(binding, c4.foundation(), c4.live()));
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            "invocation_binding_mismatch",
            "DD-009 E7 amendment 3: the suffix request's campaign binding's product half is not the live one"
        )
    );
    assert_eq!(snapshot(), before, "nothing is written");
}
