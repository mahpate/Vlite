use super::*;
use crate::server::control_state::{AuthorityMode, Kind, ReadRouting};
use axum::http::StatusCode;
use sha2::{Digest, Sha256};

const GOLDEN: &str = r#"{"audience":"backend-0123456789abcdef0123456789abcdef","binding_generation":0,"epoch":2,"kind":"dedicated","lineage":18364758544493064720,"read_routing":"writer_only","tenant":"0123456789abcdef0123456789abcdef","writer":"https://vha-s8-0123456789ab-w1.bluesky-0a1b2c3d.westus3.azurecontainerapps.io"}"#;
const APP: &str = "vha-s8-0123456789ab-w1";

fn route() -> control_state::Route {
    serde_json::from_str(GOLDEN).unwrap()
}

fn expected() -> Expected<'static> {
    Expected {
        tenant: "0123456789abcdef0123456789abcdef",
        landed_epoch: 2,
        lineage: "fedcba9876543210",
        app_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/vha-s8-0123456789ab-w1",
        binding_generation: 0,
        predecessor: None,
    }
}

fn refused(route: &control_state::Route, expected: &Expected<'_>, field: &str) {
    let error = check(route, expected).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "invocation_binding_mismatch");
    assert!(
        error
            .message
            .starts_with("DD-009 E7 (CR-I8-2): the successor route")
    );
    assert!(error.message.contains(field), "{}", error.message);
    for value in [
        route.tenant.as_str(),
        route.writer.as_str(),
        route.audience.as_str(),
        expected.tenant,
        expected.lineage,
        expected.app_resource_id,
        "SECRET",
        &route.lineage.to_string(),
    ] {
        if value.len() >= 6 {
            assert!(!error.message.contains(value), "{}", error.message);
        }
    }
}

#[test]
fn golden_vector_and_noncanonical_json() {
    assert_eq!(GOLDEN.len(), 300);
    assert_eq!(
        format!("{:x}", Sha256::digest(GOLDEN.as_bytes())),
        "86ea844371be6f8676170a6c3765591a202db9b53e99cc3ccb13a5f1a3f06120"
    );
    let decoded = decode(GOLDEN.as_bytes(), "--successor-route-file").unwrap();
    check(&decoded, &expected()).unwrap();
    let reordered = format!(
        "  {{ \"writer\": {:?}, \"tenant\": {:?}, \"read_routing\": \"writer_only\", \
         \"lineage\": 18364758544493064720, \"kind\": \"dedicated\", \"epoch\": 2, \
         \"binding_generation\": 0, \"audience\": {:?} }} \n",
        decoded.writer, decoded.tenant, decoded.audience
    );
    assert_eq!(
        decode(reordered.as_bytes(), "successor_route").unwrap(),
        decoded
    );
    let mut at_bound = GOLDEN.as_bytes().to_vec();
    at_bound.resize(MAX_ROUTE_BYTES, b' ');
    assert_eq!(decode(&at_bound, "successor_route").unwrap(), decoded);
}

