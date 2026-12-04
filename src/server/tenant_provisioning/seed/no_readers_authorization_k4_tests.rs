use super::*;
use crate::server::{
    control_state,
    failover::operations::phase_two::lifecycle::suffix::{
        contract::{ReceiptRef, StartupBinding},
        qualification::{ArtifactRef, TaggedDigest},
    },
    tenant_provisioning::{
        no_reader_sources::{C4Stage, SuffixLiveStage, VerifiedCampaignC4},
        no_readers_seam::{NoReadersAuthorizer, VerifiedNoReaders},
        trusted_invocation::{AbsentPlanInputs, AbsentRoster},
    },
};
use closure::ClosureError;
use std::sync::{Arc, Mutex};

struct Inputs {
    configuration: String,
    route: Mutex<closure::Route>,
    target: control_state::Route,
}

impl AbsentPlanInputs for Inputs {
    fn roster(&self) -> std::result::Result<AbsentRoster, ClosureError> {
        AbsentRoster::new(self.configuration.clone(), "d".repeat(64))
    }

    fn target_route(
        &self,
        _: &StartupBinding,
    ) -> std::result::Result<control_state::Route, ClosureError> {
        Ok(self.target.clone())
    }

    fn control_generation(&self) -> std::result::Result<u64, ClosureError> {
        Ok(self.route.lock().unwrap().generation - 1)
    }

    fn live_route(&self) -> std::result::Result<closure::Route, ClosureError> {
        Ok(self.route.lock().unwrap().clone())
    }
}

struct RealAuthorizer {
    sets: cloud::Sets,
    expected: closure::ObjectRef,
    plans: Mutex<Vec<Vec<u8>>>,
    errors: Mutex<Vec<AuthorizationError>>,
}

impl NoReadersAuthorizer for RealAuthorizer {
    fn authorize(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &closure::Plan,
    ) -> std::result::Result<VerifiedNoReaders, ClosureError> {
        let origin = ResolvedSeedOrigin::for_test(Origin {
            sets: &self.sets,
            tenant: TENANT,
            installation: "installation",
            scope: "scope",
            lineage: &verified.target().lineage,
            target_bytes: TARGET,
        });
        let retained = read(self.sets.coordination().0.as_ref(), &self.expected.name)
            .unwrap()
            .unwrap();
        assert_eq!(bytes, retained.bytes);
        let proof = verify_no_readers_authorization(
            &origin,
            RetainedAuthorization {
                name: &retained.reference.name,
                bytes,
                etag: &retained.reference.etag,
                expected: &self.expected,
            },
            verified,
            plan,
        )
        .map_err(|error| {
            self.errors.lock().unwrap().push(error);
            ClosureError::Invalid("WP-B1 refused")
        })?;
        self.plans
            .lock()
            .unwrap()
            .push(serde_json::to_vec(plan).unwrap());
        let artifact = ArtifactRef {
            name: self.expected.name.clone(),
            raw_sha256: self.expected.sha256.clone(),
            byte_length: bytes.len() as u64,
            media_type: "application/json".into(),
            retention_revision: self.expected.etag.clone(),
        };
        let digest = TaggedDigest {
            algorithm: "sha256".into(),
            domain: "test-only-c4".into(),
            value: "c".repeat(64),
        };
        let c4 = VerifiedCampaignC4::for_test(
            digest.clone(),
            digest.clone(),
            digest,
            artifact.clone(),
            C4Stage::SuffixLive(Box::new(SuffixLiveStage {
                operation_id: plan.binding.operation.clone(),
                attempt_id: "k4-test".into(),
                fence: 1,
                reservation: artifact.clone(),
                custody_before: artifact.clone(),
                custody_after: artifact.clone(),
                route_history: artifact,
            })),
        );
        Ok(VerifiedNoReaders::for_test(
            proof.reference().clone(),
            proof.configuration_sha256().into(),
            c4,
        ))
    }
}

#[test]
fn k4_real_wp_b1_accepts_production_begin_finish_and_rejects_k3_inventory() {
    let env = Env::new();
    run(&env).unwrap();
    let verified = successor(&env);
    let proof = load(&env).unwrap();
    let mut plan = absent_plan(&verified, &proof);
    let authentic = verified.binding();
    let reference = |o: &crate::server::reader_apply::enrollment::ObjectBinding| ReceiptRef {
        locator: o.name.clone(),
        digest: o.sha256.clone(),
        revision: o.etag.clone(),
    };
    let startup = StartupBinding {
        claim: reference(&authentic.claim),
        epoch: authentic.epoch,
        writer: authentic.writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        first_head: Some(reference(&authentic.first_head)),
    };
    let mut target = control_state::Route::dedicated_for_test(&"c".repeat(32), startup.epoch);
    target.writer = format!("https://{}.internal", startup.writer);
    target.reader = None;
    plan.route.sha256 = control_state::route_digest(&target);
    let inputs = Arc::new(Inputs {
        configuration: proof.configuration_sha256().into(),
        route: Mutex::new(plan.route.clone()),
        target,
    });
    let authorizer = Arc::new(RealAuthorizer {
        sets: env.input().sets.clone(),
        expected: proof.reference().clone(),
        plans: Mutex::new(vec![]),
        errors: Mutex::new(vec![]),
    });
    let backend =
        closure::production::Backend::verified(env.input().sets, &verified, &plan.binding)
            .unwrap()
            .with_no_readers(authorizer.clone())
            .with_absent(inputs)
            .with_startup(startup);
    let owner = closure::Owner {
        owner_digest: "a".repeat(64),
        fence: 1,
    };
    backend.take_over(&owner).unwrap();
    let held = closure::begin(
        &backend,
        &backend,
        env.input().sets,
        &verified,
        &plan.binding,
        &owner,
    )
    .unwrap_or_else(|error| {
        panic!(
            "production begin must reach Prepared: {error:?}; WP-B1: {:?}",
            authorizer.errors.lock().unwrap()
        )
    });
    let resolved = held
        .finish(&backend, &backend, env.input().sets, &verified)
        .unwrap();
    assert!(matches!(
        resolved.kind(),
        closure::ClosureKind::NoReadersRequired(_)
    ));
    assert!(authorizer.errors.lock().unwrap().is_empty());
    let plans = authorizer.plans.lock().unwrap();
    assert!(plans.len() > 1, "WP-B1 must verify every entry");
    assert!(plans.windows(2).all(|pair| pair[0] == pair[1]));
    assert_eq!(plans[0], serde_json::to_vec(&plan).unwrap());
    drop(plans);

    let head = env.input().authority.read().unwrap().record.head.unwrap();
    let object = closure::ObjectRef {
        name: format!("seed/sets/{}/manifest.json", head.set_id),
        sha256: head.manifest_sha256.clone(),
        etag: "test".into(),
    };
    let old_closure = closure::ReferenceClosure {
        head,
        manifest: object,
        segments: vec![],
        index: None,
    };
    let retained = read(env.meta.as_ref(), &proof.reference().name)
        .unwrap()
        .unwrap();
    for current in [true, false] {
        let mut old = plan.clone();
        if current {
            old.inventory.current.push(old_closure.clone());
        } else {
            old.inventory.replacement.push(old_closure.clone());
        }
        assert!(
            authorizer
                .authorize(&retained.bytes, &verified, &old)
                .is_err()
        );
        assert_eq!(
            authorizer.errors.lock().unwrap().last(),
            Some(&refused(Code::Configuration))
        );
    }
}
