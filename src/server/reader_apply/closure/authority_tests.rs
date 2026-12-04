use super::*;
use std::cell::RefCell;

// Exact fixture bytes captured before changing Binding or the receipt schema.
macro_rules! v1_golden {
    ($phase:literal, $tail:literal) => {
        concat!(
            r#"{"schema":"vlite.reader-reference-closure/1","phase":""#,
            $phase,
            r#"","plan":{"binding":{"operation":"lifecycle-operation","lifecycle_generation":7,"epoch":2,"writer":"e074fb9a8e90772613d5f101c48125d9","nonce":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","binding_generation":0,"enrollment":{"name":"ops/reader-materializations/tenant/app/g8/enrollment.json","sha256":"c935fdcf36b8528a36be1c5e06273fd9168b73d16674700464a43eadf52519e7","etag":"enrollment-etag"}},"inventory":{"revision":"closed-inventory-9","configuration_sha256":"ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff","desired":1,"old":[{"id":"old","slot":{"volume":"volume-lifetime","ancestors":["root","old-slot"]},"head":{"epoch":1,"set_id":"20261203T062559Z-43ef9a15e42b9db9","manifest_sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"}}],"successors":[{"id":"new","slot":{"volume":"volume-lifetime","ancestors":["root","new-slot"]},"head":{"epoch":2,"set_id":"19700101T000002Z-65682feb75cb6a77","manifest_sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"}}],"current":[{"head":{"epoch":1,"set_id":"20261203T062559Z-43ef9a15e42b9db9","manifest_sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"},"manifest":{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/manifest","sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/manifest"},"segments":[{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/database","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/database"},{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/segment","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/segment"}],"index":null}],"replacement":[{"head":{"epoch":2,"set_id":"19700101T000002Z-65682feb75cb6a77","manifest_sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"},"manifest":{"name":"sets/19700101T000002Z-65682feb75cb6a77/manifest","sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/manifest"},"segments":[{"name":"sets/19700101T000002Z-65682feb75cb6a77/database","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/database"},{"name":"sets/19700101T000002Z-65682feb75cb6a77/segment","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/segment"}],"index":null}],"inflight":[{"id":"response-1","reader":"old","head":{"epoch":1,"set_id":"20261203T062559Z-43ef9a15e42b9db9","manifest_sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"}},{"id":"selection-2","reader":"old","head":{"epoch":1,"set_id":"20261203T062559Z-43ef9a15e42b9db9","manifest_sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"}}],"restores":[],"writer_roots":[{"volume":"volume-lifetime","ancestors":["root","writer-image"]}]},"route":{"generation":8,"sha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","readers":["new"],"binding_generation":0}},"pins":[{"object":{"name":"vlite/prod/reader-pins/20261203T062559Z-43ef9a15e42b9db9/pin-old.json","sha256":"80fadf85f734f6277ce9cd459ca80558df749ee8962d8a5f49c244c3ab414033","etag":"pin-etag"},"set_id":"20261203T062559Z-43ef9a15e42b9db9","pin":{"id":"pin-old","reason":"reader:old","created_unix_ms":10,"kind":"operation"}}],"old_holds":[{"id":"2739fbc75fac64551cbac747742e170094ad129063eeba4da914536c6cc0c85d","reason":"lifecycle:lifecycle-operation","closure":{"head":{"epoch":1,"set_id":"20261203T062559Z-43ef9a15e42b9db9","manifest_sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"},"manifest":{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/manifest","sha256":"055a4968396df361f6fa7260644cab0d399b02cb22202ed7edccba7700625f37","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/manifest"},"segments":[{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/database","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/database"},{"name":"sets/20261203T062559Z-43ef9a15e42b9db9/segment","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","etag":"etag-sets/20261203T062559Z-43ef9a15e42b9db9/segment"}],"index":null}}],"replacement_holds":[{"id":"bef7626a1a25fb1330c3149c9fb76297a849fe002719b8cd7f8c78ae4edbc2a8","reason":"lifecycle:lifecycle-operation","closure":{"head":{"epoch":2,"set_id":"19700101T000002Z-65682feb75cb6a77","manifest_sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"},"manifest":{"name":"sets/19700101T000002Z-65682feb75cb6a77/manifest","sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/manifest"},"segments":[{"name":"sets/19700101T000002Z-65682feb75cb6a77/database","sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/database"},{"name":"sets/19700101T000002Z-65682feb75cb6a77/segment","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","etag":"etag-sets/19700101T000002Z-65682feb75cb6a77/segment"}],"index":null}}],"serving":"#,
            $tail
        )
    };
}

