//! The S8 harness's own vectors for the capacity-file generator. `T` is
//! `deploy/azure-container-apps/ha/s8-capacity.test.ps1` and `M` is
//! `deploy/azure-container-apps/ha/s8-capacity.ps1`, both at 0f8e4572.
//!
//! Profile IDs reach these documents only through constants and JSON
//! pointers, never as a string literal written right after the profile key:
//! the harness reads such literals from every Rust source as product test
//! profiles and refuses them on every path (M:279-304, M:318-320), which
//! would refuse the harness suite's own approved profile and golden fixture.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::CapacityFile;
use super::{Fixtures, generate, generate_with};

/// T:12, `$script:Sentinel`.
const SENTINEL: &str = "DO_NOT_ECHO_capacity_input_9472";
/// T:64, the profile `Record-Document` approves.
const APPROVED: &str = "approved-production-20261203";
/// T:783, the golden record's fixture profile.
const GOLDEN: &str = "s8-fixture-golden";
/// T:786, `Json (Measurement-Document)`: the harness's manifest line, in its member order.
const GOLDEN_LINE: &str = concat!(
    r#"{"schema":"vlite.writer-image-measurement/1","#,
    r#""platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","#,
    r#""binary_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"#,
    r#""volume":{"measured":"parent","total_bytes":17179869184,"available_bytes":8589934592,"#,
    r#""total_inodes":10000,"available_inodes":1000}}"#,
);
/// T:414-417, `$recordFields`, as JSON pointers.
const RECORD_FIELDS: [&str; 13] = [
    "/schema",
    "/measurement_profile_id",
    "/budget_bytes",
    "/overhead_bytes",
    "/free_reserve_bytes",
    "/largest_spool_bytes",
    "/restore_envelope",
    "/restore_envelope/max_database_bytes",
    "/restore_envelope/max_bundle_bytes",
    "/restore_envelope/max_replay_segment_bytes",
    "/restore_envelope/max_restored_bytes",
    "/restore_envelope/additional_peak_bytes",
    "/restore_envelope/additional_peak_inodes",
];
/// T:376-377, `$measurementFields`, as JSON pointers.
const MEASUREMENT_FIELDS: [&str; 12] = [
    "/schema",
    "/platform",
    "/volume",
    "/platform/os",
    "/platform/architecture",
    "/platform/filesystem",
    "/platform/binary_sha256",
    "/volume/measured",
    "/volume/total_bytes",
    "/volume/available_bytes",
    "/volume/total_inodes",
    "/volume/available_inodes",
];
/// T:548-550, the record's numeric keys.
const RECORD_NUMBERS: [&str; 10] = [
    "budget_bytes",
    "overhead_bytes",
    "free_reserve_bytes",
    "largest_spool_bytes",
    "max_database_bytes",
    "max_bundle_bytes",
    "max_replay_segment_bytes",
    "max_restored_bytes",
    "additional_peak_bytes",
    "additional_peak_inodes",
];
/// T:551, the manifest's numeric keys.
const VOLUME_NUMBERS: [&str; 4] = [
    "total_bytes",
    "available_bytes",
    "total_inodes",
    "available_inodes",
];

#[test]
fn only_the_encrypted_trial_requires_root_measurement() {
    let record = record().to_string();
    let record = record.as_bytes();
    let parent = GOLDEN_LINE.as_bytes();
    assert!(generate(record, parent).is_ok());
    assert!(super::trial(record, parent).is_err());

    let root = GOLDEN_LINE.replace("\"parent\"", "\"root\"");
    let (bytes, _, volume) = super::trial(record, root.as_bytes()).unwrap();
    assert_eq!(bytes, generate(record, root.as_bytes()).unwrap());
    assert_eq!(volume.available_bytes, 8_589_934_592);
    assert_eq!(volume.available_inodes, 1000);
}

