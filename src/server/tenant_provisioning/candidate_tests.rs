//! design-tenant-provisioning ITEM-010, PRD §3.4 step 7: a reserved create
//! publishes its first candidate tenant credential once, hash-only, into the
//! control-state view (EPIC-004 blocker "OD-004/credential schema"), so
//! activation can verify it. Offline over the fake `ObjectStore`: nothing is
//! dispatched to any cloud, and readiness still needs a qualified clock
//! proof (OD-005) that production does not have.
use super::aca::{Observed, Revision, Revisions};
use super::*;
use crate::server::authority::{AuthorityStore, HeadRef};
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use crate::server::control_state::{Edit, Route};
use crate::server::{credentials, tenants};
use serde_json::Value;
use std::sync::Arc;

const CONTROL: &str = "control/state.json";
const PREFIX: &str = "provisioning";
const TARGET: &str = "target/";
const ADMIN: &str = "admin-aaaaaaaa";
const KEY: &str = "onboard-fabrikam-2026-11-22";
/// A tenant routed to the shared pool, holding `SHARED_CREDENTIAL`.
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const SHARED_CREDENTIAL: &str = "bbbbbbbbbbbb";
const NOW: u64 = 1_700_000_000_000;
const DAY: u64 = 24 * 3600 * 1000;
const LINEAGE: u64 = 0x77;
const PROFILE: &[u8] = br#"{"resources":[{"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer","ownership":"owned","body":{"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}}}]}"#;
const INIT: &[u8] = br#"{"dimension":"from-approved-profile"}"#;
const RESOURCE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer";
const APP: &str = "/subscriptions/s/resourceGroups/g/providers/Microsoft.App/containerApps/w1";
const MANIFEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn grant() -> CandidateGrant {
    CandidateGrant {
        name: "fabrikam-initial".into(),
        operations: vec!["read".into(), "search".into(), "write".into()],
        graphs: None,
        expires_unix_ms: NOW + 30 * DAY,
    }
}

fn id_of(token: &str) -> &str {
    let rest = token.strip_prefix(credentials::TOKEN_PREFIX).unwrap();
    rest.split_once('_').unwrap().0
}

fn secret_of(token: &str) -> &str {
    let rest = token.strip_prefix(credentials::TOKEN_PREFIX).unwrap();
    rest.split_once('_').unwrap().1
}

/// A candidate minted under `grant()` (or `operations`) and `lineage`
/// outside the operation's flow, with its token.
fn minted_with(
    tenant: &str,
    lineage: u64,
    operations: &[String],
) -> (credentials::Candidate, String) {
    let grant = grant();
    credentials::candidate(
        tenant,
        lineage,
        &grant.name,
        operations,
        None,
        grant.expires_unix_ms,
        NOW,
    )
    .unwrap()
}

fn minted(tenant: &str) -> credentials::Candidate {
    minted_with(tenant, LINEAGE, &grant().operations).0
}

struct World {
    memory: Arc<Memory>,
    ops: Operations,
    objects: Objects,
    /// The admin directory as a stale re-import reads it: it knows the new
    /// tenant, but not the candidate credential published for it.
    credentials: credentials::Store,
    tenants: tenants::Store,
    intent: Intent,
}

/// `OTHER` routed shared with its credential, and an accepted create whose
/// tenant ID is allocated but not reserved yet.
fn world() -> World {
    let (credentials, _) = credentials::tests::issued(&[(SHARED_CREDENTIAL, Some(OTHER))], LINEAGE);
    let shared = tenants::Store::for_test(vec![tenants::Tenant::for_test(OTHER, None)]);
    let memory = Arc::new(Memory::default());
    let objects = Objects::new(memory.clone(), CONTROL);
    objects
        .create(
            Snapshot::import(&credentials, Some(&shared))
                .unwrap()
                .with_directory(vec![Route::shared_for_test(OTHER)]),
            NOW,
        )
        .unwrap();
    let ops = Operations::new(memory.clone(), PREFIX);
    let payload = Payload::Create {
        name: "fabrikam".into(),
        max_vectors: Some(1000),
        writer_profile: sha(PROFILE),
        initialization: sha(INIT),
        resources: vec![RESOURCE.into()],
        secret_versions: vec!["archive-sas@3".into()],
        archive_target: None,
    };
    let contents = [PROFILE.to_vec(), INIT.to_vec()];
    let intent = ops
        .accept(ADMIN, KEY, &payload, &contents, NOW)
        .unwrap()
        .intent;
    let tenants = tenants::Store::for_test(vec![
        tenants::Tenant::for_test(OTHER, None),
        tenants::Tenant::for_test(&intent.tenant_id, None),
    ]);
    World {
        memory,
        ops,
        objects,
        credentials,
        tenants,
        intent,
    }
}

/// A create holding its reservation with a recorded seed.
fn reserved() -> World {
    let w = world();
    w.reserve();
    w.seed();
    w
}

impl World {
    fn tenant(&self) -> &str {
        &self.intent.tenant_id
    }

    fn op(&self) -> &str {
        &self.intent.operation_id
    }

    fn snapshot(&self) -> Snapshot {
        self.objects.read().unwrap().0
    }

    /// What `admin` publishes for a create: the tenant's metadata and its
    /// reservation, unrouted, in one generation.
    fn reserve(&self) {
        let tenant = tenants::Tenant::for_test(self.tenant(), None);
        self.objects
            .update(NOW, |current| {
                current.with_tenant(&tenant)?.reserve(
                    self.tenant(),
                    self.op(),
                    Kind::Create,
                    &self.intent.request_digest,
                )
            })
            .unwrap();
    }

    fn seed(&self) {
        self.ops.claim(self.op(), "worker-a", None).unwrap();
        let seed = Seed {
            lineage: LINEAGE,
            digest: sha(b"seed"),
        };
        self.ops
            .record_seed(self.op(), &self.ops.fence_now(self.op(), "worker-a"), &seed)
            .unwrap();
    }

    fn publish(&self) -> Result<String, ApiError> {
        publish_candidate(&self.ops, &self.objects, &self.intent, &grant(), NOW)
            .map(|minted| minted.token().to_owned())
    }

    fn replace(&self, expected_generation: u64) -> Result<String, ApiError> {
        replace_published_candidate(
            &self.ops,
            &self.objects,
            &self.intent,
            expected_generation,
            &grant(),
            NOW,
        )
        .map(|minted| minted.token().to_owned())
    }