const V1_PREPARED: &str = v1_golden!(
    "Prepared",
    r#"[],"drain":{"inventory_revision":"closed-inventory-9","settled":[],"outstanding":["response-1","selection-2"]},"kind":"Handoff"}"#
);
const V1_CLOSED: &str = v1_golden!(
    "Closed",
    r#"[{"reader":"new","epoch":2,"writer":"e074fb9a8e90772613d5f101c48125d9","nonce":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","binding_generation":0,"head":{"epoch":2,"set_id":"19700101T000002Z-65682feb75cb6a77","manifest_sha256":"84bb8c0c4dc584d5d2154dbc4544742f676e4d985630c97f2c87af386d7509bd","index_sha256":null,"sequence":4,"chain_sha256":"0c7e431ed54ecd74e0c76701992fa099b513c92052f6e499d65e4fee855133ad"}}],"drain":{"inventory_revision":"closed-inventory-9","settled":["response-1","selection-2"],"outstanding":[]},"kind":"Handoff"}"#
);

const V2_PREPARED: &str = r#"{"schema":"vlite.reader-reference-closure/2","phase":"Prepared","plan":{"binding":{"operation":"seed","lifecycle_generation":1,"epoch":2,"writer":"writer","nonce":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","binding_generation":0,"authority":{"no_readers_authorization":{"name":"seed/no-readers-authorization.json","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","etag":"seed-etag"}}},"inventory":{"revision":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","configuration_sha256":"ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff","desired":0,"old":[],"successors":[],"current":[],"replacement":[],"inflight":[],"restores":[],"writer_roots":[]},"route":{"generation":1,"sha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","readers":[],"binding_generation":0}},"pins":[],"old_holds":[],"replacement_holds":[],"serving":[],"drain":{"inventory_revision":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","settled":[],"outstanding":[]},"kind":{"NoReadersRequired":{"configuration_sha256":"ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff","inventory_revision":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}}"#;

#[test]
fn v1_prepared_and_closed_goldens_preserve_exact_bytes_and_digests() {
    for (bytes, digest, closed) in [
        (
            V1_PREPARED,
            "6c3fe7c4af7038da66c7e82f270b2c922674037b7080c5ccd920c7aae42644e9",
            false,
        ),
        (
            V1_CLOSED,
            "1918ad144c79d01bd8d2a5be6cfaf47fb4cdb590657dd17f88cbc6ad2d5d7fda",
            true,
        ),
    ] {
        let receipt = if closed {
            ReaderReferenceClosureReceipt::decode(bytes.as_bytes())
        } else {
            ReaderReferenceClosureReceipt::decode_checkpoint(bytes.as_bytes())
        }
        .unwrap();
        assert_eq!(encode(&receipt).unwrap(), bytes.as_bytes());
        assert_eq!(cloud::sha_hex(bytes.as_bytes()), digest);
    }
}

#[test]
fn v2_golden_roundtrips() {
    let receipt = ReaderReferenceClosureReceipt::decode_checkpoint(V2_PREPARED.as_bytes()).unwrap();
    assert_eq!(encode(&receipt).unwrap(), V2_PREPARED.as_bytes());
    assert_eq!(
        cloud::sha_hex(V2_PREPARED.as_bytes()),
        "f907eeb9ae6ee2b26ba97d8515d07fff135d3e46a314e7c5017f5c1fbdb366c6"
    );
    assert!(matches!(
        receipt.plan.binding.authority,
        Authority::NoReadersAuthorization(_)
    ));
}