#[test]
fn decode_refusals() {
    let mut oversized = GOLDEN.as_bytes().to_vec();
    oversized.resize(MAX_ROUTE_BYTES + 1, b' ');
    let cases = [
        ("bound", oversized),
        ("utf8", vec![0xff]),
        (
            "bom",
            [b"\xef\xbb\xbf".as_slice(), GOLDEN.as_bytes()].concat(),
        ),
        ("object", br#"["SECRET"]"#.to_vec()),
        (
            "duplicate",
            GOLDEN
                .replacen('{', "{\"tenant\":\"SECRET\",", 1)
                .into_bytes(),
        ),
        (
            "unknown",
            GOLDEN
                .replacen('{', "{\"SECRET\":\"SECRET\",", 1)
                .into_bytes(),
        ),
        (
            "missing",
            GOLDEN.replace("\"kind\":\"dedicated\",", "").into_bytes(),
        ),
        (
            "type",
            GOLDEN
                .replace("\"epoch\":2", "\"epoch\":\"SECRET\"")
                .into_bytes(),
        ),
        ("trailing", format!("{GOLDEN} SECRET").into_bytes()),
    ];
    for (name, bytes) in cases {
        let error = decode(&bytes, "--successor-route-file").unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(error.code, "invocation_file_invalid", "{name}");
        assert!(error.message.contains("--successor-route-file"), "{name}");
        for secret in ["SECRET", expected().tenant, &route().lineage.to_string()] {
            assert!(!error.message.contains(secret), "{name}: {}", error.message);
        }
    }
    let error = decode(b"SECRET", "successor_route").unwrap_err();
    assert!(error.message.contains("successor_route"));
    assert!(!error.message.contains("SECRET"));
}

macro_rules! mismatch {
    ($name:ident, $field:literal, $edit:expr) => {
        #[test]
        fn $name() {
            let mut r = route();
            ($edit)(&mut r);
            refused(&r, &expected(), concat!("check 1", " (", $field, ")"));
        }
    };
}

mismatch!(tenant, "tenant", |r: &mut control_state::Route| r.tenant =
    "SECRET".into());
mismatch!(kind, "kind", |r: &mut control_state::Route| r.kind =
    Kind::SharedPool);
mismatch!(reader, "reader", |r: &mut control_state::Route| r.reader =
    Some("SECRET".into()));
mismatch!(
    read_routing,
    "read_routing",
    |r: &mut control_state::Route| r.read_routing = ReadRouting::Readers
);
mismatch!(
    authority_mode,
    "authority_mode",
    |r: &mut control_state::Route| r.authority_mode = Some(AuthorityMode::Off)
);
mismatch!(epoch, "epoch", |r: &mut control_state::Route| r.epoch =
    Some(3));
mismatch!(epoch_absent, "epoch", |r: &mut control_state::Route| r
    .epoch =
    None);
mismatch!(
    binding_generation,
    "binding_generation",
    |r: &mut control_state::Route| r.binding_generation = 7
);
mismatch!(lineage, "lineage", |r: &mut control_state::Route| r
    .lineage +=
    1);
mismatch!(
    audience_empty,
    "audience",
    |r: &mut control_state::Route| r.audience.clear()
);
mismatch!(audience_long, "audience", |r: &mut control_state::Route| {
    r.audience = "SECRET".repeat(342)
});
mismatch!(
    audience_control,
    "audience",
    |r: &mut control_state::Route| r.audience = "SECRET\n".into()
);

#[test]
fn malformed_expected_lineage() {
    for lineage in [
        "",
        "FEDCBA9876543210",
        "fedcba987654321",
        "0fedcba9876543210",
        "gedcba9876543210",
        "+edcba9876543210",
        "  edcba9876543210",
    ] {
        let mut e = expected();
        e.lineage = lineage;
        refused(&route(), &e, "check 1 (lineage)");
    }
}

#[test]
fn nonzero_binding_generation_is_an_input() {
    let mut e = expected();
    e.binding_generation = 7;
    let mut r = route();
    r.binding_generation = 7;
    check(&r, &e).unwrap();
    r.binding_generation = 0;
    refused(&r, &e, "check 1 (binding_generation)");
}

#[test]
fn writer_refusals() {
    let host = format!("{APP}.env.region.azurecontainerapps.io");
    let overlong_host = format!(
        "{APP}.{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(39)
    );
    assert_eq!(overlong_host.len(), 254);
    let cases = [
        format!("http://{host}"),
        format!("https://{}", host.to_uppercase()),
        format!("https://{host}/"),
        format!("https://{host}:443"),
        format!("https://SECRET@{host}"),
        format!("https://{host}?SECRET"),
        format!("https://{host}#SECRET"),
        format!("https://{host}/SECRET"),
        "https://SECRET.env.region".into(),
        format!("https://{APP}.env"),
        format!("https://{APP}..region"),
        format!("https://{APP}.-env.region"),
        format!("https://{APP}.env-.region"),
        format!("https://{APP}.{}.region", "a".repeat(64)),
        format!("https://{overlong_host}"),
        format!("https://{APP}.en_v.region"),
        format!("https://{APP}.env.region."),
        format!("https://{APP}.en\u{e9}.region"),
        format!("https://{APP}"),
        "https://".into(),
    ];
    for writer in cases {
        let mut r = route();
        r.writer = writer;
        refused(&r, &expected(), "check 2 (writer");
    }
    let trailing_app = format!("{}/", expected().app_resource_id);
    for app_resource_id in ["", "/", "/apps/", "/apps/SECRET", &trailing_app] {
        let mut e = expected();
        e.app_resource_id = app_resource_id;
        refused(&route(), &e, "check 2 (writer/app_resource_id)");
    }
}

#[test]
fn internal_host_and_case_insensitive_app_segment() {
    let mut r = route();
    r.writer = format!("https://{APP}.internal.env.region.azurecontainerapps.io");
    let resource = expected().app_resource_id.to_ascii_uppercase();
    let mut e = expected();
    e.app_resource_id = &resource;
    check(&r, &e).unwrap();
    r.writer = format!("https://{APP}.env.region");
    check(&r, &e).unwrap();
}

#[test]
fn matching_predecessor_and_bootstrap_audience() {
    let mut predecessor = route();
    predecessor.writer = "https://former.env.region".into();
    predecessor.epoch = Some(1);
    let digest = control_state::route_digest(&predecessor);
    let mut e = expected();
    e.predecessor = Some(Predecessor {
        route: &predecessor,
        expected_route: &digest,
    });
    check(&route(), &e).unwrap();
    for audience in ["operator-trusted", "a", &"a".repeat(2048)] {
        let mut r = route();
        r.audience = audience.into();
        check(&r, &expected()).unwrap();
    }
}

#[test]
fn predecessor_digest() {
    let p = route();
    let mut e = expected();
    e.predecessor = Some(Predecessor {
        route: &p,
        expected_route: "SECRET",
    });
    refused(&route(), &e, "check 3 (expected_route)");
}

#[test]
fn predecessor_audience() {
    let mut p = route();
    p.audience = "SECRET".into();
    let digest = control_state::route_digest(&p);
    let mut e = expected();
    e.predecessor = Some(Predecessor {
        route: &p,
        expected_route: &digest,
    });
    refused(&route(), &e, "check 3 (audience)");
}

#[test]
fn predecessor_lineage() {
    let mut p = route();
    p.lineage += 1;
    let digest = control_state::route_digest(&p);
    let mut e = expected();
    e.predecessor = Some(Predecessor {
        route: &p,
        expected_route: &digest,
    });
    refused(&route(), &e, "check 3 (lineage)");
}

#[test]
fn first_failure_order() {
    let mut r = route();
    r.tenant = "SECRET".into();
    r.writer = "SECRET".into();
    refused(&r, &expected(), "check 1 (tenant)");
    r = route();
    r.writer = "SECRET".into();
    let p = route();
    let mut e = expected();
    e.predecessor = Some(Predecessor {
        route: &p,
        expected_route: "SECRET",
    });
    refused(&r, &e, "check 2 (writer)");
}