    /// A publisher resuming the view publication of `candidate` (replacing
    /// `revoked`, so as generation `revoked.len() + 1`) after stalling past
    /// its delivery record.
    fn resume(
        &self,
        candidate: &credentials::Candidate,
        revoked: &[String],
    ) -> Result<(), ApiError> {
        let generation = revoked.len() as u64 + 1;
        publish_view(
            &self.objects,
            &self.intent,
            generation,
            candidate,
            revoked,
            NOW,
        )
    }

    fn delivery(&self) -> Delivery {
        self.ops.delivery(self.op()).unwrap().unwrap()
    }

    fn suspend(&self) {
        self.objects
            .apply(
                NOW,
                &Edit::Suspend(self.tenant().to_owned(), true),
                None,
                None,
            )
            .unwrap();
    }

    /// The published credential entries bound to the new tenant.
    fn bound(&self) -> Vec<Value> {
        let state: Value = serde_json::from_slice(&self.memory.raw(CONTROL).unwrap()).unwrap();
        state["credentials"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["tenant_id"] == self.tenant())
            .cloned()
            .collect()
    }

    fn credential_count(&self) -> usize {
        let state: Value = serde_json::from_slice(&self.memory.raw(CONTROL).unwrap()).unwrap();
        state["credentials"].as_array().unwrap().len()
    }

    fn guards(&self) -> Guards {
        Guards::new(self.memory.clone(), TARGET)
    }

    /// Serving authority with a first checkpoint and a proven writer-only
    /// route. Production cannot reach this proof: without a qualified clock
    /// proof (OD-005) readiness is refused.
    fn proven(&self) -> (Route, Proof) {
        let authority = AuthorityStore::new(self.memory.clone(), TARGET.into());
        let prepared = establish_authority(
            &self.ops,
            &self.objects,
            &cloud_backup::Sets::new(
                self.memory.clone(),
                self.memory.clone(),
                true,
                TARGET.into(),
            ),
            &self.ops.fence_now(self.op(), "worker-a"),
            &self.intent,
            "install-1",
            "scope-1",
        )
        .unwrap();
        let (claim, observed) = authority.claim(&prepared, NOW).unwrap();
        let head = HeadRef {
            epoch: claim.epoch,
            set_id: "20240101T000000Z-0123456789abcdef".into(),
            manifest_sha256: MANIFEST.into(),
            index_sha256: None,
            sequence: 1,
            chain_sha256: "2".repeat(64),
        };
        authority.advance_head(&claim, &observed, head).unwrap();
        let route = Route {
            reader: None,
            lineage: LINEAGE,
            ..Route::dedicated_for_test(self.tenant(), 1)
        };
        let config = sha(APP.as_bytes());
        let revision = |name: &str, active| Revision {
            name: name.into(),
            active,
            config_digest: config.clone(),
        };
        let readiness = Readiness {
            archive_manifest_sha256: MANIFEST.into(),
            writer: Observed {
                owner: Some(format!("{}:{}", aca::OWNER_TAG, self.tenant())),
                config_digest: config.clone(),
                succeeded: true,
                revisions: Revisions::Complete(vec![revision("r0", false), revision("r1", true)]),
                mounts: false,
            },
            policy_generation_required: 3,
            policy_generation_observed: 3,
            served: Served::for_test(&format!("writer-{}.internal", self.tenant()), 1),
            projection_generation: 0,
            authenticated: true,
            route: route.clone(),
        };
        let unproven = prove(&self.ops, &authority, &self.intent, &readiness, None).unwrap_err();
        assert_eq!(
            (unproven.status, unproven.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "projection_freshness_unproven"
            )
        );
        let clock = projection::ClockProof::for_test(50);
        let proof = prove(
            &self.ops,
            &authority,
            &self.intent,
            &readiness,
            Some(&clock),
        )
        .unwrap();
        (route, proof)
    }

    fn activate(&self, route: &Route, proof: &Proof) -> Result<Sealed, ApiError> {
        let delivered = self.ops.delivered(self.op())?;
        activate_create(
            &self.ops,
            &self.objects,
            &self.guards(),
            &self.intent,
            route,
            proof,
            &delivered,
            NOW,
            || Ok(NOW),
        )
    }
}

#[test]
fn a_published_candidate_lets_the_create_activate() {
    // Before: a delivery whose credential nothing published blocks
    // activation, as production does today.
    let w = reserved();
    let (route, proof) = w.proven();
    w.ops.issue_candidate(w.op(), "cccccccccccc").unwrap();
    w.ops
        .acknowledge_delivery(w.op(), 1, "cccccccccccc")
        .unwrap();
    assert_eq!(
        w.activate(&route, &proof).unwrap_err().code,
        "credential_view_unpublished"
    );
    assert!(w.snapshot().record_for(w.tenant()).is_none());

    // After: the operation publishes its own candidate, the administrator
    // acknowledges its private delivery and the create activates.
    let w = reserved();
    let (route, proof) = w.proven();
    let token = w.publish().unwrap();
    let delivery = w.ops.delivery(w.op()).unwrap().unwrap();
    assert_eq!(
        (delivery.generation, delivery.credential_id.as_str()),
        (1, id_of(&token))
    );
    assert!(!delivery.acknowledged && delivery.revoked.is_empty());
    assert_eq!(
        w.activate(&route, &proof).unwrap_err().code,
        "credential_delivery_unacknowledged"
    );
    w.ops
        .acknowledge_delivery(w.op(), 1, id_of(&token))
        .unwrap();
    w.activate(&route, &proof).unwrap();
    let snapshot = w.snapshot();
    assert_eq!(snapshot.record_for(w.tenant()), Some(&route));
    assert!(matches!(
        w.ops.terminal(w.op()).unwrap().unwrap().outcome,
        TerminalOutcome::Succeeded { .. }
    ));
    let principal = snapshot.authenticate(&token, NOW).unwrap();
    assert_eq!(principal.tenant_id.as_deref(), Some(w.tenant()));
    assert_eq!(principal.lineage, LINEAGE);
    // Nothing publishes again once the operation ended.
    assert_eq!(w.publish().unwrap_err().code, "operation_terminal");
    assert_eq!(w.bound().len(), 1);
}