#[test]
fn live_v1_resolved_digest_matches_the_legacy_wire() {
    #[derive(Serialize)]
    struct LegacyBinding<'a> {
        operation: &'a str,
        lifecycle_generation: u64,
        epoch: u64,
        writer: &'a str,
        nonce: &'a str,
        binding_generation: u64,
        enrollment: &'a ObjectRef,
    }
    #[derive(Serialize)]
    struct LegacyPlan<'a> {
        binding: LegacyBinding<'a>,
        inventory: &'a Inventory,
        route: &'a Route,
    }
    #[derive(Serialize)]
    struct LegacyReceipt<'a> {
        schema: &'a str,
        phase: &'a Phase,
        plan: LegacyPlan<'a>,
        pins: &'a [RawPin],
        old_holds: &'a [HeldReference],
        replacement_holds: &'a [HeldReference],
        serving: &'a [Serving],
        drain: &'a DrainProof,
        kind: &'a ClosureKind,
    }

    let (env, verified, fake) = tests::fixture();
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let held = begin(&fake, &fake, &env.sets, &verified, &binding, &owner).unwrap();
    let resolved = held.finish(&fake, &fake, &env.sets, &verified).unwrap();
    let bytes = fake.read_journal(resolved.digest()).unwrap();
    let receipt = ReaderReferenceClosureReceipt::decode(&bytes).unwrap();
    assert_eq!(receipt.schema, "vlite.reader-reference-closure/1");
    let Authority::ReaderEnrollment(object) = &binding.authority else {
        panic!("not enrollment")
    };
    let legacy = LegacyBinding {
        operation: &binding.operation,
        lifecycle_generation: binding.lifecycle_generation,
        epoch: binding.epoch,
        writer: &binding.writer,
        nonce: &binding.nonce,
        binding_generation: binding.binding_generation,
        enrollment: object,
    };
    assert_eq!(encode(&binding).unwrap(), encode(&legacy).unwrap());
    let legacy_receipt = LegacyReceipt {
        schema: "vlite.reader-reference-closure/1",
        phase: &receipt.phase,
        plan: LegacyPlan {
            binding: legacy,
            inventory: &receipt.plan.inventory,
            route: &receipt.plan.route,
        },
        pins: &receipt.pins,
        old_holds: &receipt.old_holds,
        replacement_holds: &receipt.replacement_holds,
        serving: &receipt.serving,
        drain: &receipt.drain,
        kind: &receipt.kind,
    };
    let legacy_bytes = encode(&legacy_receipt).unwrap();
    assert_eq!(bytes, legacy_bytes);
    assert_eq!(resolved.digest(), cloud::sha_hex(&legacy_bytes));
}

fn refuse_wire(change: impl Fn(&mut serde_json::Value)) {
    for (golden, closed) in [
        (V1_PREPARED, false),
        (V1_CLOSED, true),
        (V2_PREPARED, false),
    ] {
        let mut value: serde_json::Value = serde_json::from_str(golden).unwrap();
        change(&mut value);
        let bytes = serde_json::to_vec(&value).unwrap();
        let result = if closed {
            ReaderReferenceClosureReceipt::decode(&bytes)
        } else {
            ReaderReferenceClosureReceipt::decode_checkpoint(&bytes)
        };
        assert!(matches!(result, Err(ClosureError::Invalid(_))));
    }
}

fn wire_object(binding: &serde_json::Value) -> serde_json::Value {
    binding
        .get("enrollment")
        .cloned()
        .unwrap_or_else(|| binding["authority"]["no_readers_authorization"].clone())
}

macro_rules! strict_case {
    ($name:ident, $change:expr) => {
        #[test]
        fn $name() {
            refuse_wire($change);
        }
    };
}