/// T:61-78, `Record-Document`.
fn record() -> Value {
    json!({
        "schema": "vlite.s8-capacity-record/1",
        "measurement_profile_id": APPROVED,
        "budget_bytes": 1073741824,
        "overhead_bytes": 2097152,
        "free_reserve_bytes": 1024,
        "largest_spool_bytes": 17,
        "restore_envelope": {
            "max_database_bytes": 11,
            "max_bundle_bytes": 13,
            "max_replay_segment_bytes": 7,
            "max_restored_bytes": 23,
            "additional_peak_bytes": 67108913,
            "additional_peak_inodes": 19
        }
    })
}

/// T:80-92, `Measurement-Document`.
fn measurement() -> Value {
    json!({
        "schema": "vlite.writer-image-measurement/1",
        "platform": {
            "os": "linux",
            "architecture": "x86_64",
            "filesystem": "ext4",
            "binary_sha256": "a".repeat(64)
        },
        "volume": {
            "measured": "parent",
            "total_bytes": 17179869184_u64,
            "available_bytes": 8589934592_u64,
            "total_inodes": 10000,
            "available_inodes": 1000
        }
    })
}

fn compact(document: &Value) -> String {
    serde_json::to_string(document).unwrap()
}

/// The production path on two documents: the harness's `Read-Record` and
/// `Read-Measurement` (T:57-60, T:93-96), then its live encoder.
fn run(record: &Value, measurement: &Value) -> Result<Vec<u8>, &'static str> {
    generate(compact(record).as_bytes(), compact(measurement).as_bytes())
}

fn text(output: Result<Vec<u8>, &'static str>) -> String {
    String::from_utf8(output.unwrap()).unwrap()
}

/// T:104-111, `Set-Field`, at a JSON pointer.
fn with(mut document: Value, pointer: &str, value: Value) -> Value {
    *document.pointer_mut(pointer).unwrap() = value;
    document
}

/// T:112-116, `Remove-Field`.
fn without(mut document: Value, pointer: &str) -> Value {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    document
        .pointer_mut(parent)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove(key)
        .unwrap();
    document
}