#[test]
fn the_published_candidate_is_hash_only_and_bound_to_tenant_and_seed() {
    let w = reserved();
    let before = w.snapshot();
    let token = w.publish().unwrap();
    let (id, secret) = (id_of(&token), secret_of(&token));
    assert_eq!(secret.len(), 43);
    // The secret is returned once and never stored: not in the published
    // view, the journal, the delivery record or anything else written.
    for name in w.memory.names() {
        let raw = String::from_utf8_lossy(&w.memory.raw(&name).unwrap()).into_owned();
        assert!(!raw.contains(secret), "{name} holds the secret");
    }
    let snapshot = w.snapshot();
    assert_eq!(
        snapshot.live_credential(id, NOW),
        Some((Some(w.tenant().to_owned()), LINEAGE))
    );
    assert_eq!(snapshot.live_credential(id, grant().expires_unix_ms), None);
    let bound = w.bound();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0]["secret_sha256"], sha(secret.as_bytes()));
    assert_eq!(bound[0]["collections"], serde_json::json!([]));
    assert_eq!(bound[0]["all"], true);
    assert_eq!(
        bound[0]["operations"],
        serde_json::json!(["read", "search", "write"])
    );
    assert_eq!(bound[0]["lineage"], format!("{LINEAGE:016x}"));
    let principal = snapshot.authenticate(&token, NOW).unwrap();
    assert_eq!(
        (principal.id.as_str(), principal.tenant_id.as_deref()),
        (id, Some(w.tenant()))
    );
    // Only the credential view changed: still unrouted, same slot, and
    // every other credential as it was.
    assert!(snapshot.record_for(w.tenant()).is_none());
    assert_eq!(snapshot.lifecycle(w.tenant()), before.lifecycle(w.tenant()));
    assert_eq!(w.credential_count(), 2);
    assert_eq!(
        snapshot.live_credential(SHARED_CREDENTIAL, NOW),
        before.live_credential(SHARED_CREDENTIAL, NOW)
    );
}

#[test]
fn only_a_seeded_uncancelled_reserved_create_publishes() {
    let refused = |w: &World| {
        let error = w.publish().unwrap_err();
        assert!(w.ops.delivery(w.op()).unwrap().is_none());
        assert!(w.bound().is_empty());
        error.code
    };
    // Not reserved yet.
    let w = world();
    w.seed();
    assert_eq!(refused(&w), "operation_not_provisionable");
    // Reserved, but nothing seeded: no lineage to bind.
    let w = world();
    w.reserve();
    assert_eq!(refused(&w), "seed_unrecorded");
    // Cancellation requested.
    let w = reserved();
    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
    assert_eq!(refused(&w), "operation_not_provisionable");
    // Ended.
    w.ops.release(&w.objects, &w.intent, NOW).unwrap();
    assert_eq!(refused(&w), "operation_terminal");
    // Suspended while reserved (a restriction the administrator may add).
    let w = reserved();
    w.objects
        .apply(NOW, &Edit::Suspend(w.tenant().to_owned(), true), None, None)
        .unwrap();
    assert_eq!(refused(&w), "tenant_suspended");
    // Not a create.
    let mut w = reserved();
    w.intent.payload = Payload::Retire {
        tenant_id: w.intent.tenant_id.clone(),
        expected_receipt: "0".repeat(64),
        reason: "test".into(),
        data_disposition: DataDisposition::Retain,
    };
    let error = w.publish().unwrap_err();
    assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(w.ops.delivery(w.op()).unwrap().is_none());

    // The published state guards itself too, independent of the caller:
    // another operation, or a candidate bound to another tenant, is refused.
    let w = reserved();
    let snapshot = w.snapshot();
    let mint = |tenant: &str| {
        credentials::candidate(
            tenant,
            LINEAGE,
            "x",
            &["read".to_owned()],
            None,
            NOW + DAY,
            NOW,
        )
        .unwrap()
        .0
    };
    let error = snapshot
        .with_candidate(
            w.tenant(),
            "another-operation",
            1,
            &mint(w.tenant()),
            &[],
            NOW,
        )
        .err()
        .unwrap();
    assert_eq!(error.code, "lifecycle_not_reserved");
    let error = snapshot
        .with_candidate(w.tenant(), w.op(), 1, &mint(OTHER), &[], NOW)
        .err()
        .unwrap();
    assert_eq!(error.code, "lifecycle_transition_unavailable");
    let error = snapshot
        .with_candidate(OTHER, w.op(), 1, &mint(OTHER), &[], NOW)
        .err()
        .unwrap();
    assert_eq!(error.code, "lifecycle_not_reserved");
    // A replaced ID bound to another tenant is never revoked through it, so
    // the publication is refused rather than leave it live.
    let error = snapshot
        .with_candidate(
            w.tenant(),
            w.op(),
            2,
            &mint(w.tenant()),
            &[SHARED_CREDENTIAL.to_owned()],
            NOW,
        )
        .err()
        .unwrap();
    assert_eq!(error.code, "candidate_revocation_unconfirmed");
    assert!(snapshot.live_credential(SHARED_CREDENTIAL, NOW).is_some());
    // The generation follows exactly its distinct replaced candidates.
    let candidate = mint(w.tenant());
    let own = candidate.id().to_owned();
    for (generation, revoked) in [
        (2, vec![]),
        (1, vec!["cccccccccccc".to_owned()]),
        (3, vec!["cccccccccccc".to_owned(); 2]),
        (2, vec![own]),
        (2, vec!["".to_owned()]),
    ] {
        let error = snapshot
            .with_candidate(w.tenant(), w.op(), generation, &candidate, &revoked, NOW)
            .err()
            .unwrap();
        assert_eq!(error.code, "candidate_generation_invalid", "{revoked:?}");
    }
}