strict_case!(both_authority_fields_refuse, |v| {
    let b = &mut v["plan"]["binding"];
    let object = wire_object(b);
    b["enrollment"] = object.clone();
    b["authority"] = serde_json::json!({"no_readers_authorization": object});
});
strict_case!(neither_authority_field_refuses, |v| {
    let b = v["plan"]["binding"].as_object_mut().unwrap();
    b.remove("enrollment");
    b.remove("authority");
});
strict_case!(reader_enrollment_authority_tag_refuses, |v| {
    let b = &mut v["plan"]["binding"];
    let object = wire_object(b);
    b.as_object_mut().unwrap().remove("enrollment");
    b["authority"] = serde_json::json!({"reader_enrollment": object});
});
strict_case!(unknown_authority_tag_refuses, |v| {
    let b = &mut v["plan"]["binding"];
    let object = wire_object(b);
    b.as_object_mut().unwrap().remove("enrollment");
    b["authority"] = serde_json::json!({"unknown": object});
});
strict_case!(two_authority_tags_refuse, |v| {
    let b = &mut v["plan"]["binding"];
    let object = wire_object(b);
    b.as_object_mut().unwrap().remove("enrollment");
    b["authority"] = serde_json::json!({"no_readers_authorization": object, "unknown": object});
});
strict_case!(extra_binding_field_refuses, |v| {
    v["plan"]["binding"]["extra"] = true.into();
});
strict_case!(unknown_schema_refuses, |v| {
    v["schema"] = "vlite.reader-reference-closure/3".into();
});
strict_case!(mismatched_schema_authority_refuses, |v| {
    v["schema"] = if v["plan"]["binding"].get("enrollment").is_some() {
        "vlite.reader-reference-closure/2"
    } else {
        "vlite.reader-reference-closure/1"
    }
    .into();
});
strict_case!(null_authority_refuses, |v| {
    let b = v["plan"]["binding"].as_object_mut().unwrap();
    b.remove("enrollment");
    b.insert("authority".into(), serde_json::Value::Null);
});
strict_case!(null_enrollment_refuses, |v| {
    let b = v["plan"]["binding"].as_object_mut().unwrap();
    b.remove("authority");
    b.insert("enrollment".into(), serde_json::Value::Null);
});
strict_case!(extra_authority_object_field_refuses, |v| {
    let b = &mut v["plan"]["binding"];
    let mut object = wire_object(b);
    object["extra"] = true.into();
    b.as_object_mut().unwrap().remove("enrollment");
    b["authority"] = serde_json::json!({"no_readers_authorization": object});
});

#[test]
fn schema_v1_with_absent_refuses_in_both_decoders() {
    for phase in ["Prepared", "Drained", "Closed"] {
        let mut value: serde_json::Value = serde_json::from_str(V2_PREPARED).unwrap();
        value["schema"] = SCHEMA.into();
        value["phase"] = phase.into();
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            ReaderReferenceClosureReceipt::decode(&bytes),
            Err(ClosureError::Invalid(_))
        ));
        assert!(matches!(
            ReaderReferenceClosureReceipt::decode_checkpoint(&bytes),
            Err(ClosureError::Invalid(_))
        ));
    }
}

#[test]
fn schema_v2_with_reader_refuses_in_both_decoders() {
    for golden in [V1_PREPARED, V1_CLOSED] {
        let mut value: serde_json::Value = serde_json::from_str(golden).unwrap();
        value["schema"] = ABSENT_SCHEMA.into();
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            ReaderReferenceClosureReceipt::decode(&bytes),
            Err(ClosureError::Invalid(_))
        ));
        assert!(matches!(
            ReaderReferenceClosureReceipt::decode_checkpoint(&bytes),
            Err(ClosureError::Invalid(_))
        ));
    }
}

#[test]
fn duplicate_binding_fields_and_authority_tags_refuse() {
    for (before, after) in [
        (
            "\"operation\":\"seed\"",
            "\"operation\":\"seed\",\"operation\":\"seed\"",
        ),
        ("\"authority\":{", "\"authority\":{},\"authority\":{"),
        (
            "\"no_readers_authorization\":{",
            "\"no_readers_authorization\":{},\"no_readers_authorization\":{",
        ),
    ] {
        let bytes = V2_PREPARED.replacen(before, after, 1);
        assert!(matches!(
            ReaderReferenceClosureReceipt::decode_checkpoint(bytes.as_bytes()),
            Err(ClosureError::Invalid(_))
        ));
    }
}

struct AbsentPort {
    inner: tests::Fake,
    bytes: RefCell<Vec<u8>>,
    etag: RefCell<String>,
    authorization: RefCell<Result<(String, String)>>,
    calls: RefCell<Vec<&'static str>>,
}

