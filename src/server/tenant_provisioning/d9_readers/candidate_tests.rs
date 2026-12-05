//! DD-009 decision 41 B-D9 (`dd009-s8-d9-candidate.md`): the harness's
//! candidate vectors through G's own `decode_candidate` and
//! `acceptance_key`. `s8-d9-candidate.test.ps1` pins the same committed
//! file, so the assembler and the product read one fixture:
//! - `product_fixture` is G's own candidate, which the harness recomputes;
//! - `harness_fixture` is the candidate the assembler builds from the
//!   suite's fixture, which G must decode, digest and key exactly as the
//!   harness did.

use serde_json::Value;

use crate::server::{
    ApiError,
    cloud_backup::sha_hex,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        TaggedDigest, acceptance_key, decode_candidate,
    },
};

const VECTORS: &str = include_str!("candidate_vectors.json");
const KEY_PREFIX: &str = "dd009-d9/acceptances/";

fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("the committed candidate vectors parse")
}

fn text<'a>(fixture: &'a Value, member: &str) -> &'a str {
    fixture[member]
        .as_str()
        .unwrap_or_else(|| panic!("the fixture's {member} is a string"))
}

/// `fixture`'s candidate with `edit` applied, re-encoded canonically: a
/// sorted `serde_json` value of printable ASCII is G's canonical form.
fn edited(fixture: &Value, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut value: Value = serde_json::from_str(text(fixture, "candidate")).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
}

/// G's refusal of `bytes`: at decode, or else at the acceptance key.
fn refusal(bytes: &[u8], case: &str) -> ApiError {
    match decode_candidate(bytes) {
        Err(error) => error,
        Ok((candidate, _)) => match acceptance_key(&candidate.binding) {
            Err(error) => error,
            Ok(key) => panic!("{case}: G decoded and keyed a broken copy as {key}"),
        },
    }
}

fn assert_refused(bytes: &[u8], check: &str, case: &str) {
    let error = refusal(bytes, case);
    assert_eq!(error.code, "qualification_missing", "{case}");
    assert!(
        error.message.contains(check),
        "{case}: refused for another reason: {}",
        error.message
    );
}

fn candidate_digest(value: &str) -> TaggedDigest {
    TaggedDigest {
        algorithm: "sha256".into(),
        domain: "vlite.dd009-d9-candidate/1".into(),
        value: value.into(),
    }
}

#[test]
fn candidate_vectors_decode_digest_and_key_through_g_byte_for_byte() {
    let vectors = vectors();
    for name in ["product_fixture", "harness_fixture"] {
        let fixture = &vectors[name];
        let bytes = text(fixture, "candidate").as_bytes();
        if let Some(raw) = fixture.get("raw_sha256") {
            assert_eq!(sha_hex(bytes), raw.as_str().unwrap(), "{name}: raw SHA-256");
        }
        if let Some(length) = fixture.get("byte_length") {
            assert_eq!(Some(bytes.len() as u64), length.as_u64(), "{name}: length");
        }
        let (candidate, digest) = decode_candidate(bytes)
            .unwrap_or_else(|error| panic!("{name}: G refused the bytes: {}", error.message));
        assert_eq!(
            digest,
            candidate_digest(text(fixture, "candidate_digest")),
            "{name}: G's candidate digest"
        );
        let key = acceptance_key(&candidate.binding)
            .unwrap_or_else(|error| panic!("{name}: G refused the binding: {}", error.message));
        assert_eq!(
            key,
            text(fixture, "acceptance_key"),
            "{name}: G's acceptance key"
        );
        let stem = key
            .strip_prefix(KEY_PREFIX)
            .and_then(|rest| rest.strip_suffix(".json"))
            .unwrap_or_else(|| panic!("{name}: the key is not {KEY_PREFIX}<stem>.json"));
        assert!(
            stem.len() == 64
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{name}: the key's stem is not 64 lower-case hex"
        );
        if let Some(idempotency) = fixture.get("idempotency_key") {
            assert_eq!(
                Some(stem),
                idempotency.as_str(),
                "{name}: the idempotency key"
            );
        }
    }
}