#[test]
fn a_candidate_is_issued_once_and_never_reminted_on_retry() {
    let w = reserved();
    let token = w.publish().unwrap();
    assert_eq!(w.publish().unwrap_err().code, "delivery_candidate_exists");
    let delivery = w.ops.delivery(w.op()).unwrap().unwrap();
    assert_eq!(
        (delivery.generation, delivery.credential_id.as_str()),
        (1, id_of(&token))
    );
    assert_eq!(w.bound().len(), 1);

    // A lost acknowledgement of the view write is resolved by reading back:
    // the token is returned exactly when the view holds the candidate.
    let w = reserved();
    w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
    let token = w.publish().unwrap();
    assert!(w.snapshot().authenticate(&token, NOW).is_ok());

    // A view write that did not apply leaves no token. A retry never mints
    // another candidate silently; only an explicit replacement does, and it
    // confirms the lost candidate is not live.
    let w = reserved();
    w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
    assert_eq!(w.publish().unwrap_err().code, "operation_indeterminate");
    let lost = w.ops.delivery(w.op()).unwrap().unwrap().credential_id;
    assert!(w.bound().is_empty());
    assert_eq!(w.publish().unwrap_err().code, "delivery_candidate_exists");
    assert!(w.bound().is_empty());
    let token = w.replace(1).unwrap();
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(&lost, NOW).is_none());
    assert!(snapshot.authenticate(&token, NOW).is_ok());
    let delivery = w
        .ops
        .acknowledge_delivery(w.op(), 2, id_of(&token))
        .unwrap();
    assert_eq!(delivery.revoked, [lost]);
}

#[test]
fn replacement_revokes_the_old_candidate_in_the_view_before_activation() {
    let w = reserved();
    let (route, proof) = w.proven();
    let first = w.publish().unwrap();
    let second = w.replace(1).unwrap();
    assert_ne!(id_of(&first), id_of(&second));
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(id_of(&first), NOW).is_none());
    assert!(snapshot.authenticate(&first, NOW).is_err());
    assert!(snapshot.authenticate(&second, NOW).is_ok());
    let bound = w.bound();
    let old = bound
        .iter()
        .find(|entry| entry["id"] == id_of(&first))
        .unwrap();
    assert_eq!(old["revoked_unix_ms"], NOW);
    // A stale generation mints nothing into the view.
    assert_eq!(w.replace(1).unwrap_err().code, "delivery_stale");
    assert_eq!(w.bound().len(), 2);
    w.ops
        .acknowledge_delivery(w.op(), 2, id_of(&second))
        .unwrap();
    // An acknowledged candidate is never replaced here.
    assert_eq!(w.replace(2).unwrap_err().code, "delivery_stale");
    assert_eq!(w.bound().len(), 2);
    w.activate(&route, &proof).unwrap();
    assert_eq!(w.snapshot().record_for(w.tenant()), Some(&route));
    assert!(w.snapshot().authenticate(&second, NOW).is_ok());
}

#[test]
fn a_stale_admin_reimport_cannot_drop_the_candidate_but_may_revoke_it() {
    let w = reserved();
    let reimport = Edit::Reimport(&w.credentials, &w.tenants);
    // Before publication the same admin directory re-imports cleanly.
    w.objects.apply(NOW, &reimport, None, None).unwrap();
    let token = w.publish().unwrap();
    // The admin directory has no copy of the candidate; re-importing it
    // keeps the candidate as published, so the reservation allows it.
    w.objects.apply(NOW, &reimport, None, None).unwrap();
    assert_eq!(w.bound().len(), 1);
    assert!(w.snapshot().authenticate(&token, NOW).is_ok());
    // A revocation is a restriction: it applies, and activation then fails
    // closed until an explicit replacement.
    let (route, proof) = w.proven();
    w.ops
        .acknowledge_delivery(w.op(), 1, id_of(&token))
        .unwrap();
    w.objects
        .apply(NOW, &Edit::Revoke(id_of(&token).to_owned()), None, None)
        .unwrap();
    assert_eq!(
        w.activate(&route, &proof).unwrap_err().code,
        "credential_view_unpublished"
    );
    assert!(w.snapshot().record_for(w.tenant()).is_none());
}

#[test]
fn application_key_rotation_survives_reimport_and_cannot_replace_the_validator() {
    let w = reserved();
    let (route, proof) = w.proven();
    let validator = w.publish().unwrap();
    w.ops
        .acknowledge_delivery(w.op(), 1, id_of(&validator))
        .unwrap();
    w.objects
        .update(NOW, |s| {
            s.mark_writer_profile(w.tenant(), w.op(), authority::WriterProfile::DisposableV1)
        })
        .unwrap();
    let (first, old) = minted_with(w.tenant(), LINEAGE, &grant().operations);
    let issue = |s: &Snapshot| s.with_application_key(w.tenant(), w.op(), None, &first, NOW);
    assert!(issue(&w.snapshot()).is_err());
    w.activate(&route, &proof).unwrap();
    for invalid in [
        minted(OTHER),
        minted_with(w.tenant(), LINEAGE + 1, &grant().operations).0,
    ] {
        assert!(
            w.snapshot()
                .with_application_key(w.tenant(), w.op(), None, &invalid, NOW)
                .is_err()
        );
    }
    w.objects.update(NOW, issue).unwrap();
    let (second, new) = minted_with(w.tenant(), LINEAGE, &grant().operations);
    let rotate = |s: &Snapshot| {
        s.with_application_key(w.tenant(), w.op(), Some((1, first.id())), &second, NOW)
    };
    assert!(
        w.snapshot()
            .with_application_key(
                w.tenant(),
                w.op(),
                Some((1, id_of(&validator))),
                &second,
                NOW
            )
            .is_err()
    );
    w.objects.update(NOW, rotate).unwrap();
    assert!(w.objects.update(NOW, issue).is_err());
    assert!(w.objects.update(NOW, rotate).is_err());
    let reimport = Edit::Reimport(&w.credentials, &w.tenants);
    let current = w.objects.apply(NOW, &reimport, None, None).unwrap();
    assert_eq!(
        current.application_key(w.tenant(), w.op()),
        Some((2, second.id()))
    );
    assert!(current.authenticate(&old, NOW).is_err());
    assert!(current.authenticate(&new, NOW).is_ok());
    assert!(current.authenticate(&validator, NOW).is_ok());
    assert_eq!(w.delivery().credential_id, id_of(&validator));
    let raw = w.memory.raw(CONTROL).unwrap();
    for history in [
        vec![first.id(), SHARED_CREDENTIAL],
        vec![first.id(), id_of(&validator)],
        vec![second.id(), first.id()],
        vec![first.id(), first.id()],
    ] {
        let mut state: Value = serde_json::from_slice(&raw).unwrap();
        state["candidates"][0]["application_keys"] = serde_json::json!(history);
        w.memory
            .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
        assert_eq!(
            w.objects.read().err().unwrap().code,
            "control_state_invalid"
        );
    }
    w.memory.set_raw(CONTROL, &raw);
    w.objects
        .apply(NOW, &Edit::Revoke(second.id().into()), None, None)
        .unwrap();
    let current = w.objects.apply(NOW, &reimport, None, None).unwrap();
    assert!(current.authenticate(&new, NOW).is_err());
    assert!(current.authenticate(&validator, NOW).is_ok());
    let (third, winner) = minted_with(w.tenant(), LINEAGE, &grant().operations);
    let predecessor = (2, second.id());
    let competing = minted(w.tenant());
    let replace = |s: &Snapshot| {
        s.with_application_key(w.tenant(), w.op(), Some(predecessor), &competing, NOW)
    };
    let held = current
        .reserve(
            w.tenant(),
            &"a".repeat(32),
            Kind::SetReaders,
            &sha(b"scale"),
        )
        .unwrap();
    assert!(replace(&held).is_err());
    // Both replacements quote the revoked key. Commit the winner between
    // the other attempt's preparation and conditional write.
    let objects = w.objects.clone();
    let tenant = w.tenant().to_owned();
    let create = w.op().to_owned();
    let prior = second.id().to_owned();
    control_state::on_prepared_for_test(Some(Box::new(move || {
        objects
            .update(NOW, |s| {
                s.with_application_key(&tenant, &create, Some((2, &prior)), &third, NOW)
            })
            .unwrap();
    })));
    assert_eq!(
        w.objects.update(NOW, replace).err().unwrap().code,
        "application_key_stale"
    );
    let current = w.snapshot();
    assert_eq!(
        current.application_key(w.tenant(), w.op()),
        Some((3, id_of(&winner)))
    );
    assert!(current.authenticate(&winner, NOW).is_ok());
    assert!(current.live_credential(competing.id(), NOW).is_none());
    assert!(current.authenticate(&new, NOW).is_err());
    assert!(current.authenticate(&validator, NOW).is_ok());
    w.suspend();
    assert!(
        w.snapshot()
            .with_application_key(
                w.tenant(),
                w.op(),
                Some((3, id_of(&winner))),
                &minted(w.tenant()),
                NOW
            )
            .is_err()
    );
}