impl ClosurePort for AbsentPort {
    fn plan(&self) -> Result<Plan> {
        self.inner.plan()
    }
    fn enrollment(&self, _: &str) -> Result<(Vec<u8>, String)> {
        self.calls.borrow_mut().push("enrollment");
        Err(ClosureError::Invalid("K2b on ABSENT"))
    }
    fn no_readers_authorization(&self, name: &str) -> Result<(Vec<u8>, String)> {
        self.calls.borrow_mut().push("authorization");
        let Authority::NoReadersAuthorization(object) = &self.inner.plan.borrow().binding.authority
        else {
            panic!("not ABSENT")
        };
        assert_eq!(name, object.name);
        Ok((self.bytes.borrow().clone(), self.etag.borrow().clone()))
    }
    fn verify_no_readers_authorization(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<AuthorizedAbsent> {
        self.calls.borrow_mut().push("verify");
        assert_eq!(bytes, self.bytes.borrow().as_slice());
        assert_eq!(plan, &*self.inner.plan.borrow());
        assert_eq!(verified.target().epoch, plan.binding.epoch);
        let (target_sha256, configuration_sha256) = self.authorization.borrow().clone()?;
        Ok(AuthorizedAbsent {
            target_sha256,
            configuration_sha256,
        })
    }
    fn pin_names(&self) -> Result<Vec<String>> {
        self.inner.pin_names()
    }
    fn pin_object(&self, name: &str) -> Result<(Vec<u8>, String)> {
        self.inner.pin_object(name)
    }
    fn closure(&self, head: &HeadRef) -> Result<ReferenceClosure> {
        self.inner.closure(head)
    }
    fn hold(&self, id: &str, closure: &ReferenceClosure, reason: &str) -> Result<HeldReference> {
        self.inner.hold(id, closure, reason)
    }
    fn held(&self, id: &str) -> Result<Option<HeldReference>> {
        self.inner.held(id)
    }
    fn release(&self, held: &HeldReference, binding: &Binding, owner: &Owner) -> Result<()> {
        self.inner.release(held, binding, owner)
    }
    fn serving(&self, reader: &str) -> Result<Serving> {
        self.inner.serving(reader)
    }
    fn route(&self) -> Result<Route> {
        self.inner.route()
    }
    fn drain(&self) -> Result<DrainProof> {
        self.inner.drain()
    }
    fn read_drain(&self) -> Result<DrainProof> {
        self.inner.read_drain()
    }
    fn journal(&self, digest: &str, bytes: &[u8]) -> Result<()> {
        self.inner.journal(digest, bytes)
    }
    fn read_journal(&self, digest: &str) -> Result<Vec<u8>> {
        self.inner.read_journal(digest)
    }
}

fn absent_fixture() -> (
    crate::server::cloud_recovery::tests::Env,
    VerifiedEnrollment,
    AbsentPort,
) {
    let (env, verified, inner) = tests::fixture();
    let bytes = b"retained seed ABSENT authorization".to_vec();
    {
        let mut plan = inner.plan.borrow_mut();
        plan.binding.authority = Authority::NoReadersAuthorization(ObjectRef {
            name: "seed/no-readers-authorization.json".into(),
            sha256: cloud::sha_hex(&bytes),
            etag: "seed-etag".into(),
        });
        plan.inventory.revision = "b".repeat(64);
        plan.inventory.desired = 0;
        plan.inventory.old.clear();
        plan.inventory.successors.clear();
        plan.inventory.current.clear();
        plan.inventory.replacement.clear();
        plan.inventory.inflight.clear();
        plan.route.readers.clear();
    }
    inner.pins.borrow_mut().clear();
    *inner.route.borrow_mut() = inner.plan.borrow().route.clone();
    *inner.drain.borrow_mut() = DrainProof {
        inventory_revision: inner.plan.borrow().inventory.revision.clone(),
        settled: vec![],
        outstanding: vec![],
    };
    let authorization = Ok((
        verified.binding().target_sha256.clone(),
        inner.plan.borrow().inventory.configuration_sha256.clone(),
    ));
    (
        env,
        verified,
        AbsentPort {
            inner,
            bytes: RefCell::new(bytes),
            etag: RefCell::new("seed-etag".into()),
            authorization: RefCell::new(authorization),
            calls: RefCell::new(vec![]),
        },
    )
}

fn start(
    port: &AbsentPort,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
) -> Result<ParentHeld> {
    let binding = port.inner.plan.borrow().binding.clone();
    let owner = port.inner.owner.borrow().clone();
    begin(port, &port.inner, sets, verified, &binding, &owner)
}

fn assert_start_error(
    port: &AbsentPort,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    error: ClosureError,
) {
    assert!(matches!(start(port, sets, verified), Err(actual) if actual == error));
    assert!(port.inner.held.borrow().is_empty());
}

#[test]
fn absent_closes_resolves_and_restarts_without_holds_or_k2b() {
    let (env, verified, port) = absent_fixture();
    let binding = port.inner.plan.borrow().binding.clone();
    let owner = port.inner.owner.borrow().clone();
    let held = start(&port, &env.sets, &verified).unwrap();
    let prepared = held.checkpoint().to_owned();
    let bytes = port.read_journal(&prepared).unwrap();
    let receipt = ReaderReferenceClosureReceipt::decode_checkpoint(&bytes).unwrap();
    assert_eq!(receipt.schema, ABSENT_SCHEMA);
    assert!(matches!(receipt.kind, ClosureKind::NoReadersRequired(_)));
    assert!(receipt.old_holds.is_empty());
    assert!(receipt.replacement_holds.is_empty());
    let holds = port.inner.held.borrow().clone();
    drop(held);
    let Resumed::Prepared(held) =
        resume(&port, &port.inner, &env.sets, &verified, &binding, &owner).unwrap()
    else {
        panic!("not Prepared")
    };
    assert_eq!(*port.inner.held.borrow(), holds);
    assert_eq!(held.checkpoint(), prepared);
    let resolved = held
        .finish(&port, &port.inner, &env.sets, &verified)
        .unwrap();
    assert!(matches!(resolved.kind(), ClosureKind::NoReadersRequired(_)));
    assert_eq!(resolved.prepared_checkpoint(), prepared);
    reresolve(
        &port,
        &port.inner,
        &env.sets,
        &verified,
        &binding,
        &owner,
        resolved.digest(),
    )
    .unwrap();
    assert!(matches!(
        resume(&port, &port.inner, &env.sets, &verified, &binding, &owner).unwrap(),
        Resumed::Closed(_)
    ));
    port.inner.owner.borrow_mut().fence += 1;
    port.inner.owner.borrow_mut().owner_digest = "c".repeat(64);
    let owner = port.inner.owner.borrow().clone();
    assert!(matches!(
        resume(&port, &port.inner, &env.sets, &verified, &binding, &owner).unwrap(),
        Resumed::Closed(_)
    ));
    let calls = port.calls.borrow();
    assert!(!calls.contains(&"enrollment"));
    let (pairs, remainder) = calls.as_chunks::<2>();
    assert!(
        pairs
            .iter()
            .all(|pair| pair == &["authorization", "verify"])
    );
    assert!(remainder.is_empty());
    assert!(calls.len() >= 12);
    for held in &receipt.old_holds {
        assert_eq!(port.held(&held.id).unwrap(), None);
    }
    for held in &receipt.replacement_holds {
        assert_eq!(port.held(&held.id).unwrap(), Some(held.clone()));
    }
    for entry in port.inner.entries.borrow().iter() {
        let bytes = encode(entry).unwrap();
        assert_eq!(encode(&decode::<Entry>(&bytes).unwrap()).unwrap(), bytes);
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("\"authority\":{\"no_readers_authorization\":")
        );
    }
}