#[test]
fn candidate_vectors_refuse_broken_copies_at_g_checks() {
    let vectors = vectors();
    let fixture = &vectors["harness_fixture"];
    let bytes = text(fixture, "candidate").as_bytes();
    let binding = |edit: fn(&mut Value)| edited(fixture, |value| edit(&mut value["binding"]));

    // G's decode: strict, bounded and canonical.
    let mut lf = bytes.to_vec();
    lf.push(b'\n');
    assert_refused(&lf, "record is not canonical", "a trailing LF");
    let pretty =
        serde_json::to_vec_pretty(&serde_json::from_slice::<Value>(bytes).unwrap()).unwrap();
    assert_refused(&pretty, "record is not canonical", "pretty-printed");
    let extra = edited(fixture, |value| value["extra"] = "x".into());
    assert_refused(&extra, "record is malformed", "an unknown member");
    let profile = edited(fixture, |value| {
        value["writer_profile"] = "disposable-v2".into()
    });
    assert_refused(&profile, "record is malformed", "another writer profile");
    let two = edited(fixture, |value| {
        value["prerequisites"].as_array_mut().unwrap().pop();
    });
    assert_refused(&two, "record is malformed", "two prerequisites");
    let accented = binding(|b| b["scope"]["scope_id"] = "sc\u{e9}pe".into());
    assert_refused(
        &accented,
        "outside the restricted canonical profile",
        "a non-ASCII character",
    );
    let long = binding(|b| b["scope"]["installation_id"] = "i".repeat(4097).into());
    assert_refused(
        &long,
        "outside the restricted canonical profile",
        "a string past 4096",
    );

    // G's check_binding, through the acceptance key.
    let rg = binding(|b| {
        let rg = format!("{}-foreign", b["resource_group_id"].as_str().unwrap());
        b["resource_group_id"] = rg.into();
    });
    assert_refused(&rg, "unsupported domain, resource group", "a foreign RG");
    let run = binding(|b| b["run_id"] = "0123456789AB".into());
    assert_refused(
        &run,
        "unsupported domain, resource group",
        "an upper-case run",
    );
    let directory = binding(|b| {
        b["principals"]["gw"]["principal"]["directory_id"] =
            "22222222-2222-2222-2222-222222222222".into();
    });
    assert_refused(
        &directory,
        "principal is outside the campaign directory",
        "another directory",
    );
    let prefix = binding(|b| {
        let prefix = b["scope"]["operations"]["prefix"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        b["scope"]["operations"]["prefix"] = prefix.into();
    });
    assert_refused(
        &prefix,
        "invalid trusted store scope",
        "an operations root without '/'",
    );

    // The digest covers the build; the key binds only the campaign.
    let other = |b: &Value, member: &str, len: usize| {
        let digit = if b[member].as_str().unwrap().starts_with('a') {
            "c"
        } else {
            "a"
        };
        Value::from(digit.repeat(len))
    };
    let build = edited(fixture, |value| {
        let commit = other(&value["binding"], "candidate_commit", 40);
        value["binding"]["candidate_commit"] = commit;
    });
    let (candidate, digest) = decode_candidate(&build).unwrap();
    assert_ne!(
        digest,
        candidate_digest(text(fixture, "candidate_digest")),
        "the digest covers the build"
    );
    assert_eq!(
        acceptance_key(&candidate.binding).unwrap(),
        text(fixture, "acceptance_key"),
        "the key excludes the build"
    );
    let tenant = edited(fixture, |value| {
        let tenant = other(&value["binding"]["scope"], "tenant_id", 32);
        value["binding"]["scope"]["tenant_id"] = tenant;
    });
    let (candidate, _) = decode_candidate(&tenant).unwrap();
    assert_ne!(
        acceptance_key(&candidate.binding).unwrap(),
        text(fixture, "acceptance_key"),
        "the key binds the tenant"
    );
}