#[test]
fn an_admin_reimport_after_activation_keeps_the_issued_credential() {
    let w = reserved();
    let (route, proof) = w.proven();
    let first = w.publish().unwrap();
    let token = w.replace(1).unwrap();
    w.ops
        .acknowledge_delivery(w.op(), 2, id_of(&token))
        .unwrap();
    w.activate(&route, &proof).unwrap();
    assert!(matches!(
        w.snapshot().lifecycle(w.tenant()).unwrap().slot,
        Slot::Released { .. }
    ));
    // The admin directory never held either candidate. Once the slot is
    // released nothing else guards them, so the re-import itself keeps
    // the issued credential and the revoked one it replaced.
    let reimport = Edit::Reimport(&w.credentials, &w.tenants);
    w.objects.apply(NOW, &reimport, None, None).unwrap();
    assert_eq!(w.bound().len(), 2);
    let principal = w.snapshot().authenticate(&token, NOW).unwrap();
    assert_eq!(principal.tenant_id.as_deref(), Some(w.tenant()));
    assert_eq!(principal.lineage, LINEAGE);
    assert!(w.snapshot().authenticate(&first, NOW).is_err());
    // Published restrictions still win over the stale directory.
    w.objects
        .apply(NOW, &Edit::Revoke(id_of(&token).to_owned()), None, None)
        .unwrap();
    w.objects.apply(NOW, &reimport, None, None).unwrap();
    assert!(w.snapshot().authenticate(&token, NOW).is_err());
    assert!(w.snapshot().live_credential(id_of(&token), NOW).is_none());
    assert_eq!(w.bound().len(), 2);
    // A local copy of the ID does not replace the published entry.
    let (local, _) = credentials::tests::issued(&[(id_of(&token), Some(w.tenant()))], LINEAGE);
    w.objects
        .apply(NOW, &Edit::Reimport(&local, &w.tenants), None, None)
        .unwrap();
    let bound = w.bound();
    let kept = bound.iter().find(|e| e["id"] == id_of(&token)).unwrap();
    assert_eq!(kept["revoked_unix_ms"], NOW);
    assert!(w.snapshot().authenticate(&token, NOW).is_err());
}

#[test]
fn an_invalid_grant_issues_nothing() {
    let cases = [
        CandidateGrant {
            name: String::new(),
            ..grant()
        },
        CandidateGrant {
            name: "a".repeat(65),
            ..grant()
        },
        CandidateGrant {
            name: "bad\nname".into(),
            ..grant()
        },
        CandidateGrant {
            operations: Vec::new(),
            ..grant()
        },
        CandidateGrant {
            operations: vec!["fly".into()],
            ..grant()
        },
        CandidateGrant {
            operations: vec!["graph_read".into()],
            ..grant()
        },
        CandidateGrant {
            graphs: Some(vec!["g".into()]),
            ..grant()
        },
        CandidateGrant {
            expires_unix_ms: NOW,
            ..grant()
        },
        CandidateGrant {
            expires_unix_ms: NOW + 366 * DAY,
            ..grant()
        },
    ];
    let w = reserved();
    for case in &cases {
        let error = publish_candidate(&w.ops, &w.objects, &w.intent, case, NOW).unwrap_err();
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY, "{case:?}");
        assert!(w.ops.delivery(w.op()).unwrap().is_none());
        assert!(w.bound().is_empty());
    }
    // A graph grant with its binding is valid.
    let graphs = CandidateGrant {
        operations: vec!["graph_read".into()],
        graphs: Some(vec!["g".into()]),
        ..grant()
    };
    let minted = publish_candidate(&w.ops, &w.objects, &w.intent, &graphs, NOW).unwrap();
    assert!(w.snapshot().authenticate(minted.token(), NOW).is_ok());
}

// ------------------------------------------- publication review findings