#[test]
fn k1_reverify_precedes_both_absent_methods() {
    let (env, verified, port) = absent_fixture();
    env.meta
        .remove(&crate::server::writer_authority::image::coordination_name(
            "vlite/prod/",
            verified.target().epoch,
            "claim.json",
        ));
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Changed("verified enrollment"),
    );
    assert!(port.calls.borrow().is_empty());
}

#[test]
fn claim_mismatch_precedes_both_absent_methods() {
    for field in ["epoch", "writer", "nonce", "generation"] {
        let (env, verified, port) = absent_fixture();
        {
            let mut plan = port.inner.plan.borrow_mut();
            match field {
                "epoch" => plan.binding.epoch += 1,
                "writer" => plan.binding.writer.push('x'),
                "nonce" => plan.binding.nonce = "c".repeat(32),
                "generation" => {
                    plan.binding.binding_generation += 1;
                    plan.route.binding_generation += 1;
                }
                _ => unreachable!(),
            }
        }
        assert_start_error(
            &port,
            &env.sets,
            &verified,
            ClosureError::Changed("enrollment claim"),
        );
        assert!(port.calls.borrow().is_empty());
    }
}

#[test]
fn absent_digest_mismatch_refuses_before_verifier() {
    let (env, verified, port) = absent_fixture();
    port.bytes.borrow_mut().push(b' ');
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Changed("no-readers authorization digest or ETag"),
    );
    assert_eq!(*port.calls.borrow(), ["authorization"]);
}