fn unknown_key(mut document: Value, scope: &str) -> Value {
    document
        .pointer_mut(scope)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("unrecognized".into(), json!(SENTINEL));
    document
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The one `"key":` marker of a compact document.
fn marker(text: &str, key: &str) -> String {
    let marker = format!("\"{key}\":");
    assert_eq!(text.matches(&marker).count(), 1, "{key}");
    marker
}

/// T:557, `'"key":\d+'` replaced by `'"key":' + lexeme`.
fn replace_number(text: &str, key: &str, lexeme: &str) -> String {
    let marker = marker(text, key);
    let start = text.find(&marker).unwrap() + marker.len();
    let digits = text[start..].bytes().take_while(u8::is_ascii_digit).count();
    assert!(digits > 0, "{key}");
    format!("{}{lexeme}{}", &text[..start], &text[start + digits..])
}

/// T:389 and T:452, `"key":` replaced by `"key":<value>,"key":`.
fn duplicate(text: &str, pointer: &str, value: &str) -> String {
    let marker = marker(text, pointer.rsplit_once('/').unwrap().1);
    text.replacen(&marker, &format!("{marker}{value},{marker}"), 1)
}

/// T:782-802 (K26, K27): the independently composed golden bytes, their
/// SHA-256, field order, size and single terminal LF, with fixtures allowed;
/// with fixtures refused, as on the production path, the golden profile
/// refuses (T:836-839).
#[test]
fn the_golden_output_is_the_harness_bytes_and_production_refuses_its_profile() {
    assert_eq!(
        serde_json::from_str::<Value>(GOLDEN_LINE).unwrap(),
        measurement()
    );
    let manifest_hash = sha256(GOLDEN_LINE.as_bytes());
    assert_eq!(
        manifest_hash,
        "479c51c3bd408ecf3b0c860012f0283e2b1feb4a4b9bf3c52ff78686bc657e82"
    );
    let binary = "a".repeat(64);
    let expected = [
        "{\"schema\":\"vlite.writer-image-capacity/1\",\"writer_profile\":\"disposable-v1\",",
        "\"measurement_profile_id\":\"s8-fixture-golden\",\"measurement_sha256\":\"",
        manifest_hash.as_str(),
        "\",\"platform\":{\"os\":\"linux\",\"architecture\":\"x86_64\",\"filesystem\":\"ext4\",",
        "\"binary_sha256\":\"",
        binary.as_str(),
        "\"},\"budget_bytes\":1073741824,\"overhead_bytes\":2097152,\"free_reserve_bytes\":1024,",
        "\"restore_envelope\":{\"max_database_bytes\":11,\"max_bundle_bytes\":13,",
        "\"max_replay_segment_bytes\":7,\"max_restored_bytes\":23,",
        "\"additional_peak_bytes\":67108913,\"additional_peak_inodes\":19}}\n",
    ]
    .concat();
    let golden = compact(&with(record(), "/measurement_profile_id", json!(GOLDEN)));
    let output = generate_with(golden.as_bytes(), GOLDEN_LINE.as_bytes(), Fixtures::Allow);
    let output = output.unwrap();
    assert_eq!(String::from_utf8(output.clone()).unwrap(), expected);
    assert_eq!(output.len(), 620);
    assert_eq!(
        sha256(&output),
        "1dc90096c2e99459b46215de1352da6c342f296a23fbf1cabc4b3ca0e776d674"
    );
    assert_eq!(output[0], b'{');
    assert_eq!(output[output.len() - 1], b'\n');
    assert_ne!(output[output.len() - 2], b'\n');
    assert_eq!(
        generate(golden.as_bytes(), GOLDEN_LINE.as_bytes()),
        Err("measurement_profile_id fixture")
    );
}

/// T:581-585: `Record-Document` sits at the exact overhead (2097152) and
/// additional-peak (67108913) floors and is admitted; the output is a
/// capacity file the product parses (capacity.rs:93-133), bound to the line.
#[test]
fn the_exact_overhead_and_peak_floors_are_admitted_as_a_product_capacity_file() {
    let line = compact(&measurement());
    let output = generate(compact(&record()).as_bytes(), line.as_bytes()).unwrap();
    let file = CapacityFile::parse(&output).unwrap();
    assert_eq!(file.overhead_bytes, 2097152);
    assert_eq!(file.restore_envelope.additional_peak_bytes, 67108913);
    assert_eq!(file.measurement_profile_id, APPROVED);
    assert_eq!(file.measurement_sha256, sha256(line.as_bytes()));
    assert_eq!(file.file_sha256, sha256(&output));
}

/// T:572-580 (K10, K11, K12): each record bound refuses with its harness rule.
#[test]
fn each_record_bound_refuses_with_its_rule() {
    for (pointer, value, reason) in [
        ("/schema", json!("wrong"), "record schema"),
        ("/budget_bytes", json!(0), "budget_bytes zero"),
        (
            "/restore_envelope/additional_peak_inodes",
            json!(0),
            "additional_peak_inodes zero",
        ),
        (
            "/restore_envelope/max_restored_bytes",
            json!(10),
            "max_restored_bytes floor",
        ),
        ("/overhead_bytes", json!(2097151), "overhead_bytes floor"),
        ("/overhead_bytes", json!(1048576), "overhead_bytes floor"),
        (
            "/restore_envelope/additional_peak_bytes",
            json!(67108912),
            "additional_peak_bytes floor",
        ),
        (
            "/restore_envelope/additional_peak_bytes",
            json!(49),
            "additional_peak_bytes floor",
        ),
        (
            "/restore_envelope/additional_peak_bytes",
            json!(67108895),
            "additional_peak_bytes floor",
        ),
    ] {
        let document = with(record(), pointer, value.clone());
        assert_eq!(
            run(&document, &measurement()),
            Err(reason),
            "{pointer}={value}"
        );
    }
}

/// The admitted side of the bounds at M:333-337: C = 1 (as T:760-763 reads
/// it), one inode, and `max_restored_bytes` equal to `max_database_bytes`.
#[test]
fn record_bounds_admit_their_boundary_values() {
    for (pointer, value) in [
        ("/budget_bytes", 1),
        ("/restore_envelope/additional_peak_inodes", 1),
        ("/restore_envelope/max_restored_bytes", 11),
    ] {
        let output = run(&with(record(), pointer, json!(value)), &measurement());
        let output: Value = serde_json::from_slice(&output.unwrap()).unwrap();
        assert_eq!(output.pointer(pointer), Some(&json!(value)), "{pointer}");
    }
}

/// T:586-593: a database, bundle or replay-segment bound at u64::MAX
/// overflows the floor's first or second checked addition (M:341, M:343).
#[test]
fn an_envelope_term_at_u64_max_overflows_a_checked_addition() {
    for field in [
        "max_database_bytes",
        "max_bundle_bytes",
        "max_replay_segment_bytes",
    ] {
        let mut document = with(
            record(),
            &format!("/restore_envelope/{field}"),
            json!(u64::MAX),
        );
        document = with(
            document,
            "/restore_envelope/max_restored_bytes",
            json!(u64::MAX),
        );
        document = with(
            document,
            "/restore_envelope/additional_peak_bytes",
            json!(u64::MAX),
        );
        assert_eq!(
            run(&document, &measurement()),
            Err("u64 addition overflow"),
            "{field}"
        );
    }
}

/// T:594-602: doubling a 2^63 database bound overflows before the margin (M:342).
#[test]
fn doubling_overflows_before_the_margin() {
    let mut document = record();
    for (field, value) in [
        ("max_database_bytes", 9223372036854775808_u64),
        ("max_replay_segment_bytes", 0),
        ("max_bundle_bytes", 0),
        ("max_restored_bytes", u64::MAX),
        ("additional_peak_bytes", u64::MAX),
    ] {
        document = with(
            document,
            &format!("/restore_envelope/{field}"),
            json!(value),
        );
    }
    assert_eq!(
        run(&document, &measurement()),
        Err("u64 multiplication overflow")
    );
}

/// T:603-608: 36 + (u64::MAX - 36) fits; adding the 64 MiB margin overflows (M:344).
#[test]
fn adding_the_margin_overflows() {
    let document = with(
        with(
            record(),
            "/restore_envelope/max_bundle_bytes",
            json!(u64::MAX - 36),
        ),
        "/restore_envelope/additional_peak_bytes",
        json!(u64::MAX),
    );
    assert_eq!(run(&document, &measurement()), Err("u64 addition overflow"));
}

/// T:548-561: every numeric field of both inputs refuses each lexeme that is
/// not an exact u64 token: a sign, a leading zero, `-0`, a fraction, an
/// exponent, a string, a boolean, an array, an object, or 2^64.
#[test]
fn every_number_refuses_each_lexeme_that_is_not_an_exact_u64() {
    let record_text = compact(&record());
    let line = compact(&measurement());
    for lexeme in [
        "-1",
        "+1",
        "01",
        "-0",
        "1.0",
        "1e0",
        "1E+1",
        "\"1\"",
        "true",
        "[]",
        "{}",
        "18446744073709551616",
    ] {
        for key in RECORD_NUMBERS {
            let bad = replace_number(&record_text, key, lexeme);
            assert_eq!(
                generate(bad.as_bytes(), line.as_bytes()),
                Err("record shape"),
                "{key}={lexeme}"
            );
        }
        for key in VOLUME_NUMBERS {
            let bad = replace_number(&line, key, lexeme);
            assert_eq!(
                generate(record_text.as_bytes(), bad.as_bytes()),
                Err("measurement shape"),
                "{key}={lexeme}"
            );
        }
    }
}

/// T:562-571: exact u64 values above 2^53 and at u64::MAX are admitted in a
/// record number, which the output carries unrounded, and a volume number.
#[test]
fn exact_large_u64_values_are_admitted() {
    for value in [9007199254740993_u64, u64::MAX] {
        let document = with(record(), "/free_reserve_bytes", json!(value));
        let output = text(run(&document, &measurement()));
        assert!(output.contains(&format!("\"free_reserve_bytes\":{value},")));
        let observed = with(measurement(), "/volume/total_bytes", json!(value));
        assert!(run(&record(), &observed).is_ok(), "{value}");
    }
}

/// T:495-501 (K25): profile grammar and the case-insensitive fixture
/// prefixes refuse on the production path; with fixtures allowed (M:315)
/// the prefixed IDs are admitted and the grammar still refuses.
#[test]
fn profile_grammar_and_fixture_prefixes_refuse() {
    let line = compact(&measurement());
    let long = "a".repeat(129);
    let leaked = format!("{SENTINEL}/");
    let syntax: [&str; 6] = ["", &long, "a/b", "a b", "a\nb", &leaked];
    let fixtures = [
        "s7-harness-fixture",
        "S7-HARNESS-FIXTURE-v1",
        "s7-harness-fixture-custom",
        "s8-fixture",
        "S8-FiXtUrE-production",
    ];
    for profile in syntax {
        let document = compact(&with(record(), "/measurement_profile_id", json!(profile)));
        for allowed in [Fixtures::Refuse, Fixtures::Allow] {
            assert_eq!(
                generate_with(document.as_bytes(), line.as_bytes(), allowed),
                Err("measurement_profile_id syntax"),
                "{profile}"
            );
        }
    }
    for profile in fixtures {
        let document = compact(&with(record(), "/measurement_profile_id", json!(profile)));
        assert_eq!(
            generate(document.as_bytes(), line.as_bytes()),
            Err("measurement_profile_id fixture"),
            "{profile}"
        );
        let output = generate_with(document.as_bytes(), line.as_bytes(), Fixtures::Allow);
        let carried = format!("\"measurement_profile_id\":\"{profile}\",");
        assert!(text(output).contains(&carried), "{profile}");
    }
}

/// T:502-507: legitimate profiles, including near misses of the fixture
/// prefixes, are admitted on the production path and carried verbatim.
#[test]
fn legitimate_profiles_are_admitted_and_carried() {
    let long = "a".repeat(128);
    let profiles: [&str; 5] = [
        "a",
        &long,
        "Production_1.2-3",
        "xs8-fixture-approved",
        "s7-harness-fix-approved",
    ];
    for profile in profiles {
        let document = with(record(), "/measurement_profile_id", json!(profile));
        let output = text(run(&document, &measurement()));
        let carried = format!("\"measurement_profile_id\":\"{profile}\",");
        assert!(output.contains(&carried), "{profile}");
    }
}

/// T:441-455: a record field that is missing, null, or repeated after a null
/// refuses; so does a key repeated with its own valid value (M:136).
#[test]
fn record_fields_missing_null_or_repeated_refuse() {
    let line = compact(&measurement());
    let original = compact(&record());
    for pointer in RECORD_FIELDS {
        let value = compact(record().pointer(pointer).unwrap());
        for bad in [
            compact(&without(record(), pointer)),
            compact(&with(record(), pointer, Value::Null)),
            duplicate(&original, pointer, "null"),
            duplicate(&original, pointer, &value),
        ] {
            assert_eq!(
                generate(bad.as_bytes(), line.as_bytes()),
                Err("record shape"),
                "{bad}"
            );
        }
    }
}

/// T:456-462: an unknown key in the record or its envelope refuses.
#[test]
fn record_unknown_keys_refuse() {
    for scope in ["", "/restore_envelope"] {
        let document = unknown_key(record(), scope);
        assert_eq!(
            run(&document, &measurement()),
            Err("record shape"),
            "{scope}"
        );
    }
}

/// T:463-470: a record string or object given an array, a number or a
/// boolean refuses.
#[test]
fn record_nonstring_or_nonobject_values_refuse() {
    for pointer in ["/schema", "/measurement_profile_id", "/restore_envelope"] {
        for value in [json!([]), json!(1), json!(true)] {
            let document = with(record(), pointer, value.clone());
            assert_eq!(
                run(&document, &measurement()),
                Err("record shape"),
                "{pointer}={value}"
            );
        }
    }
}

/// T:471-494: a case alias ahead of a key, a case-renamed key, a BOM, a
/// comment or single quotes refuse either input.
#[test]
fn case_aliases_and_loose_json_refuse_both_inputs() {
    let variants = |text: &str| {
        [
            text.replace("\"schema\":", "\"SCHEMA\":\"x\",\"schema\":"),
            text.replace("\"schema\":", "\"SCHEMA\":"),
            format!("\u{feff}{text}"),
            format!("{text} /* not JSON */"),
            text.replace("\"schema\"", "'schema'"),
        ]
    };
    let record_text = compact(&record());
    let line = compact(&measurement());
    for bad in variants(&record_text) {
        assert_eq!(
            generate(bad.as_bytes(), line.as_bytes()),
            Err("record shape"),
            "{bad}"
        );
    }
    for bad in variants(&line) {
        assert_eq!(
            generate(record_text.as_bytes(), bad.as_bytes()),
            Err("measurement shape"),
            "{bad}"
        );
    }
}

/// T:540-543: malformed record JSON, trailing content or an escaped
/// duplicate key refuses, as does (M:87-88) a lone surrogate.
#[test]
fn malformed_record_json_refuses() {
    let original = compact(&record());
    let line = compact(&measurement());
    for bad in [
        String::new(),
        "{".into(),
        "[]".into(),
        "null".into(),
        "{\"schema\":}".into(),
        "{\"schema\":\"x\",}".into(),
        format!("{original}{{}}"),
        original.replace("\"schema\":", "\"\\u0073chema\":\"x\",\"schema\":"),
        original.replace("\"vlite.s8-capacity-record/1\"", "\"\\ud800\""),
    ] {
        assert_eq!(
            generate(bad.as_bytes(), line.as_bytes()),
            Err("record shape"),
            "{bad}"
        );
    }
}

/// T:544-547: invalid UTF-8 record bytes refuse; so does an invalid UTF-8
/// manifest line (M:266-267).
#[test]
fn invalid_utf8_refuses_either_input() {
    let line = compact(&measurement());
    let record_bytes: [u8; 9] = [123, 34, 120, 34, 58, 34, 255, 34, 125];
    assert_eq!(generate(&record_bytes, line.as_bytes()), Err("record UTF8"));
    let mut bad_line = line.into_bytes();
    let at = bad_line.windows(4).position(|w| w == b"ext4").unwrap();
    bad_line[at] = 0xff;
    assert_eq!(
        generate(compact(&record()).as_bytes(), &bad_line),
        Err("measurement UTF8")
    );
}

/// T:424-430: JSON whitespace around the record is admitted, as in the bytes
/// the harness approves; the approval hash itself is the caller's.
#[test]
fn record_whitespace_is_admitted() {
    let padded = format!(" \n{}\n", compact(&record()));
    let line = compact(&measurement());
    let expected = run(&record(), &measurement()).unwrap();
    assert_eq!(generate(padded.as_bytes(), line.as_bytes()), Ok(expected));
}

/// T:338-343 admits `root` and `parent`; T:364-371 (K22) refuses `ancestor`,
/// and the match is exact (M:243).
#[test]
fn measured_directory_is_root_or_parent() {
    for measured in ["root", "parent"] {
        let observed = with(measurement(), "/volume/measured", json!(measured));
        assert!(run(&record(), &observed).is_ok(), "{measured}");
    }
    for measured in ["ancestor", "Root", "PARENT", ""] {
        let observed = with(measurement(), "/volume/measured", json!(measured));
        assert_eq!(
            run(&record(), &observed),
            Err("measured directory"),
            "{measured}"
        );
    }
}

/// T:345-363: the five product names and `0x` + lowercase hex are admitted
/// and carried; anything else refuses (M:238-241).
#[test]
fn filesystem_spellings() {
    for filesystem in [
        "ext4",
        "xfs",
        "tmpfs",
        "overlay",
        "btrfs",
        "0x1234abcd",
        "0x0",
    ] {
        let observed = with(measurement(), "/platform/filesystem", json!(filesystem));
        let output = text(run(&record(), &observed));
        assert!(output.contains(&format!("\"filesystem\":\"{filesystem}\",")));
    }
    for filesystem in [
        "", "EXT4", "0xABC", "0x", "ntfs", "0X123", SENTINEL, "0x12g", " ext4", "ext4 ", "x0x1",
    ] {
        let observed = with(measurement(), "/platform/filesystem", json!(filesystem));
        assert_eq!(
            run(&record(), &observed),
            Err("filesystem spelling"),
            "{filesystem}"
        );
    }
}

/// T:364-371 (K22): a wrong schema, OS or architecture, or a binary hash that
/// is not 64 lowercase hex, refuses (M:230-237). The harness's foreign but
/// well-formed binary hash is its Q1 binding to the image (M:263-265), which
/// the caller owns; the generator carries it (T:803-812 below).
#[test]
fn measurement_schema_platform_and_binary_syntax_refuse() {
    for (pointer, value, reason) in [
        ("/schema", "wrong".to_owned(), "measurement schema"),
        (
            "/platform/os",
            "windows".into(),
            "measurement platform binding",
        ),
        (
            "/platform/os",
            "Linux".into(),
            "measurement platform binding",
        ),
        (
            "/platform/architecture",
            "amd64".into(),
            "measurement platform binding",
        ),
        (
            "/platform/architecture",
            "aarch64".into(),
            "measurement platform binding",
        ),
        ("/platform/binary_sha256", "A".repeat(64), "SHA256 syntax"),
        ("/platform/binary_sha256", "a".repeat(63), "SHA256 syntax"),
        ("/platform/binary_sha256", "a".repeat(65), "SHA256 syntax"),
        ("/platform/binary_sha256", "g".repeat(64), "SHA256 syntax"),
    ] {
        let observed = with(measurement(), pointer, json!(value));
        assert_eq!(run(&record(), &observed), Err(reason), "{pointer}={value}");
    }
}

/// M:249-252: zero total bytes or inodes, or availability above its total,
/// refuses as `volume counts`; availability equal to its total is admitted.
#[test]
fn volume_counts_refuse_zero_totals_and_availability_above_totals() {
    for (total, available) in [
        ("total_bytes", "available_bytes"),
        ("total_inodes", "available_inodes"),
    ] {
        let total = format!("/volume/{total}");
        let available = format!("/volume/{available}");
        let empty = with(with(measurement(), &total, json!(0)), &available, json!(0));
        assert_eq!(run(&record(), &empty), Err("volume counts"), "{total}");
        let count = measurement().pointer(&total).unwrap().as_u64().unwrap();
        let above = with(measurement(), &available, json!(count + 1));
        assert_eq!(run(&record(), &above), Err("volume counts"), "{available}");
        let equal = with(measurement(), &available, json!(count));
        assert!(run(&record(), &equal).is_ok(), "{available}");
    }
}

/// T:372-375: an empty, blank, malformed or multi-line manifest refuses; a
/// CR or LF means the input is not the one line (M:259-260).
#[test]
fn measurement_malformed_or_not_one_line_refuses() {
    let record_text = compact(&record());
    let line = compact(&measurement());
    for (bad, reason) in [
        (String::new(), "measurement line count"),
        ("\r\n".into(), "measurement line count"),
        ("{}".into(), "measurement shape"),
        ("[]".into(), "measurement shape"),
        ("null".into(), "measurement shape"),
        ("{".into(), "measurement shape"),
        ("{\"schema\":}".into(), "measurement shape"),
        ("{\"schema\":\"x\",}".into(), "measurement shape"),
        (format!("{line}\n{line}"), "measurement line count"),
        (format!("noise\n{line}"), "measurement line count"),
        (line.replace("\"ext4\"", "\"\\ud800\""), "measurement shape"),
    ] {
        assert_eq!(
            generate(record_text.as_bytes(), bad.as_bytes()),
            Err(reason),
            "{bad}"
        );
    }
}

/// T:327-337: the measurement hash covers exactly the line's bytes, including
/// whitespace that belongs to the line; a line still carrying the log's
/// terminators or blank lines refuses (M:259-260).
#[test]
fn the_measurement_hash_covers_exactly_the_line() {
    let record_text = compact(&record());
    let line = compact(&measurement());
    for exact in [line.clone(), format!("  {line} "), format!("\t{line}")] {
        let output = text(generate(record_text.as_bytes(), exact.as_bytes()));
        let hash = format!("\"measurement_sha256\":\"{}\",", sha256(exact.as_bytes()));
        assert!(output.contains(&hash), "{exact}");
    }
    for logged in [
        format!("\r\n{line}\r\n\r\n"),
        format!("{line}\n"),
        format!("{line}\r"),
    ] {
        assert_eq!(
            generate(record_text.as_bytes(), logged.as_bytes()),
            Err("measurement line count"),
            "{logged}"
        );
    }
}

/// T:378-392, T:409-412: a manifest field that is missing, null, or repeated
/// after a null refuses, as does an escaped duplicate key or a key repeated
/// with its own valid value (M:136).
#[test]
fn measurement_fields_missing_null_or_repeated_refuse() {
    let record_text = compact(&record());
    let original = compact(&measurement());
    for pointer in MEASUREMENT_FIELDS {
        let value = compact(measurement().pointer(pointer).unwrap());
        for bad in [
            compact(&without(measurement(), pointer)),
            compact(&with(measurement(), pointer, Value::Null)),
            duplicate(&original, pointer, "null"),
            duplicate(&original, pointer, &value),
        ] {
            assert_eq!(
                generate(record_text.as_bytes(), bad.as_bytes()),
                Err("measurement shape"),
                "{bad}"
            );
        }
    }
    let escaped = original.replace("\"schema\":", "\"\\u0073chema\":\"x\",\"schema\":");
    assert_eq!(
        generate(record_text.as_bytes(), escaped.as_bytes()),
        Err("measurement shape")
    );
}

/// T:393-399 (K23): an unknown key in the manifest, its platform or its
/// volume refuses.
#[test]
fn measurement_unknown_keys_refuse() {
    for scope in ["", "/platform", "/volume"] {
        let observed = unknown_key(measurement(), scope);
        assert_eq!(
            run(&record(), &observed),
            Err("measurement shape"),
            "{scope}"
        );
    }
}

/// T:400-408: a manifest string or object given an array, a number or a
/// boolean refuses.
#[test]
fn measurement_nonstring_or_nonobject_values_refuse() {
    for pointer in [
        "/schema",
        "/platform",
        "/volume",
        "/platform/os",
        "/platform/architecture",
        "/platform/filesystem",
        "/platform/binary_sha256",
        "/volume/measured",
    ] {
        for value in [json!([]), json!(1), json!(true)] {
            let observed = with(measurement(), pointer, value.clone());
            assert_eq!(
                run(&record(), &observed),
                Err("measurement shape"),
                "{pointer}={value}"
            );
        }
    }
}

/// T:803-812: the encoder carries the measured filesystem and binary hash.
/// Beyond that vector, a foreign binary hash and a hex filesystem are
/// carried as the whole platform object.
#[test]
fn the_encoder_carries_the_measured_filesystem_and_binary() {
    let observed = with(measurement(), "/platform/filesystem", json!("xfs"));
    let output = text(run(&record(), &observed));
    assert!(output.contains("\"filesystem\":\"xfs\""));
    assert!(output.contains(&format!("\"binary_sha256\":\"{}\"", "a".repeat(64))));
    let observed = with(
        with(measurement(), "/platform/filesystem", json!("0x1234abcd")),
        "/platform/binary_sha256",
        json!("b".repeat(64)),
    );
    let platform = format!(
        "\"platform\":{{\"os\":\"linux\",\"architecture\":\"x86_64\",\"filesystem\":\"0x1234abcd\",\"binary_sha256\":\"{}\"}},",
        "b".repeat(64)
    );
    assert!(text(run(&record(), &observed)).contains(&platform));
}

/// T:813-832: output of exactly 16384 bytes (M:8) is admitted and one byte
/// more refuses. A `0x` spelling has no length bound, so the harness reaches
/// the limit through the manifest's filesystem.
#[test]
fn output_at_the_size_limit_is_admitted_and_one_byte_more_refuses() {
    let limit = 16384;
    let without_filesystem = 620 + APPROVED.len() - GOLDEN.len() - "ext4".len();
    for excess in [0, 1] {
        let filesystem = format!("0x{}", "a".repeat(limit + excess - without_filesystem - 2));
        let observed = with(measurement(), "/platform/filesystem", json!(filesystem));
        let output = run(&record(), &observed);
        if excess == 0 {
            assert_eq!(output.unwrap().len(), limit);
        } else {
            assert_eq!(output, Err("capacity file size"));
        }
    }
}