#[test]
fn a_stale_publisher_cannot_publish_a_superseded_candidate() {
    // A publisher records its candidate and stalls before the view; a
    // replacement supersedes it (the stale one was never in the view, so
    // revoking it there changed nothing) and is published.
    let w = reserved();
    let stale = minted(w.tenant());
    w.ops.issue_candidate(w.op(), stale.id()).unwrap();
    let current = w.replace(1).unwrap();
    // Resuming, the stale publisher is refused by the view's own durable
    // generation, not by a delivery read that could be just as stale.
    assert_eq!(
        w.resume(&stale, &[]).unwrap_err().code,
        "candidate_superseded"
    );
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(stale.id(), NOW).is_none());
    assert!(snapshot.authenticate(&current, NOW).is_ok());
    assert_eq!(w.bound().len(), 1);
    // Likewise a stalled publisher of generation 2 once generation 3 is
    // published.
    let newest = w.replace(2).unwrap();
    let late = minted(w.tenant());
    assert_eq!(
        w.resume(&late, &[stale.id().to_owned()]).unwrap_err().code,
        "candidate_superseded"
    );
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(late.id(), NOW).is_none());
    assert!(snapshot.authenticate(&current, NOW).is_err());
    assert!(snapshot.authenticate(&newest, NOW).is_ok());
}

#[test]
fn a_later_publication_must_revoke_every_published_candidate() {
    let w = reserved();
    let first = w.publish().unwrap();
    // Generation 2 whose replaced list omits the published candidate (not
    // this delivery's history): refused, so two candidates are never live.
    let other = minted(w.tenant());
    assert_eq!(
        w.resume(&other, &["cccccccccccc".to_owned()])
            .unwrap_err()
            .code,
        "candidate_revocation_unconfirmed"
    );
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(other.id(), NOW).is_none());
    assert!(snapshot.authenticate(&first, NOW).is_ok());
}

#[test]
fn readback_reports_only_the_exact_published_candidate() {
    let w = reserved();
    let token = w.publish().unwrap();
    let (id, secret) = (id_of(&token), secret_of(&token));
    // The same candidate again (a retry holding it) reads back as published.
    let (exact, exact_token) = minted(w.tenant()).with_identity_for_test(id, secret);
    assert_eq!(exact_token, token);
    w.resume(&exact, &[]).unwrap();
    // The same ID with another secret, grant or lineage is not what the
    // view publishes: never reported as published, its token never usable.
    let fresh = minted_with(w.tenant(), LINEAGE, &grant().operations).1;
    let (other_secret, other_token) =
        minted(w.tenant()).with_identity_for_test(id, secret_of(&fresh));
    let (narrower, _) = minted_with(w.tenant(), LINEAGE, &["read".to_owned()])
        .0
        .with_identity_for_test(id, secret);
    let (other_lineage, _) = minted_with(w.tenant(), LINEAGE + 1, &grant().operations)
        .0
        .with_identity_for_test(id, secret);
    for colliding in [&other_secret, &narrower, &other_lineage] {
        assert!(w.resume(colliding, &[]).is_err());
    }
    let snapshot = w.snapshot();
    assert!(snapshot.authenticate(&other_token, NOW).is_err());
    assert!(snapshot.authenticate(&token, NOW).is_ok());
    let bound = w.bound();
    assert_eq!(bound.len(), 1);
    assert_eq!(
        bound[0]["operations"],
        serde_json::json!(grant().operations)
    );
    assert_eq!(bound[0]["lineage"], format!("{LINEAGE:016x}"));
    assert_eq!(bound[0]["secret_sha256"], sha(secret.as_bytes()));
}

#[test]
fn an_uncertain_delivery_write_is_reconciled_while_the_token_is_held() {
    for fault in [Fault::After, Fault::Before] {
        // The first candidate: applied or not, the exact intended record is
        // confirmed and the candidate published.
        let w = reserved();
        w.memory.fault(Op::Put, "delivery.json", fault, 0, 1);
        let token = w.publish().unwrap();
        let delivery = w.delivery();
        assert_eq!(
            (delivery.generation, delivery.credential_id.as_str()),
            (1, id_of(&token))
        );
        assert!(w.snapshot().authenticate(&token, NOW).is_ok());
        // A replacement.
        w.memory.fault(Op::Put, "delivery.json", fault, 0, 1);
        let second = w.replace(1).unwrap();
        let delivery = w.delivery();
        assert_eq!(
            (delivery.generation, delivery.credential_id.as_str()),
            (2, id_of(&second))
        );
        assert_eq!(delivery.revoked, [id_of(&token)]);
        let snapshot = w.snapshot();
        assert!(snapshot.authenticate(&token, NOW).is_err());
        assert!(snapshot.authenticate(&second, NOW).is_ok());
    }
}

#[test]
fn a_persistently_uncertain_delivery_drops_the_token_and_never_reissues_it() {
    // The record is written but its acknowledgement is lost, and every
    // re-read while reconciling fails too.
    let w = reserved();
    w.memory.fault(Op::Put, "delivery.json", Fault::After, 0, 1);
    let memory = w.memory.clone();
    w.memory.hook(Op::Put, "delivery.json", move || {
        memory.fault(Op::Get, "delivery.json", Fault::Before, 0, CAS_ATTEMPTS - 1);
    });
    assert_eq!(w.publish().unwrap_err().code, "operation_indeterminate");
    // The token is gone and nothing published it; a retry never reissues
    // or reconstructs it, only an explicit replacement issues another.
    let lost = w.delivery().credential_id;
    assert!(w.bound().is_empty());
    assert_eq!(w.publish().unwrap_err().code, "delivery_candidate_exists");
    let token = w.replace(1).unwrap();
    assert_eq!(w.delivery().revoked, [lost]);
    assert!(w.snapshot().authenticate(&token, NOW).is_ok());
}

#[test]
fn an_existing_or_stale_delivery_is_refused_before_minting() {
    // Suspension would refuse any new candidate; the delivery record is
    // checked first, before anything is minted.
    let w = reserved();
    let token = w.publish().unwrap();
    w.suspend();
    assert_eq!(w.publish().unwrap_err().code, "delivery_candidate_exists");
    assert_eq!(w.replace(2).unwrap_err().code, "delivery_stale");
    w.ops
        .acknowledge_delivery(w.op(), 1, id_of(&token))
        .unwrap();
    assert_eq!(w.replace(1).unwrap_err().code, "delivery_stale");
    let w = reserved();
    w.suspend();
    assert_eq!(w.replace(1).unwrap_err().code, "delivery_stale");
    assert!(w.ops.delivery(w.op()).unwrap().is_none());
}