#[test]
fn absent_etag_mismatch_refuses_before_verifier() {
    let (env, verified, port) = absent_fixture();
    *port.etag.borrow_mut() = "changed".into();
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Changed("no-readers authorization digest or ETag"),
    );
    assert_eq!(*port.calls.borrow(), ["authorization"]);
}

#[test]
fn absent_verifier_error_propagates() {
    let (env, verified, port) = absent_fixture();
    *port.authorization.borrow_mut() = Err(ClosureError::Unavailable("live seed envelope"));
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Unavailable("live seed envelope"),
    );
    assert_eq!(*port.calls.borrow(), ["authorization", "verify"]);
}

#[test]
fn absent_target_mismatch_refuses() {
    let (env, verified, port) = absent_fixture();
    port.authorization.borrow_mut().as_mut().unwrap().0 = "0".repeat(64);
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Changed("no-readers authorization target"),
    );
}

#[test]
fn absent_configuration_mismatch_refuses() {
    let (env, verified, port) = absent_fixture();
    port.authorization.borrow_mut().as_mut().unwrap().1 = "0".repeat(64);
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Changed("no-readers authorization configuration"),
    );
}

#[test]
fn absent_reader_fleet_refuses() {
    let (env, verified, port) = absent_fixture();
    let (_, _, reader) = tests::fixture();
    {
        let mut plan = port.inner.plan.borrow_mut();
        plan.inventory.desired = 1;
        // Use this plan's authenticated head, not the unrelated fixture's random head.
        let mut successor = reader.plan.borrow().inventory.successors[0].clone();
        successor.head = env
            .sets
            .read_authority()
            .unwrap()
            .unwrap()
            .record
            .head
            .unwrap();
        plan.inventory.successors = vec![successor];
        plan.route.readers = vec!["new".into()];
    }
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Invalid("reader selected-head closure"),
    );
}

#[test]
fn absent_nonempty_membership_refuses() {
    for membership in ["old", "successor", "inflight", "restore", "pin"] {
        let (env, verified, port) = absent_fixture();
        let (_, _, reader) = tests::fixture();
        {
            let mut plan = port.inner.plan.borrow_mut();
            let mut old = reader.plan.borrow().inventory.old[0].clone();
            old.head = env
                .sets
                .read_authority()
                .unwrap()
                .unwrap()
                .record
                .head
                .unwrap();
            match membership {
                "old" => plan.inventory.old.push(old),
                "successor" => plan.inventory.successors.push(old),
                "inflight" => {
                    plan.inventory.inflight.push(Work {
                        id: "work".into(),
                        reader: old.id.clone(),
                        head: old.head.clone(),
                    });
                    plan.inventory.old.push(old);
                }
                "restore" => plan.inventory.restores.push("restore".into()),
                "pin" => *port.inner.pins.borrow_mut() = reader.pins.borrow().clone(),
                _ => unreachable!(),
            }
        }
        assert!(start(&port, &env.sets, &verified).is_err(), "{membership}");
        assert!(port.inner.held.borrow().is_empty());
    }
}

#[test]
fn absent_invalid_object_suffix_refuses() {
    let (env, verified, port) = absent_fixture();
    let mut plan = port.inner.plan.borrow_mut();
    let Authority::NoReadersAuthorization(object) = &mut plan.binding.authority else {
        unreachable!()
    };
    object.name = "seed/enrollment.json".into();
    drop(plan);
    assert_start_error(
        &port,
        &env.sets,
        &verified,
        ClosureError::Invalid("closure plan"),
    );
    assert!(port.calls.borrow().is_empty());
}

#[test]
fn absent_inventory_revision_requires_lowercase_sha256() {
    for revision in [
        "not-hex".to_owned(),
        "g".repeat(64),
        "A".repeat(64),
        "a".repeat(63),
        "a".repeat(65),
    ] {
        let (env, verified, port) = absent_fixture();
        port.inner.plan.borrow_mut().inventory.revision = revision;
        assert_start_error(
            &port,
            &env.sets,
            &verified,
            ClosureError::Invalid("closure plan"),
        );
        assert!(port.calls.borrow().is_empty());
    }
}

#[test]
fn default_absent_methods_both_fail_closed() {
    let (env, verified, port) = absent_fixture();
    let binding = port.inner.plan.borrow().binding.clone();
    let owner = port.inner.owner.borrow().clone();
    assert!(matches!(
        begin(
            &port.inner,
            &port.inner,
            &env.sets,
            &verified,
            &binding,
            &owner
        ),
        Err(ClosureError::Unavailable("no-readers authorization"))
    ));
    assert!(matches!(
        port.inner.verify_no_readers_authorization(
            &port.bytes.borrow(),
            &verified,
            &port.inner.plan.borrow()
        ),
        Err(ClosureError::Unavailable("no-readers authorization"))
    ));
    assert!(port.inner.held.borrow().is_empty());
}

#[test]
fn changed_absent_authorization_refuses_on_every_reentry() {
    for boundary in ["prepared-resume", "finish", "closed-resume", "reresolve"] {
        let (env, verified, port) = absent_fixture();
        let binding = port.inner.plan.borrow().binding.clone();
        let owner = port.inner.owner.borrow().clone();
        let held = start(&port, &env.sets, &verified).unwrap();
        if boundary == "prepared-resume" || boundary == "finish" {
            port.bytes.borrow_mut().push(b' ');
            let rejected = if boundary == "finish" {
                held.finish(&port, &port.inner, &env.sets, &verified).err()
            } else {
                resume(&port, &port.inner, &env.sets, &verified, &binding, &owner).err()
            };
            assert_eq!(
                rejected,
                Some(ClosureError::Changed(
                    "no-readers authorization digest or ETag"
                ))
            );
        } else {
            let resolved = held
                .finish(&port, &port.inner, &env.sets, &verified)
                .unwrap();
            port.bytes.borrow_mut().push(b' ');
            let rejected = if boundary == "closed-resume" {
                resume(&port, &port.inner, &env.sets, &verified, &binding, &owner).err()
            } else {
                reresolve(
                    &port,
                    &port.inner,
                    &env.sets,
                    &verified,
                    &binding,
                    &owner,
                    resolved.digest(),
                )
                .err()
            };
            assert_eq!(
                rejected,
                Some(ClosureError::Changed(
                    "no-readers authorization digest or ETag"
                ))
            );
        }
    }
}

#[test]
fn retained_authorization_is_verified_again_after_restart() {
    let (env, verified, port) = absent_fixture();
    let binding = port.inner.plan.borrow().binding.clone();
    let owner = port.inner.owner.borrow().clone();
    start(&port, &env.sets, &verified).unwrap();
    *port.authorization.borrow_mut() = Err(ClosureError::Changed("live administrator acceptance"));
    assert!(matches!(
        resume(&port, &port.inner, &env.sets, &verified, &binding, &owner),
        Err(ClosureError::Changed("live administrator acceptance"))
    ));
}

#[test]
fn absent_rejects_current_and_replacement_even_when_authorizer_accepts() {
    for current in [true, false] {
        let (env, verified, port) = absent_fixture();
        let (_, _, reader) = tests::fixture();
        let closure = reader.plan.borrow().inventory.replacement[0].clone();
        if current {
            port.inner.plan.borrow_mut().inventory.current.push(closure);
        } else {
            port.inner
                .plan
                .borrow_mut()
                .inventory
                .replacement
                .push(closure);
        }
        assert_start_error(
            &port,
            &env.sets,
            &verified,
            ClosureError::Invalid("an ABSENT plan names no closure"),
        );
        assert_eq!(*port.calls.borrow(), ["authorization", "verify"]);
    }
}