#[test]
fn a_knowable_refusal_never_advances_the_delivery() {
    // The recorded candidate's ID names a credential bound to another
    // tenant (OTHER's): the view can never revoke it for this tenant, so
    // the replacement is refused before the delivery record changes.
    let w = reserved();
    w.ops.issue_candidate(w.op(), SHARED_CREDENTIAL).unwrap();
    assert_eq!(
        w.replace(1).unwrap_err().code,
        "candidate_revocation_unconfirmed"
    );
    let delivery = w.delivery();
    assert_eq!(
        (delivery.generation, delivery.credential_id.as_str()),
        (1, SHARED_CREDENTIAL)
    );
    // The expected generation's whole revoked list is checked, not just its
    // current ID.
    let w = reserved();
    w.ops.issue_candidate(w.op(), SHARED_CREDENTIAL).unwrap();
    w.ops.replace_candidate(w.op(), 1, "cccccccccccc").unwrap();
    assert_eq!(
        w.replace(2).unwrap_err().code,
        "candidate_revocation_unconfirmed"
    );
    let delivery = w.delivery();
    assert_eq!(
        (delivery.generation, delivery.credential_id.as_str()),
        (2, "cccccccccccc")
    );
    assert!(w.bound().is_empty());
    assert!(
        w.snapshot()
            .live_credential(SHARED_CREDENTIAL, NOW)
            .is_some()
    );
}

#[test]
fn a_legacy_publication_without_its_record_fails_closed() {
    let w = reserved();
    let candidate = minted(w.tenant());
    w.ops.issue_candidate(w.op(), candidate.id()).unwrap();
    w.resume(&candidate, &[]).unwrap();
    // As written before publication records existed: the candidate is in
    // the view, its record is not. It still parses.
    let mut state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
    assert_eq!(state["candidates"].as_array().map(Vec::len), Some(1));
    state.as_object_mut().unwrap().remove("candidates");
    w.memory
        .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
    assert!(w.snapshot().live_credential(candidate.id(), NOW).is_some());
    // Nothing confirms the publication, so it is never reported as one.
    assert_eq!(
        w.resume(&candidate, &[]).unwrap_err().code,
        "credential_candidate_exists"
    );
    // An explicit replacement recovers: it revokes the legacy candidate and
    // records itself.
    let token = w.replace(1).unwrap();
    let snapshot = w.snapshot();
    assert!(snapshot.live_credential(candidate.id(), NOW).is_none());
    assert!(snapshot.authenticate(&token, NOW).is_ok());
}

#[test]
fn a_legacy_publication_without_its_record_cannot_activate() {
    let w = reserved();
    let (route, proof) = w.proven();
    let candidate = minted(w.tenant());
    w.ops.issue_candidate(w.op(), candidate.id()).unwrap();
    w.resume(&candidate, &[]).unwrap();
    w.ops
        .acknowledge_delivery(w.op(), 1, candidate.id())
        .unwrap();
    let mut state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
    state.as_object_mut().unwrap().remove("candidates");
    w.memory
        .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
    // Live and bound to the tenant and seed, but no record attests that
    // this operation published it at the acknowledged generation.
    assert_eq!(
        w.snapshot().live_credential(candidate.id(), NOW),
        Some((Some(w.tenant().to_owned()), LINEAGE))
    );
    assert_eq!(
        w.activate(&route, &proof).unwrap_err().code,
        "credential_view_unpublished"
    );
    assert!(w.snapshot().record_for(w.tenant()).is_none());
    assert!(w.ops.terminal(w.op()).unwrap().is_none());
}

#[test]
fn a_publication_record_must_match_its_superseded_candidates() {
    let w = reserved();
    let first = w.publish().unwrap();
    let second = w.replace(1).unwrap();
    let raw = w.memory.raw(CONTROL).unwrap();
    let state: Value = serde_json::from_slice(&raw).unwrap();
    let record = serde_json::json!({
        "tenant": w.tenant(),
        "operation_id": w.op(),
        "generation": 2,
        "credential_id": id_of(&second),
        "superseded": [id_of(&first)],
    });
    assert_eq!(state["candidates"], serde_json::json!([record.clone()]));
    let tampered = |field: &str, value: Value| {
        let mut record = record.clone();
        record[field] = value;
        record
    };
    let cases = [
        vec![tampered("generation", 3.into())],
        vec![tampered("generation", 0.into())],
        vec![tampered("superseded", serde_json::json!([]))],
        vec![tampered("superseded", serde_json::json!([id_of(&second)]))],
        vec![tampered("credential_id", "".into())],
        vec![tampered("operation_id", "not-hex".into())],
        // A tenant with no lifecycle slot.
        vec![tampered("tenant", OTHER.into())],
        vec![tampered("extra", true.into())],
        vec![record.clone(), record.clone()],
    ];
    for case in cases {
        let mut state = state.clone();
        state["candidates"] = Value::Array(case.clone());
        w.memory
            .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
        assert_eq!(
            w.objects.read().err().unwrap().code,
            "control_state_invalid",
            "{case:?}"
        );
    }
    w.memory.set_raw(CONTROL, &raw);
    assert!(w.snapshot().authenticate(&second, NOW).is_ok());
}

// ------------------------------- cancellation revokes (review finding 2)

/// The published candidate's view entry, as stored.
fn entry_of(w: &World, id: &str) -> Value {
    w.bound()
        .into_iter()
        .find(|entry| entry["id"] == id)
        .unwrap()
}

/// A cancelled create leaves no candidate live: the cancellation request
/// revokes every candidate the operation published in the same CAS, and
/// nothing can publish one afterwards, so the slot is never released
/// with a live candidate.
#[test]
fn cancelling_revokes_the_published_candidates_in_the_same_cas() {
    let w = reserved();
    let first = w.publish().unwrap();
    let second = w.replace(1).unwrap();
    assert!(w.snapshot().authenticate(&second, NOW).is_ok());
    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
    let snapshot = w.snapshot();
    assert!(matches!(
        holds(&snapshot, &w.intent),
        Some(Slot::Reserved {
            cancellation_requested: true,
            ..
        })
    ));
    for token in [&first, &second] {
        assert!(snapshot.live_credential(id_of(token), NOW).is_none());
        assert!(snapshot.authenticate(token, NOW).is_err());
    }
    // A retried request and the release keep them revoked.
    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
    w.ops.release(&w.objects, &w.intent, NOW).unwrap();
    let snapshot = w.snapshot();
    assert!(matches!(
        snapshot.lifecycle(w.tenant()).map(|entry| &entry.slot),
        Some(Slot::Released { .. })
    ));
    assert_eq!(w.bound().len(), 2);
    for token in [&first, &second] {
        assert!(!entry_of(&w, id_of(token))["revoked_unix_ms"].is_null());
        assert!(snapshot.authenticate(token, NOW).is_err());
    }
    // Only this operation's candidates: another tenant's credential stays.
    assert!(snapshot.live_credential(SHARED_CREDENTIAL, NOW).is_some());
}

/// Cancellation revokes a candidate even when it has already expired:
/// expiry is clock-relative, so a regressed clock (or a stale view read at
/// an earlier time) would otherwise make an expired-but-unrevoked
/// candidate usable again. Unrelated credentials are untouched.
#[test]
fn cancelling_permanently_revokes_an_expired_candidate() {
    let w = reserved();
    let first = w.publish().unwrap();
    let second = w.replace(1).unwrap();
    let shared = |w: &World| {
        let state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
        state["credentials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == SHARED_CREDENTIAL)
            .cloned()
            .unwrap()
    };
    let shared_before = shared(&w);
    // Both candidates expire at `NOW + 30 * DAY`; cancel after that. The
    // replacement already revoked `first`; `second` is merely expired.
    let later = NOW + 31 * DAY;
    assert_eq!(entry_of(&w, id_of(&first))["revoked_unix_ms"], NOW);
    assert!(entry_of(&w, id_of(&second))["revoked_unix_ms"].is_null());
    assert!(w.snapshot().authenticate(&second, later).is_err());
    assert!(w.snapshot().authenticate(&second, NOW).is_ok());
    request_cancel(&w.ops, &w.objects, &w.intent, later).unwrap();
    let revoked = |w: &World| {
        [&first, &second].map(|token| entry_of(w, id_of(token))["revoked_unix_ms"].clone())
    };
    assert_eq!(revoked(&w), [Value::from(NOW), Value::from(later)]);
    // The clock regresses to before expiry: they stay unusable.
    let snapshot = w.snapshot();
    for token in [&first, &second] {
        assert!(snapshot.live_credential(id_of(token), NOW).is_none());
        assert!(snapshot.authenticate(token, NOW).is_err());
    }
    // The release keeps each first revocation time.
    w.ops.release(&w.objects, &w.intent, later + DAY).unwrap();
    let snapshot = w.snapshot();
    assert!(matches!(
        snapshot.lifecycle(w.tenant()).map(|entry| &entry.slot),
        Some(Slot::Released { .. })
    ));
    assert_eq!(revoked(&w), [Value::from(NOW), Value::from(later)]);
    for token in [&first, &second] {
        assert!(snapshot.authenticate(token, NOW).is_err());
    }
    assert_eq!(shared(&w), shared_before);
    assert!(snapshot.live_credential(SHARED_CREDENTIAL, NOW).is_some());
}

/// The release CAS revokes an expired candidate a stale cancellation left
/// unrevoked, and skips one the view no longer holds.
#[test]
fn releasing_revokes_an_expired_candidate_and_skips_an_absent_one() {
    let w = reserved();
    let first = w.publish().unwrap();
    let second = w.replace(1).unwrap();
    let later = NOW + 31 * DAY;
    request_cancel(&w.ops, &w.objects, &w.intent, later).unwrap();
    // A view written before cancellation revoked: `second` unrevoked and
    // expired, `first` (already revoked by the replacement) removed.
    let mut state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
    let entries = state["credentials"].as_array_mut().unwrap();
    entries.retain(|entry| entry["id"] != id_of(&first));
    for entry in entries.iter_mut() {
        if entry["id"] == id_of(&second) {
            entry["revoked_unix_ms"] = Value::Null;
        }
    }
    w.memory
        .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
    assert!(w.snapshot().authenticate(&second, NOW).is_ok());
    w.ops.release(&w.objects, &w.intent, later).unwrap();
    let snapshot = w.snapshot();
    assert!(matches!(
        snapshot.lifecycle(w.tenant()).map(|entry| &entry.slot),
        Some(Slot::Released { .. })
    ));
    assert_eq!(w.bound().len(), 1);
    assert_eq!(entry_of(&w, id_of(&second))["revoked_unix_ms"], later);
    assert!(snapshot.authenticate(&second, NOW).is_err());
    assert!(snapshot.live_credential(SHARED_CREDENTIAL, NOW).is_some());
}

/// Concurrent issue and cancel: a publisher that recorded its candidate
/// and stalled before the view loses to a cancellation published first,
/// so its token is never usable; a replacement mints nothing.
#[test]
fn a_stalled_issue_cannot_publish_after_a_cancellation() {
    let w = reserved();
    let stalled = minted(w.tenant());
    w.ops.issue_candidate(w.op(), stalled.id()).unwrap();
    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
    assert_eq!(
        w.resume(&stalled, &[]).unwrap_err().code,
        "lifecycle_transition_unavailable"
    );
    assert_eq!(
        w.replace(1).unwrap_err().code,
        "operation_not_provisionable"
    );
    assert!(w.bound().is_empty());
    w.ops.release(&w.objects, &w.intent, NOW).unwrap();
    assert!(w.bound().is_empty());
    assert_eq!(w.delivery().generation, 1);
}

/// The release CAS revokes too: a control state that requested the
/// cancellation while a candidate stayed live (as written before
/// cancellation revoked) is never released with it live.
#[test]
fn releasing_a_cancelled_create_revokes_a_candidate_still_live() {
    let w = reserved();
    let token = w.publish().unwrap();
    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
    let mut state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
    for entry in state["credentials"].as_array_mut().unwrap() {
        if entry["id"] == id_of(&token) {
            entry["revoked_unix_ms"] = Value::Null;
        }
    }
    w.memory
        .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
    assert!(w.snapshot().authenticate(&token, NOW).is_ok());
    w.ops.release(&w.objects, &w.intent, NOW).unwrap();
    let snapshot = w.snapshot();
    assert!(matches!(
        snapshot.lifecycle(w.tenant()).map(|entry| &entry.slot),
        Some(Slot::Released { .. })
    ));
    assert!(snapshot.authenticate(&token, NOW).is_err());
    assert!(snapshot.live_credential(id_of(&token), NOW).is_none());
}
