use std::collections::{BTreeMap, HashSet};

use brain_index::activity::{Activity, Reported};
use brain_index::files;
use brain_index::items::{
    Counts, End, FLOOD, Key, Line, Outcome, Rev, Run, read_run, take, trace_id,
};
use brain_index::people::{
    Name, Scope, Source as PersonSource, held_names, names_in, note_decline,
};
use brain_index::store::Store;
use brain_index::{HashEmbedder, ITEMS_SHOWN, Query, Scope as Searched, is_gap};
use jiff::Timestamp;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Fixture;
use super::embed::Picky;

const K: [u8; 32] = [7; 32];
fn one(line: &str) -> Line {
    let mut r = read_run(&format!("{line}\n{{\"cursor\":\"c\"}}\n"), &K);
    r.lines.remove(0)
}

#[test]
fn a_run_reads_its_records_and_its_cursor() {
    let run = read_run(
        "{\"id\":\"a\",\"rev\":1,\"at\":null}\n\n{\"id\":\"b\",\"rev\":\"2026-12-07T09:14:00Z\",\"at\":\"2026-12-07T09:14:00Z\"}\n{\"cursor\":\"42\"}\n",
        &K,
    );
    assert_eq!(run.cursor.as_deref(), Some("42"));
    assert_eq!(run.lines.len(), 2);
}

#[test]
fn a_cursor_line_not_last_is_bad_and_a_missing_one_is_none() {
    let run = read_run(
        "{\"cursor\":\"1\"}\n{\"id\":\"a\",\"rev\":1,\"at\":null}\n",
        &K,
    );
    assert_eq!(run.cursor, None);
    assert!(matches!(run.lines[0], Line::Bad { .. }));
}

#[test]
fn an_unknown_field_or_key_kind_says_the_source_is_newer() {
    assert!(matches!(
        one(r#"{"id":"a","rev":1,"at":null,"colour":"red"}"#),
        Line::Newer { .. }
    ));
    assert!(matches!(
        one(r#"{"id":"a","rev":1,"at":null,"about":[{"person":"x"}]}"#),
        Line::Newer { .. }
    ));
}

#[test]
fn bad_values_are_refused_one_by_one() {
    let words61 = vec!["w"; 61].join(" ");
    for line in [
        format!(r#"{{"id":"a","rev":1,"at":null,"gist":"{words61}"}}"#),
        r#"{"id":"a","rev":1,"at":null,"link":"http://x.example/1"}"#.into(),
        format!(r#"{{"id":"a","rev":1,"at":null,"title":"{}"}}"#, "t".repeat(121)),
        r#"{"id":"a","rev":1.5,"at":null}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"measures":[{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{}}]}"#.into(),
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{"name":"e","value":1,"unit":"count","window":"1h","dims":{}}]}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"about":[{"note":"notes/a.md"}]}"#.into(),
    ] {
        assert!(matches!(one(&line), Line::Bad { .. }), "{line}");
    }
    let words60 = vec!["w"; 60].join(" ");
    assert!(matches!(
        one(&format!(
            r#"{{"id":"a","rev":1,"at":null,"gist":"{words60}"}}"#
        )),
        Line::Record(_)
    ));
}

fn dim(v: &str) -> Line {
    one(&format!(
        r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{{"d":"{v}"}}}}]}}"#
    ))
}

#[test]
fn a_dimension_that_looks_like_an_email_is_refused() {
    for v in [
        "ana@shop.example",
        "Ana Ruiz <ana@shop.example>",
        "ana@shop.example.",
        "ana@shop.example ",
        "ana@my-shop.example",
        "ana\u{FF20}shop.example",
    ] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
    }
}

#[test]
fn a_dimension_that_looks_like_a_phone_number_is_refused() {
    for v in [
        "+64 21 555 1234",
        "021 555 1234",
        "(09) 555-1234",
        "555-1234",
        "0215551234",
        "021\u{A0}555\u{A0}1234",
        "555\u{2013}1234",
        "\u{FF15}\u{FF15}\u{FF15}-\u{FF11}\u{FF12}\u{FF13}\u{FF14}",
        "tel:+64215551234",
        "tel:5551234",
        "Call 021 555 1234",
        "(09)5551234",
        "2026-12-07 021 555 1234",
        "021 555 1234 021 555 9999",
        "021 555 1234 1234567890123456",
        "TEL:5551234",
        "Tel:5551234",
        "\u{660}\u{662}\u{661} \u{665}\u{665}\u{665} \u{661}\u{662}\u{663}\u{664}",
    ] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
    }
}

#[test]
fn ordinary_labels_are_kept_as_sent() {
    for v in [
        "1.4.2",
        "1.4.2.3.4.5.6",
        "shop@1.4.2",
        "2026-12-07",
        "2026-12-07T09:00:00Z",
        "20261207",
        "shop",
        "on",
        "Checkout v2",
        "@team",
        "build 20261207",
        "build (20261207)",
        "v1.4.2 on 2026-12-07",
    ] {
        assert!(matches!(dim(v), Line::Record(_)), "{v}");
    }
}

#[test]
fn an_id_a_fence_would_change_is_refused() {
    assert!(matches!(
        one(r#"{"id":"a","rev":1,"at":null}"#),
        Line::Record(_)
    ));
    for id in ["a<b", "a>b", "a\\\"b"] {
        let line = format!(r#"{{"id":"{id}","rev":1,"at":null}}"#);
        assert!(matches!(one(&line), Line::Bad { .. }), "{line}");
    }
}

#[test]
fn a_note_key_is_stored_lower_case() {
    let Line::Record(r) = one(
        r#"{"id":"a","rev":1,"at":null,"about":[{"note":"6F9619FF-8B86-D011-B42D-00C04FC964FF"}]}"#,
    ) else {
        panic!()
    };
    assert_eq!(r.about[0].value(), "6f9619ff-8b86-d011-b42d-00c04fc964ff");
}

#[test]
fn revisions_compare_as_instants() {
    let a = Rev::parse(&json!("2026-12-07T22:14:00+13:00")).unwrap();
    let b = Rev::parse(&json!("2026-12-07T09:14:00Z")).unwrap();
    assert_eq!(a.newer_than(&b), Some(false));
    assert_eq!(b.newer_than(&a), Some(false));
    assert_eq!(Rev::Number(2).newer_than(&Rev::Number(1)), Some(true));
    assert_eq!(Rev::Number(2).newer_than(&b), None);
}

#[test]
fn the_same_record_in_another_key_order_has_the_same_content() {
    let Line::Record(a) = one(r#"{"id":"a","rev":1,"at":null,"title":"t"}"#) else {
        panic!()
    };
    let Line::Record(b) = one(r#"{"title":"t", "at":null,"rev":1,"id":"a"}"#) else {
        panic!()
    };
    assert_eq!(a.content, b.content);
    let Line::Record(c) =
        one(r#"{"id":"a","rev":"2026-12-07T22:14:00+13:00","at":"2026-12-07T22:14:00+13:00"}"#)
    else {
        panic!()
    };
    let Line::Record(d) =
        one(r#"{"id":"a","rev":"2026-12-07T09:14:00Z","at":"2026-12-07T09:14:00Z"}"#)
    else {
        panic!()
    };
    assert_eq!(c.content, d.content);
    let Line::Record(e) = one(
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{"name":"e","value":212,"unit":"count","window":"PT1H","dims":{}}]}"#,
    ) else {
        panic!()
    };
    let Line::Record(f) = one(
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{"name":"e","value":212.0,"unit":"count","window":"PT1H","dims":{}}]}"#,
    ) else {
        panic!()
    };
    assert_eq!(e.content, f.content);
}

#[test]
fn oversized_fields_are_refused() {
    let long = "x".repeat(201);
    assert!(matches!(
        one(&format!(r#"{{"id":"{long}","rev":1,"at":null}}"#)),
        Line::Bad { .. }
    ));
    assert!(matches!(
        one(r#"{"id":"a&b","rev":1,"at":null}"#),
        Line::Bad { .. }
    ));
    assert!(matches!(
        one("{\"id\":\"a\u{202E}b\",\"rev\":1,\"at\":null}"),
        Line::Bad { .. }
    ));
    let keys: Vec<String> = (0..33).map(|i| format!(r#"{{"app":"a{i}"}}"#)).collect();
    assert!(matches!(
        one(&format!(
            r#"{{"id":"a","rev":1,"at":null,"about":[{}]}}"#,
            keys.join(",")
        )),
        Line::Bad { .. }
    ));
    let n = "n".repeat(65);
    assert!(matches!(
        one(&format!(
            r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{{"name":"{n}","value":1,"unit":"count","window":"PT1H","dims":{{}}}}]}}"#
        )),
        Line::Bad { .. }
    ));
    let v = "v".repeat(121);
    assert!(matches!(
        one(&format!(
            r#"{{"id":"a","rev":1,"at":null,"about":[{{"app":"{v}"}}]}}"#
        )),
        Line::Bad { .. }
    ));
    let dims: Vec<String> = (0..17).map(|i| format!(r#""d{i}":"v""#)).collect();
    assert!(matches!(
        one(&format!(
            r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{{{}}}}}]}}"#,
            dims.join(",")
        )),
        Line::Bad { .. }
    ));
}

#[test]
fn one_window_length_is_one_series() {
    let w = |s: &str| match one(&format!(
        r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{{"name":"e","value":1,"unit":"count","window":"{s}","dims":{{}}}}]}}"#
    )) {
        Line::Record(r) => r.measures[0].window.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(w("PT1H"), w("PT60M"));
    assert_ne!(w("PT1H"), w("PT2H"));
    assert_eq!(w("P1D"), w("PT24H"));
}

#[test]
fn a_monthly_window_starts_a_calendar_month_back() {
    let Line::Record(r) = one(
        r#"{"id":"a","rev":1,"at":"2026-03-01T00:00:00Z","measures":[{"name":"s","value":0,"unit":"count","window":"P1M","dims":{}}]}"#,
    ) else {
        panic!()
    };
    assert_eq!(r.measures[0].start.to_string(), "2026-02-01T00:00:00Z");
}

fn measured(m: &str) -> Line {
    one(&format!(
        r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{m}]}}"#
    ))
}

#[test]
fn more_bad_values_are_refused_one_by_one() {
    let lines = [
        "[1]".to_string(),
        "not json".into(),
        r#"{"id":"","rev":1,"at":null}"#.into(),
        r#"{"rev":1,"at":null}"#.into(),
        r#"{"id":"a\u0007b","rev":1,"at":null}"#.into(),
        r#"{"id":"a","at":null}"#.into(),
        r#"{"id":"a","rev":1}"#.into(),
        r#"{"id":"a","rev":1,"at":"yesterday"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"title":5}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"link":"https:///x"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"link":"https://"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"link":"https://x.example/a b"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"link":"https://x.example/\u0007"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"gone":"yes"}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"about":{"app":"shop"}}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"about":[{"app":"shop","flag":"x"}]}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"about":[{"app":1}]}"#.into(),
        r#"{"id":"a","rev":1,"at":null,"measures":{}}"#.into(),
    ];
    let measures = [
        r#"1"#.to_string(),
        r#"{"value":1,"unit":"count","window":"PT1H","dims":{}}"#.into(),
        r#"{"name":"e","value":1,"window":"PT1H","dims":{}}"#.into(),
        format!(
            r#"{{"name":"e","value":1,"unit":"{}","window":"PT1H","dims":{{}}}}"#,
            "u".repeat(65)
        ),
        r#"{"name":"e","value":"1","unit":"count","window":"PT1H","dims":{}}"#.into(),
        r#"{"name":"e","value":1,"unit":"count","window":"PT0S","dims":{}}"#.into(),
        r#"{"name":"e","value":1,"unit":"count","window":"P19998Y","dims":{}}"#.into(),
        r#"{"name":"e","value":1,"unit":"count","window":"PT1H"}"#.into(),
        r#"{"name":"e","value":1,"unit":"count","window":"PT1H","dims":[]}"#.into(),
        format!(
            r#"{{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{{"{}":"v"}}}}"#,
            "d".repeat(65)
        ),
        r#"{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{"d":1}}"#.into(),
        format!(
            r#"{{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{{"d":"{}"}}}}"#,
            "v".repeat(121)
        ),
    ];
    for line in lines {
        assert!(matches!(one(&line), Line::Bad { .. }), "{line}");
    }
    for m in measures {
        assert!(matches!(measured(&m), Line::Bad { .. }), "{m}");
    }
}

#[test]
fn a_cursor_that_is_not_text_is_bad() {
    let run = read_run("{\"id\":\"a\",\"rev\":1,\"at\":null}\n{\"cursor\":5}\n", &K);
    assert_eq!(run.cursor, None);
    assert!(matches!(run.lines[1], Line::Bad { line: 2, .. }));
}

#[test]
fn an_unknown_measure_field_says_the_source_is_newer_before_a_bad_value() {
    assert!(matches!(
        measured(
            r#"{"name":"e","value":1,"unit":"count","window":"PT1H","dims":{},"colour":"red"}"#
        ),
        Line::Newer { .. }
    ));
    assert!(matches!(
        one(r#"{"id":"","rev":1,"at":null,"about":[{"person":"x"}]}"#),
        Line::Newer { .. }
    ));
    assert!(matches!(
        one(r#"{"id":"a","rev":1,"at":null,"cursor":"c"}"#),
        Line::Newer { .. }
    ));
}

#[test]
fn a_record_is_read_as_sent() {
    let Line::Record(r) = one(
        r#"{"id":"a","rev":3,"at":"2026-12-07T10:00:00+01:00","title":"t","gist":"g","link":"https://x.example/1","about":[{"app":"shop"}],"measures":[{"name":"e","value":2.5,"unit":"count","window":"PT1H","dims":{"d":"v"}}],"no_ai":true,"gone":true}"#,
    ) else {
        panic!()
    };
    assert_eq!((r.id.as_str(), r.rev), ("a", Rev::Number(3)));
    assert_eq!(r.at.unwrap().to_string(), "2026-12-07T09:00:00Z");
    assert_eq!(
        (r.title.as_deref(), r.gist.as_deref(), r.link.as_deref()),
        (Some("t"), Some("g"), Some("https://x.example/1"))
    );
    assert_eq!((r.about[0].kind(), r.about[0].value()), ("app", "shop"));
    let m = &r.measures[0];
    assert_eq!(
        (m.name.as_str(), m.value, m.unit.as_str(), m.window.as_str()),
        ("e", 2.5, "count", "PT3600S")
    );
    assert_eq!(
        (m.start.to_string(), m.end.to_string()),
        ("2026-12-07T08:00:00Z".into(), "2026-12-07T09:00:00Z".into())
    );
    assert_eq!(m.dims.get("d").map(String::as_str), Some("v"));
    assert!(r.no_ai && r.gone);
}

#[test]
fn a_changed_record_has_another_content() {
    let content = |line: &str| match one(line) {
        Line::Record(r) => r.content,
        other => panic!("{other:?}"),
    };
    let a = content(r#"{"id":"a","rev":1,"at":null,"title":"t"}"#);
    assert_ne!(a, content(r#"{"id":"a","rev":1,"at":null,"title":"u"}"#));
    assert_ne!(
        a,
        read_run(
            "{\"id\":\"a\",\"rev\":1,\"at\":null,\"title\":\"t\"}\n",
            &[8; 32]
        )
        .lines
        .into_iter()
        .map(|l| match l {
            Line::Record(r) => r.content,
            other => panic!("{other:?}"),
        })
        .next()
        .unwrap()
    );
    let big = |v: &str| {
        content(&format!(
            r#"{{"id":"a","rev":1,"at":"2026-12-07T09:00:00Z","measures":[{{"name":"e","value":{v},"unit":"count","window":"PT1H","dims":{{}}}}]}}"#
        ))
    };
    assert_ne!(big("1e20"), big("1e30"));
    assert_ne!(big("2.5"), big("2"));
}

#[test]
fn labels_at_the_edges_of_the_rules() {
    for v in [
        "@shop.example",
        "a@b.c",
        "shop@1.4.20",
        "555-123",
        "+1234567890123456",
        "shop@1.4.2.",
    ] {
        assert!(matches!(dim(v), Line::Record(_)), "{v}");
    }
    for v in [
        "a@b@shop.example",
        "+6421555",
        "2026-12-0",
        "(09)-55-51234",
        "0(9)-55-51234",
    ] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
    }
}

/// The first `len` characters of the hex of the SHA-256 of `i`: a stand-in for a commit hash, 40
/// characters as git gives it and 12 as a release is often named.
fn commit_hash(i: u32, len: usize) -> String {
    let hex: String = Sha256::digest(i.to_string())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex[..len].to_owned()
}

/// A hash holds runs of digits between its letters, a run of 9 to 15 in 17% of full ones, and a
/// release named by one is no customer's number. Only a hash with no letter at all is digits and
/// no more, which is what a phone number is: 9 of these 2,000 12-character hashes.
#[test]
fn a_commit_hash_is_no_phone_number() {
    let mut digits_only = 0;
    for i in 0..2_000 {
        for len in [40, 12] {
            let hash = commit_hash(i, len);
            let no_letter = hash.bytes().all(|b| b.is_ascii_digit());
            digits_only += usize::from(no_letter);
            assert_eq!(matches!(dim(&hash), Line::Bad { .. }), no_letter, "{hash}");
        }
    }
    assert_eq!(digits_only, 9);
}

/// A UUID of the version `version`, from the hash of `i`: hex groups of 8, 4, 4, 4 and 12, the
/// third opening with the version and the fourth with a variant from 8 to b.
fn uuid(i: u32, version: char) -> String {
    let hex = commit_hash(i, 32);
    let variant = ['8', '9', 'a', 'b'][usize::from(hex.as_bytes()[15] % 4)];
    format!(
        "{}-{}-{version}{}-{variant}{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..15],
        &hex[16..19],
        &hex[19..31]
    )
}

/// A UUID is hex in groups a hyphen joins, and two of its all-digit groups side by side
/// ("-7123-8123-") hold digits and a separator as a number does: 7% of UUIDs.
#[test]
fn a_uuid_is_no_phone_number() {
    for i in 0..10_000 {
        for version in ['4', '7'] {
            let uuid = uuid(i, version);
            assert!(matches!(dim(&uuid), Line::Record(_)), "{uuid}");
        }
    }
    for i in 0..2_000 {
        let uuid = uuid(i, '4').to_uppercase();
        assert!(matches!(dim(&uuid), Line::Record(_)), "{uuid}");
    }
}

/// A hash is one token of hex digits, and a UUID is hex groups of 8, 4, 4, 4 and 12: any other
/// word, hex-spelled or not, joined to a number by a hyphen, a space, a sign or a bracket, or
/// written into it, leaves the number a number.
#[test]
fn a_hex_word_joined_to_a_number_is_a_number() {
    for v in [
        "dad-021-555-1234",
        "DAD-021-555-1234",
        "bad-0215551234",
        "ace-0215551234",
        "021-555-1234-fe",
        "+64-21-555-1234-ab",
        "021 555 1234-be",
        "tel:021-555-1234-dd",
        "(021) 555 1234 fed",
        "dad 0215551234",
        "0215551234fax",
        "0215551234ext",
        "tel0215551234",
        "phone0215551234",
        "phone-021-555-1234",
        "mobile-0215551234",
        "tel-0215551234",
        // Hex groups of other lengths than 8, 4, 4, 4 and 12, or with a word before them, are not a
        // UUID: their digit groups side by side are digits and a separator.
        "0195f2e0-7123-8123-123456789012ab",
        "195f2e0-7123-8123-9abc-123456789abc",
        "dad-0195f2e0-7123-8123-9abc-123456789abc",
        // The shape of a UUID with a character that is not hex in it is no UUID.
        "0195f2e0-7123-8123-9abc-12345678901g",
    ] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
    }
}

/// A run of digits is no phone number when a letter a to f touches it, in either case, and is one
/// when only a space, a sign or a letter past f does.
#[test]
fn a_run_of_digits_is_no_phone_number_beside_a_hex_letter_only() {
    for v in [
        "786850123f",
        "f786850123",
        "786850123F",
        "shop@3f786850123fdab836ed7e6dc881de23001bc4a2",
        "v1.4.2-3f786850123fdab",
        "release-786850123f",
        // A token of hex digits is a hash whatever digits it holds: this is one of 11 characters.
        "0215551234f",
    ] {
        assert!(matches!(dim(v), Line::Record(_)), "{v}");
    }
    for v in [
        "+64 21 555 1234",
        "021 555 0199",
        "123456789",
        "123456789012345",
        "786850123g",
        "ab 786850123",
        "786850123 ab",
        "fax 021 555 1234",
        "Dec: 0215551234",
    ] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
    }
}

/// Where a record says a text of its own, each as one function that puts `v` there.
type Place = (&'static str, fn(&mut Value, &str));
const PLACES: [Place; 8] = [
    ("id", |r, v| r["id"] = json!(v)),
    ("key", |r, v| r["about"] = json!([{"app": v}])),
    ("title", |r, v| r["title"] = json!(v)),
    ("gist", |r, v| r["gist"] = json!(v)),
    ("measure name", |r, v| r["measures"][0]["name"] = json!(v)),
    ("measure unit", |r, v| r["measures"][0]["unit"] = json!(v)),
    ("dimension name", |r, v| {
        r["measures"][0]["dims"] = json!({ v: "x" })
    }),
    ("dimension value", |r, v| {
        r["measures"][0]["dims"] = json!({ "d": v })
    }),
];

/// A record of the id `id` with one measure, whose text in `put`'s place is `v`.
fn saying(id: &str, put: fn(&mut Value, &str), v: &str) -> Value {
    let mut r = json!({"id": id, "rev": 1, "at": "2026-12-07T09:00:00Z",
        "measures": [{"name": "e", "value": 1, "unit": "count", "window": "PT1H", "dims": {}}]});
    put(&mut r, v);
    r
}

const EMAILS: [&str; 2] = ["ana@customer.example", "Ana <ana@customer.example>"];
const PHONES: [&str; 4] = [
    "+64 21 555 0199",
    "021 555 0199",
    "0215550199",
    "\u{FF10}\u{FF12}\u{FF11} \u{FF15}\u{FF15}\u{FF15} \u{FF11}\u{FF12}\u{FF13}\u{FF14}",
];

/// A record is refused for what its id, keys and measures say; an id is held to the email rule
/// alone. Its title and gist are judged where it is taken, since only a source that keeps them has
/// anything to refuse.
#[test]
fn an_email_or_a_phone_number_is_refused_in_every_label_of_a_record() {
    for (place, put) in PLACES {
        let words = matches!(place, "title" | "gist");
        for (v, refused) in EMAILS
            .into_iter()
            .map(|v| (v, !words))
            .chain(PHONES.into_iter().map(|v| (v, !words && place != "id")))
        {
            let line = saying(place, put, v).to_string();
            assert_eq!(
                matches!(one(&line), Line::Bad { .. }),
                refused,
                "{place}: {v}"
            );
        }
    }
}

#[test]
fn a_numeric_id_is_an_ordinary_id_and_an_email_is_not() {
    for id in [
        "4012345678",
        "1733587200000",
        "021 555 0199",
        "+64 21 555 0199",
    ] {
        let line = saying(id, PLACES[0].1, id).to_string();
        assert!(matches!(one(&line), Line::Record(_)), "{id}");
    }
    let line = saying("a", PLACES[0].1, "ana@customer.example").to_string();
    assert!(matches!(one(&line), Line::Bad { .. }));
}

/// Words a source keeps cannot hold an email or a phone number. A personal source's, and a gone
/// record's, are dropped on arrival whatever they hold, so they cost the record nothing.
#[test]
fn a_title_or_gist_with_an_email_or_a_phone_number_is_refused_only_where_it_is_kept() {
    let f = Feeds::new();
    let shop = f.add("shop", false);
    let mine = f.add("mine", true);
    for (place, put) in PLACES
        .into_iter()
        .filter(|(place, _)| matches!(*place, "title" | "gist"))
    {
        for (n, v) in EMAILS.into_iter().chain(PHONES).enumerate() {
            let id = format!("{place}-{n}");
            let kept = f.take(shop, &[saying(&id, put, v)]);
            assert_eq!((kept.taken, kept.refused), (0, 1), "{place}: {v}");
            let dropped = f.take(mine, &[saying(&id, put, v)]);
            assert_eq!((dropped.taken, dropped.refused), (1, 0), "{place}: {v}");
            let mut gone = saying(&format!("{id}-gone"), put, v);
            gone["gone"] = json!(true);
            let dropped = f.take(shop, &[gone]);
            assert_eq!((dropped.taken, dropped.refused), (1, 0), "{place}: {v}");
        }
    }
    // None of it is in the store: the personal source and the gone records dropped their words.
    assert_eq!(
        f.count("SELECT count(*) FROM items WHERE title IS NOT NULL OR gist IS NOT NULL"),
        0
    );
}

#[test]
fn ordinary_texts_are_kept_as_sent_in_every_place() {
    for (place, put) in PLACES {
        for v in [
            "shop",
            "1.4.2",
            "shop@1.4.2",
            "Checkout v2",
            "3 events, 2 users, level error.",
            "20261207",
            "2026-12-07",
            "3f786850123fdab836ed7e6dc881de23001bc4a2",
            "Ana Ruiz",
        ] {
            let line = saying(place, put, v).to_string();
            assert!(matches!(one(&line), Line::Record(_)), "{place}: {v}");
        }
    }
}

#[test]
fn a_no_ai_that_is_not_a_boolean_is_bad() {
    for v in [r#""yes""#, "1", "null"] {
        let line = format!(r#"{{"id":"a","rev":1,"at":null,"no_ai":{v}}}"#);
        assert!(matches!(one(&line), Line::Bad { .. }), "{line}");
    }
}

#[test]
fn a_large_integer_keeps_its_own_content() {
    let content = |rev: &str| match one(&format!(r#"{{"id":"a","rev":{rev},"at":null}}"#)) {
        Line::Record(r) => r.content,
        other => panic!("{other:?}"),
    };
    assert_ne!(content("9007199254740993"), content("9007199254740992"));
}

#[test]
fn a_time_that_is_not_rfc_3339_is_bad() {
    let kept: Vec<&str> = [
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:14Z"}"#,
        r#"{"id":"a","rev":1,"at":"2026-12-07 09:14:00Z"}"#,
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:14:00Z[UTC]"}"#,
        r#"{"id":"a","rev":1,"at":"2026-12-07T09:14:00.Z"}"#,
        r#"{"id":"a","rev":"2026-12-07T09:14Z","at":null}"#,
        r#"{"id":"a","rev":"2026-12-07 09:14:00Z","at":null}"#,
    ]
    .into_iter()
    .filter(|line| !matches!(one(line), Line::Bad { .. }))
    .collect();
    assert!(kept.is_empty(), "{kept:?}");
    for line in [
        r#"{"id":"a","rev":"2026-12-07T09:14:00.5+13:00","at":"2026-12-07T09:14:00.123456789-05:30"}"#,
        r#"{"id":"a","rev":"2026-12-07t09:14:00z","at":"2026-12-07T09:14:00+00:00"}"#,
    ] {
        assert!(matches!(one(line), Line::Record(_)), "{line}");
    }
}

#[test]
fn a_link_needs_a_host() {
    let kept: Vec<&str> = ["https://:443/", "https://@/", "https://user@:443/a"]
        .into_iter()
        .filter(|link| {
            !matches!(
                one(&format!(
                    r#"{{"id":"a","rev":1,"at":null,"link":"{link}"}}"#
                )),
                Line::Bad { .. }
            )
        })
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
    assert!(matches!(
        one(r#"{"id":"a","rev":1,"at":null,"link":"https://user@x.example:443/a"}"#),
        Line::Record(_)
    ));
}

#[test]
fn a_bad_line_after_a_blank_one_names_its_own_line() {
    let run = read_run("{\"id\":\"a\",\"rev\":1,\"at\":null}\n\nnot json\n", &K);
    assert!(
        matches!(run.lines[1], Line::Bad { line: 3, .. }),
        "{:?}",
        run.lines[1]
    );
}

const NOW: &str = "2026-12-08T12:00:00Z";
const VERSION: &str = "9.9.9";

struct Feeds {
    data: tempfile::TempDir,
    store: Store,
}

type Row = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

type FeedRow = (
    Option<String>,
    i64,
    i64,
    Option<String>,
    Option<String>,
    bool,
);

impl Feeds {
    fn new() -> Feeds {
        let data = tempfile::tempdir().unwrap();
        super::make(data.path());
        let store = Store::open(data.path()).unwrap();
        Feeds { data, store }
    }

    fn add(&self, name: &str, personal: bool) -> i64 {
        self.store
            .add_feed(name, &["true".into()], 15, personal, time(NOW))
            .unwrap()
    }

    fn run(&self, records: &[Value], cursor: Option<&str>) -> Run {
        let mut out: String = records.iter().map(|r| format!("{r}\n")).collect();
        if let Some(c) = cursor {
            out += &format!("{}\n", json!({ "cursor": c }));
        }
        read_run(&out, &self.store.item_key().unwrap())
    }

    /// Takes `ran` into `feed` from the cursor it holds.
    fn take_ran(&self, feed: i64, ran: Result<Run, End>) -> Outcome {
        let held = self.feed_row(feed).0;
        take(&self.store, feed, held.as_deref(), ran, VERSION, time(NOW))
            .unwrap()
            .expect("the feed and its cursor are held")
    }

    fn take(&self, feed: i64, records: &[Value]) -> Counts {
        self.take_at(feed, records, NOW)
    }

    /// Takes `records` with the cursor one past the held one, counting from 0.
    fn take_at(&self, feed: i64, records: &[Value], now: &str) -> Counts {
        let held = self.feed_row(feed).0;
        let cursor = (held.as_ref().map_or(0, |c| c.parse::<i64>().unwrap()) + 1).to_string();
        let ran = Ok(self.run(records, Some(&cursor)));
        match take(&self.store, feed, held.as_deref(), ran, VERSION, time(now)) {
            Ok(Some(Outcome::Taken(counts))) => counts,
            other => panic!("{other:?}"),
        }
    }

    fn sql(&self) -> Connection {
        Connection::open(self.data.path().join(files::STORE)).unwrap()
    }

    fn count(&self, query: &str) -> i64 {
        self.sql().query_row(query, [], |r| r.get(0)).unwrap()
    }

    /// What the store keeps on disk, its WAL included.
    fn on_disk(&self) -> String {
        let mut on_disk = Vec::new();
        for entry in std::fs::read_dir(self.data.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.to_string_lossy().contains(files::STORE) {
                on_disk.extend(std::fs::read(path).unwrap());
            }
        }
        String::from_utf8_lossy(&on_disk).into_owned()
    }

    /// The cursor, how many items the feed holds, failed runs, the last end, held_newer and
    /// flooded.
    fn feed_row(&self, feed: i64) -> FeedRow {
        self.sql()
            .query_row(
                "SELECT cursor, (SELECT count(*) FROM items WHERE feed = ?1), failed_runs,
                        last_end, held_newer, flooded FROM feeds WHERE id = ?1",
                [feed],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap()
    }

    /// Each item's source id, rev, at, title, gist and link.
    fn items(&self) -> Vec<Row> {
        self.sql()
            .prepare("SELECT source_id, rev, at, title, gist, link FROM items ORDER BY source_id")
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// `id` as a personal source keeps it: hashed with the store's items key.
    fn hashed(&self, id: &str) -> String {
        Sha256::new()
            .chain_update(self.store.item_key().unwrap())
            .chain_update(id)
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Each point's window, window end and value.
    fn points(&self) -> Vec<(String, String, f64)> {
        self.sql()
            .prepare(
                "SELECT window, window_end, value FROM item_measures ORDER BY window, window_end",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

fn time(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn rec(id: &str, rev: i64, title: &str) -> Value {
    json!({"id": id, "rev": rev, "at": "2026-12-07T09:00:00Z", "title": title})
}

fn taken(n: usize) -> Counts {
    Counts {
        taken: n,
        unchanged: 0,
        refused: 0,
        points_refused: 0,
        flood: false,
    }
}

#[test]
fn the_same_run_twice_and_reversed_leaves_the_same_items() {
    let recs = [rec("a", 1, "one"), rec("b", 4, "two"), rec("c", 2, "three")];
    let f = Feeds::new();
    let feed = f.add("errors", false);
    assert_eq!(f.take(feed, &recs), taken(3));
    assert_eq!(
        f.take(feed, &recs),
        Counts {
            unchanged: 3,
            ..taken(0)
        }
    );
    let g = Feeds::new();
    g.add("other", false);
    let reversed: Vec<Value> = recs.iter().rev().cloned().collect();
    let feed = g.add("errors", false);
    assert_eq!(g.take(feed, &reversed), taken(3));
    let short = |rows: Vec<Row>| -> Vec<_> {
        rows.into_iter()
            .map(|(id, rev, at, title, ..)| (id, rev, at, title))
            .collect()
    };
    assert_eq!(short(f.items()), short(g.items()));
}

#[test]
fn a_higher_rev_replaces_and_a_lower_one_is_refused() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let gist = |rev: i64, gist: &str| json!({"id": "a", "rev": rev, "at": null, "gist": gist});
    assert_eq!(f.take(feed, &[gist(1, "old")]), taken(1));
    assert_eq!(f.take(feed, &[gist(2, "new")]), taken(1));
    assert_eq!(f.take(feed, &[gist(1, "old")]).refused, 1);
    assert_eq!(f.take(feed, &[gist(2, "new")]).unchanged, 1);
    assert_eq!(f.items()[0].4.as_deref(), Some("new"));
    assert_eq!(f.items()[0].1, "2");
    assert_eq!(f.count("SELECT count(*) FROM items WHERE gist = 'old'"), 0);
}

#[test]
fn the_held_rev_with_other_content_is_refused() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "first")]);
    let counts = f.take(feed, &[rec("a", 1, "second")]);
    assert_eq!((counts.refused, counts.taken, counts.unchanged), (1, 0, 0));
    assert_eq!(f.items()[0].3.as_deref(), Some("first"));
}

#[test]
fn a_rev_of_another_kind_is_refused() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "first")]);
    let later = json!({"id": "a", "rev": "2026-12-08T09:00:00Z", "at": null, "title": "second"});
    assert_eq!(f.take(feed, &[later]).refused, 1);
    assert_eq!(f.items()[0].3.as_deref(), Some("first"));
}

#[test]
fn a_gone_record_keeps_its_date_and_loses_its_words() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let full = |id: &str| {
        json!({"id": id, "rev": 1, "at": "2026-12-07T09:00:00Z", "title": "t", "gist": "g",
               "link": "https://errors.example.com/1"})
    };
    f.take(feed, &[full("x"), full("y")]);
    let gone = |id: &str, rev: i64| {
        json!({"id": id, "rev": rev, "at": "2026-12-08T09:00:00Z", "gone": true, "title": "deleted",
               "gist": "removed", "link": "https://errors.example.com/1"})
    };
    assert_eq!(f.take(feed, &[gone("x", 2)]), taken(1));
    assert_eq!(f.take(feed, &[gone("y", 1)]).refused, 1);
    assert_eq!(
        f.items(),
        [
            (
                "x".into(),
                "2".into(),
                Some("2026-12-07T09:00:00Z".into()),
                None,
                None,
                None
            ),
            (
                "y".into(),
                "1".into(),
                Some("2026-12-07T09:00:00Z".into()),
                Some("t".into()),
                Some("g".into()),
                Some("https://errors.example.com/1".into())
            ),
        ]
    );
    assert_eq!(f.count("SELECT count(*) FROM items WHERE gone"), 1);
}

#[test]
fn the_same_instant_in_another_offset_is_unchanged() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let at = |t: &str| json!({"id": "a", "rev": t, "at": t, "title": "t"});
    f.take(feed, &[at("2026-12-08T01:00:00+13:00")]);
    assert_eq!(
        f.take(feed, &[at("2026-12-07T12:00:00Z")]),
        Counts {
            unchanged: 1,
            ..taken(0)
        }
    );
}

#[test]
fn a_failed_run_keeps_the_cursor_and_counts() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "t")]);
    let two = [rec("b", 1, "t"), rec("c", 1, "t")];
    for (ran, end) in [
        (Err(End::TimedOut), End::TimedOut),
        (Ok(f.run(&two, None)), End::NoCursor),
        (Err(End::Exit(1)), End::Exit(1)),
    ] {
        assert_eq!(f.take_ran(feed, ran), Outcome::Failed(end));
    }
    assert_eq!(
        f.feed_row(feed),
        (
            Some("1".into()),
            1,
            3,
            Some("exit code 1".into()),
            None,
            false
        )
    );
    f.take(feed, &two);
    assert_eq!(
        f.feed_row(feed),
        (
            Some("2".into()),
            3,
            0,
            Some("exit code 1".into()),
            None,
            false
        )
    );
}

#[test]
fn a_newer_line_holds_the_whole_run() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "t")]);
    let lines = [
        rec("b", 1, "t"),
        json!({"id": "n", "rev": 1, "at": null, "colour": "red"}),
        rec("c", 1, "t"),
    ];
    assert_eq!(
        f.take_ran(feed, Ok(f.run(&lines, Some("2")))),
        Outcome::HeldNewer("field colour".into())
    );
    assert_eq!(
        f.feed_row(feed),
        (Some("1".into()), 1, 0, None, Some(VERSION.into()), false)
    );
    f.take(feed, &[rec("b", 1, "t")]);
    assert_eq!(f.feed_row(feed).4, None);
}

#[test]
fn a_personal_source_keeps_no_words_or_plain_ids() {
    let f = Feeds::new();
    let feed = f.add("orders", true);
    assert!(f.store.feed("orders").unwrap().unwrap().personal);
    let order = |rev: i64| {
        json!({"id": "order-7", "rev": rev, "at": "2026-12-07T09:00:00Z", "title": "Order for Ana",
               "gist": "Ana ordered", "link": "https://shop.example.com/orders/7",
               "about": [{"company": "example.com"}]})
    };
    f.take(feed, &[order(1)]);
    f.take(feed, &[order(2)]);
    assert_eq!(
        f.items(),
        [(
            f.hashed("order-7"),
            "2".into(),
            Some("2026-12-07T09:00:00Z".into()),
            None,
            None,
            None
        )]
    );
    assert_eq!(f.count("SELECT count(*) FROM item_keys"), 1);
}

fn point(rev: i64, at: &str, window: &str, value: f64) -> Value {
    json!({"id": "h", "rev": rev, "at": at,
           "measures": [{"name": "errors", "value": value, "unit": "count", "window": window, "dims": {"app": "shop"}}]})
}

#[test]
fn points_are_kept_through_revisions_and_overlaps_refused() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    for (rev, at, value) in [
        (1, "2026-12-07T10:00:00Z", 1.0),
        (2, "2026-12-07T11:00:00Z", 2.0),
        (3, "2026-12-07T12:00:00Z", 3.0),
    ] {
        assert_eq!(f.take(feed, &[point(rev, at, "PT1H", value)]), taken(1));
    }
    assert_eq!(
        f.take(feed, &[point(4, "2026-12-07T10:30:00Z", "PT1H", 9.0)]),
        Counts {
            points_refused: 1,
            ..taken(1)
        }
    );
    f.take(feed, &[point(5, "2026-12-07T12:00:00Z", "PT2H", 5.0)]);
    f.take(feed, &[point(6, "2026-12-07T09:00:00Z", "PT1H", 0.5)]);
    let mut other = point(1, "2026-12-07T12:00:00Z", "PT1H", 99.0);
    other["id"] = "k".into();
    f.take(feed, &[other]);
    let hour = |end: &str, v: f64| ("PT3600S".to_string(), end.to_string(), v);
    assert_eq!(
        f.points(),
        [
            hour("2026-12-07T09:00:00Z", 0.5),
            hour("2026-12-07T10:00:00Z", 1.0),
            hour("2026-12-07T11:00:00Z", 2.0),
            hour("2026-12-07T12:00:00Z", 3.0),
            ("PT7200S".into(), "2026-12-07T12:00:00Z".into(), 5.0),
        ]
    );
}

#[test]
fn points_of_two_series_are_kept_apart() {
    let f = Feeds::new();
    let errors = f.add("errors", false);
    let second = f.add("second", false);
    let at = "2026-12-07T12:00:00Z";
    let mut admin = point(1, at, "PT1H", 2.0);
    admin["id"] = "admin".into();
    admin["measures"][0]["dims"] = json!({"app": "admin"});
    let mut crashes = point(1, at, "PT1H", 3.0);
    crashes["id"] = "crashes".into();
    crashes["measures"][0]["name"] = "crashes".into();
    for (feed, p) in [
        (errors, point(1, at, "PT1H", 1.0)),
        (errors, admin),
        (errors, crashes),
        (second, point(1, at, "PT1H", 4.0)),
    ] {
        assert_eq!(f.take(feed, &[p]), taken(1));
    }
    assert_eq!(f.count("SELECT count(*) FROM item_measures"), 4);
}

#[test]
fn a_point_from_a_higher_rev_takes_its_value() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[point(3, "2026-12-07T12:00:00Z", "PT1H", 3.0)]);
    let mut other = point(4, "2026-12-07T12:00:00Z", "PT1H", 4.0);
    other["id"] = "k".into();
    f.take(feed, &[other]);
    assert_eq!(
        f.points(),
        [("PT3600S".into(), "2026-12-07T12:00:00Z".into(), 4.0)]
    );
    assert_eq!(
        f.count("SELECT count(*) FROM item_measures WHERE rev = '4'"),
        1
    );
}

#[test]
fn two_feeds_may_hold_one_id() {
    let f = Feeds::new();
    let one = f.add("errors", false);
    let two = f.add("crashes", false);
    assert_eq!(f.store.feed("crashes").unwrap().unwrap().id, two);
    assert!(f.store.feed("absent").unwrap().is_none());
    assert_eq!(f.take(one, &[rec("a", 1, "t")]), taken(1));
    assert_eq!(f.take(two, &[rec("a", 1, "t")]), taken(1));
    assert_eq!(
        f.count("SELECT count(*) FROM items WHERE source_id = 'a'"),
        2
    );
}

#[test]
fn a_record_decline_drops_the_words_on_arrival() {
    let f = Feeds::new();
    let feed = f.add("calls", false);
    for name in ["Ana Ruiz", "Al"] {
        note_decline(
            &f.store,
            &[Name::new(name).unwrap()],
            Scope::Record,
            PersonSource::Told,
            "test",
            time(NOW),
        )
        .unwrap();
    }
    let words = |id: &str, title: &str, gist: &str| {
        json!({"id": id, "rev": 1, "at": "2026-12-07T09:00:00Z", "title": title, "gist": gist,
               "about": [{"app": "phone"}],
               "measures": [{"name": "minutes", "value": 30, "unit": "min", "window": "PT1H", "dims": {}}]})
    };
    f.take(
        feed,
        &[
            words("1", "Weekly", "Call with Ana Ruiz."),
            words("2", "Weekly", "Al called"),
            words("3", "ana-ruiz follow up", "Notes"),
            words("4", "Weekly", "total costs"),
        ],
    );
    let kept: Vec<_> = f
        .items()
        .into_iter()
        .map(|(id, _, _, title, gist, _)| (id, title, gist))
        .collect();
    assert_eq!(
        kept,
        [
            ("1".into(), None, None),
            ("2".into(), None, None),
            ("3".into(), None, None),
            (
                "4".into(),
                Some("Weekly".into()),
                Some("total costs".into())
            ),
        ]
    );
    assert_eq!(f.count("SELECT count(*) FROM item_keys"), 4);
    assert_eq!(f.count("SELECT count(*) FROM item_measures"), 1);
}

/// A record that names, in a text that is no words, someone who said no to being recorded is
/// refused whole: brain cannot keep its id, keys or measures without keeping the name. Its title
/// and gist are dropped, and the rest of the record stays.
#[test]
fn a_record_decline_refuses_a_record_naming_the_person_anywhere_but_in_words() {
    let f = Feeds::new();
    let feed = f.add("calls", false);
    let personal = f.add("mine", true);
    note_decline(
        &f.store,
        &[Name::new("Ana Ruiz").unwrap()],
        Scope::Record,
        PersonSource::Told,
        "test",
        time(NOW),
    )
    .unwrap();
    for (place, put) in PLACES {
        let words = matches!(place, "title" | "gist");
        // A name found through what folding drops, as a decline is.
        for (n, who) in ["Ana Ruiz", "ana-ruiz", "A\u{200b}na Ruiz"]
            .into_iter()
            .enumerate()
        {
            if place == "id" && who.contains('\u{200b}') {
                continue;
            }
            for feed in [feed, personal] {
                let counts = f.take(feed, &[saying(&format!("{place}-{n}"), put, who)]);
                let want = if words { (1, 0) } else { (0, 1) };
                assert_eq!((counts.taken, counts.refused), want, "{place}: {who}");
            }
        }
        let counts = f.take(feed, &[saying(&format!("{place}-ok"), put, "Ana Lopez")]);
        assert_eq!((counts.taken, counts.refused), (1, 0), "{place}");
    }
    // What a record that names her may not keep is nowhere in what the store holds of items.
    assert_eq!(
        f.count(
            "SELECT (SELECT count(*) FROM items WHERE source_id LIKE '%uiz%'
                        OR title LIKE '%uiz%' OR gist LIKE '%uiz%')
                  + (SELECT count(*) FROM item_keys WHERE value LIKE '%uiz%')
                  + (SELECT count(*) FROM item_measures
                     WHERE name LIKE '%uiz%' OR unit LIKE '%uiz%' OR dims LIKE '%uiz%')"
        ),
        0
    );
}

#[test]
fn a_decline_record_that_cannot_be_read_keeps_nothing_of_a_run_naming_it_in_a_label() {
    let f = Feeds::new();
    let feed = f.add("calls", false);
    note_decline(
        &f.store,
        &[Name::new("Ana Ruiz").unwrap()],
        Scope::Ai,
        PersonSource::Told,
        "test",
        time(NOW),
    )
    .unwrap();
    f.sql().execute("DROP TABLE person_facts", []).unwrap();
    let record = saying("dimension value", PLACES[7].1, "Ana Ruiz");
    let ran = Ok(f.run(&[record], Some("1")));
    assert!(take(&f.store, feed, None, ran, VERSION, time(NOW)).is_err());
    assert_eq!(f.feed_row(feed), (None, 0, 0, None, None, false));
}

#[test]
fn a_flood_is_counted() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let many = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!({"id": i.to_string(), "rev": 1, "at": null}))
            .collect()
    };
    assert_eq!(f.take(feed, &many(FLOOD)), taken(FLOOD));
    assert!(!f.feed_row(feed).5);
    let counts = f.take(feed, &many(FLOOD + 1));
    assert_eq!(
        (counts.taken, counts.unchanged, counts.flood),
        (1, FLOOD, true)
    );
    assert!(f.feed_row(feed).5);
}

#[test]
fn a_run_for_a_changed_cursor_takes_nothing() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "t")]);
    for (id, from) in [(feed, None), (feed, Some("0")), (feed + 1, Some("1"))] {
        let ran = Ok(f.run(&[rec("b", 1, "t")], Some("2")));
        assert_eq!(
            take(&f.store, id, from, ran, VERSION, time(NOW)).unwrap(),
            None
        );
    }
    assert_eq!(
        f.feed_row(feed),
        (Some("1".into()), 1, 0, None, None, false)
    );
}

#[test]
fn bad_lines_are_refused_and_the_rest_taken() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let counts = f.take(
        feed,
        &[rec("a", 1, "t"), json!({"id": "b", "rev": 1.5, "at": null})],
    );
    assert_eq!((counts.taken, counts.refused), (1, 1));
}

#[test]
fn each_end_is_said() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    for (end, said) in [
        (End::Exit(3), "exit code 3"),
        (End::Signal, "killed by a signal"),
        (End::TimedOut, "timed out"),
        (End::NoCursor, "no cursor line"),
        (End::TooMuchOutput, "too much output"),
        (End::Unreadable, "output that is not text"),
        (End::NotStarted, "could not start"),
        (End::NotKept, "brain could not keep its run"),
    ] {
        f.take_ran(feed, Err(end));
        assert_eq!(f.feed_row(feed).3.as_deref(), Some(said));
    }
}

#[test]
fn a_revision_says_when_it_was_read_and_what_it_withholds() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let when = || -> (Option<String>, String, String, bool) {
        f.sql()
            .query_row(
                "SELECT f.last_run, i.first_read, i.last_revised, i.no_ai
                 FROM feeds f JOIN items i ON i.feed = f.id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    };
    let rev = |rev: i64, no_ai: bool| json!({"id": "a", "rev": rev, "at": null, "no_ai": no_ai});
    f.take_at(feed, &[rev(1, true)], "2026-12-08T10:00:00Z");
    assert_eq!(
        when(),
        (
            Some("2026-12-08T10:00:00Z".into()),
            "2026-12-08T10:00:00Z".into(),
            "2026-12-08T10:00:00Z".into(),
            true
        )
    );
    f.take_at(feed, &[rev(2, false)], "2026-12-08T11:00:00Z");
    take(
        &f.store,
        feed,
        Some("2"),
        Err(End::TimedOut),
        VERSION,
        time("2026-12-08T12:00:00Z"),
    )
    .unwrap();
    assert_eq!(
        when(),
        (
            Some("2026-12-08T11:00:00Z".into()),
            "2026-12-08T10:00:00Z".into(),
            "2026-12-08T11:00:00Z".into(),
            false
        )
    );
}

#[test]
fn names_in_finds_held_names_of_others_as_whole_words() {
    let f = Feeds::new();
    let sql = f.sql();
    for (id, name, kind) in [
        ("p1", "Sam Lee", "self"),
        ("p2", "Bo Ek", "person"),
        ("p4", "I\u{f1}igo Ek", "person"),
        ("p5", "Ka\u{2bb}iulani Ek", "person"),
        ("p6", "Di\u{2060}a Ek", "person"),
    ] {
        sql.execute(
            "INSERT INTO people VALUES (?1, ?2, ?3, 'user', ?4)",
            [id, name, kind, NOW],
        )
        .unwrap();
        sql.execute(
            "INSERT INTO person_names VALUES (?1, ?2, ?3, ?4, 'user')",
            [&format!("{id}:n"), id, name, id],
        )
        .unwrap();
    }
    let held = held_names(&f.store).unwrap();
    let found = |text: &str| -> Vec<String> {
        names_in(&held, text)
            .iter()
            .map(|n| n.text().to_owned())
            .collect()
    };
    assert_eq!(found("Sam Lee met Bo Ek -- today"), ["Bo Ek"]);
    assert_eq!(found("(Bo\u{2019}Ek)"), ["Bo Ek"]);
    assert!(found("Bob Ek and Bo Eks").is_empty());
    assert_eq!(found("Bo+Ek"), ["Bo Ek"]);
    assert_eq!(found("Bo|Ek"), ["Bo Ek"]);
    assert_eq!(found("In\u{303}igo Ek"), ["I\u{f1}igo Ek"]);
    assert_eq!(found("Kaiulani Ek"), ["Ka\u{2bb}iulani Ek"]);
    assert_eq!(found("B\u{3164}o Ek"), ["Bo Ek"]);
    assert_eq!(found("B\u{200B}o Ek"), ["Bo Ek"]);
    assert_eq!(found("Bo E\u{AD}k"), ["Bo Ek"]);
    assert_eq!(found("Dia Ek"), ["Di\u{2060}a Ek"]);
}

#[test]
fn a_held_name_that_folds_to_nothing_is_an_error() {
    let f = Feeds::new();
    let feed = f.add("calls", false);
    let sql = f.sql();
    sql.execute(
        "INSERT INTO people VALUES ('p1', '\u{2bb}', 'person', 'user', ?1)",
        [NOW],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO person_names VALUES ('p1:n', 'p1', '\u{2bb}', '', 'user')",
        [],
    )
    .unwrap();
    let ran = Ok(f.run(&[rec("a", 1, "Weekly")], Some("1")));
    assert!(take(&f.store, feed, None, ran, VERSION, time(NOW)).is_err());
}

#[test]
fn names_in_reads_only_the_names_it_was_given() {
    let f = Feeds::new();
    let held = held_names(&f.store).unwrap();
    note_decline(
        &f.store,
        &[Name::new("Ana Ruiz").unwrap()],
        Scope::Record,
        PersonSource::Told,
        "test",
        time(NOW),
    )
    .unwrap();
    assert!(names_in(&held, "Call with Ana Ruiz").is_empty());
    let held = held_names(&f.store).unwrap();
    assert_eq!(names_in(&held, "Call with Ana Ruiz").len(), 1);
}

#[test]
fn a_replaced_point_belongs_to_the_record_that_replaced_it() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[point(3, "2026-12-07T12:00:00Z", "PT1H", 3.0)]);
    let mut other = point(4, "2026-12-07T12:00:00Z", "PT1H", 4.0);
    other["id"] = "k".into();
    other["no_ai"] = true.into();
    other["measures"][0]["unit"] = "s".into();
    f.take(feed, &[other]);
    let (source_id, unit): (String, String) = f
        .sql()
        .query_row(
            "SELECT i.source_id, m.unit FROM item_measures m JOIN items i ON i.id = m.item",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((source_id.as_str(), unit.as_str()), ("k", "s"));
}

#[test]
fn an_overlap_is_judged_by_instant_not_text() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[point(1, "2026-12-07T10:00:00Z", "PT1H", 1.0)]);
    let counts = f.take(feed, &[point(2, "2026-12-07T11:00:00.5Z", "PT1H", 2.0)]);
    assert_eq!(counts.points_refused, 0);
    assert_eq!(f.points().len(), 2);
}

/// A feed whose record names Ana Ruiz, held as a name with no record decline, and the record.
fn ana_named(f: &Feeds) -> (i64, Value) {
    note_decline(
        &f.store,
        &[Name::new("Ana Ruiz").unwrap()],
        Scope::Ai,
        PersonSource::Told,
        "test",
        time(NOW),
    )
    .unwrap();
    let feed = f.add("calls", false);
    (
        feed,
        json!({"id": "1", "rev": 1, "at": null, "title": "Ana Ruiz", "gist": "Call"}),
    )
}

#[test]
fn a_decline_record_that_cannot_be_read_keeps_nothing_of_the_run() {
    let f = Feeds::new();
    let (feed, record) = ana_named(&f);
    f.sql().execute("DROP TABLE person_facts", []).unwrap();
    let ran = Ok(f.run(&[record], Some("1")));
    assert!(take(&f.store, feed, None, ran, VERSION, time(NOW)).is_err());
    assert_eq!(f.feed_row(feed), (None, 0, 0, None, None, false));
}

#[test]
fn words_come_back_once_the_decline_record_reads_again() {
    let f = Feeds::new();
    let (feed, record) = ana_named(&f);
    let sql = f.sql();
    sql.execute("ALTER TABLE person_facts RENAME TO away", [])
        .unwrap();
    let ran = Ok(f.run(std::slice::from_ref(&record), Some("1")));
    let _ = take(&f.store, feed, None, ran, VERSION, time(NOW));
    sql.execute("ALTER TABLE away RENAME TO person_facts", [])
        .unwrap();
    let ran = Ok(f.run(&[record], Some("1")));
    let outcome = take(
        &f.store,
        feed,
        f.feed_row(feed).0.as_deref(),
        ran,
        VERSION,
        time(NOW),
    );
    assert_eq!(outcome.unwrap(), Some(Outcome::Taken(taken(1))));
    assert_eq!(f.items()[0].3.as_deref(), Some("Ana Ruiz"));
}

#[test]
fn a_trace_names_an_item_by_its_source_and_id() {
    assert_eq!(trace_id("errors", "e-1"), "item:errors:e-1");
    assert_eq!(trace_id("errors", ""), "item:errors:");
}

#[test]
fn purge_misses_deletes_by_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let a = Activity::open(&dir.path().join("activity.db")).unwrap();
    let report = |at: [&str; 5]| {
        let r = Reported {
            kind: "missing",
            query: at[0],
            expected: at[1],
            truth: at[2],
            source: at[3],
            shown: Some(at[4]),
        };
        a.report_miss(time(NOW), brain_report::Door::Cli, &r)
            .unwrap()
    };
    // Each field alone names the source.
    for field in 0..5 {
        let mut at = ["x"; 5];
        at[field] = "the error item:errors:e-1 again";
        report(at);
    }
    let kept = report(["item:errors2:e-1"; 5]);
    assert_eq!(a.purge_misses(&[trace_id("errors", "")]).unwrap(), 5);
    let left: Vec<i64> = a.misses().unwrap().iter().map(|m| m.id).collect();
    assert_eq!(left, [kept]);
}

#[test]
fn a_miss_purge_behind_a_reader_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activity.db");
    let a = Activity::open(&path).unwrap();
    let r = Reported {
        kind: "missing",
        query: "see item:errors:e-1",
        expected: "x",
        truth: "x",
        source: "x",
        shown: None,
    };
    a.report_miss(time(NOW), brain_report::Door::Cli, &r)
        .unwrap();
    // A reader's snapshot from before the purge keeps the log it would empty.
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM misses")
        .unwrap();
    let purged = a.purge_misses(&[trace_id("errors", "")]);
    let e = purged.unwrap_err().to_string();
    assert!(e.contains("a reader kept the log"), "{e}");
}

#[test]
fn making_a_source_personal_hashes_its_ids_and_clears_its_words_once() {
    let f = Feeds::new();
    let feed = f.add("orders", false);
    let order = |rev: i64| {
        json!({"id": "order-7", "rev": rev, "at": "2026-12-07T09:00:00Z", "title": "Order 7",
               "gist": "seven ordered", "link": "https://shop.example.com/orders/7"})
    };
    f.take(feed, &[order(1)]);
    assert!(f.store.make_personal(feed).unwrap());
    assert!(f.store.feed("orders").unwrap().unwrap().personal);
    let personal = [(
        f.hashed("order-7"),
        "1".to_string(),
        Some("2026-12-07T09:00:00Z".to_string()),
        None,
        None,
        None,
    )];
    assert_eq!(f.items(), personal);
    // Nor is any of it left in what the store keeps on disk.
    let on_disk = f.on_disk();
    for plain in ["order-7", "Order 7", "seven ordered", "shop.example.com"] {
        assert!(!on_disk.contains(plain), "{plain}");
    }
    // Hashed again, every item would part from its next revision.
    assert!(!f.store.make_personal(feed).unwrap());
    assert_eq!(f.items(), personal);
    f.take(feed, &[order(2)]);
    assert_eq!(f.items().len(), 1);
    assert_eq!(f.items()[0].1, "2");
}

#[test]
fn a_restore_hold_is_lifted_from_a_source_brain_holds() {
    let f = Feeds::new();
    let feed = f.add("orders", false);
    f.sql()
        .execute("UPDATE feeds SET held_restored = 1", [])
        .unwrap();
    f.store.lift_restore_hold(feed).unwrap();
    assert!(!f.store.feed("orders").unwrap().unwrap().held_restored);
    assert!(f.store.lift_restore_hold(feed + 1).is_err());
}

/// A source held since a restore waits for the person's new yes, and until it comes no read of
/// the store serves its items, keys or points: the copy may hold what they have since removed.
#[test]
fn a_restore_hold_serves_no_item_to_any_read() {
    let f = Feeds::new();
    let held = f.add("held", false);
    let open = f.add("open", false);
    let note = "0195f2e0-0000-7000-8000-0000000000a1";
    let record = json!({"id": "e-1", "rev": 1, "at": "2026-12-07T09:00:00Z",
        "about": [{"note": note}],
        "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H", "dims": {}}]});
    for feed in [held, open] {
        f.take(feed, std::slice::from_ref(&record));
    }
    f.sql()
        .execute("UPDATE feeds SET held_restored = 1 WHERE id = ?1", [held])
        .unwrap();
    let items: Vec<i64> = f
        .sql()
        .prepare("SELECT id FROM items ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let note = uuid::Uuid::parse_str(note).unwrap();
    let since = time("2026-12-01T00:00:00Z");
    let none = BTreeMap::new();
    let sources = |f: &Feeds| {
        let points = f.store.points("errors", &none, &[], since).unwrap();
        let held = f.store.held(&items).unwrap();
        let tied = f.store.items_tied_to_note(&note).unwrap();
        (
            points.into_iter().map(|p| p.feed).collect::<Vec<_>>(),
            held.into_iter().map(|h| h.feed).collect::<Vec<_>>(),
            tied.into_iter().map(|h| h.feed).collect::<Vec<_>>(),
        )
    };
    let open_only = || vec!["open".to_owned()];
    assert_eq!(sources(&f), (open_only(), open_only(), open_only()));
    f.store.lift_restore_hold(held).unwrap();
    let both = || vec!["held".to_owned(), "open".to_owned()];
    let mut now = sources(&f);
    now.0.sort();
    now.1.sort();
    now.2.sort();
    assert_eq!(now, (both(), both(), both()));
}

/// A record of `id` with a title, a company key and a point, as a source prints one.
fn keyed(id: &str) -> Value {
    json!({"id": id, "rev": 1, "at": "2026-12-07T09:00:00Z", "title": format!("Title of {id}"),
           "about": [{"company": "example.com"}],
           "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H",
                         "dims": {}}]})
}

#[test]
fn removing_a_source_deletes_its_rows_and_owes_the_purges_of_its_items() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let other = f.add("other", false);
    f.take(feed, &[keyed("e-1"), keyed("e-2")]);
    f.take(other, &[keyed("o-1")]);
    assert_eq!(f.store.remove_feed(feed).unwrap(), 2);
    for table in ["feeds", "items", "item_keys", "item_measures"] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM {table}")),
            1,
            "{table}"
        );
    }
    assert_eq!(f.store.feeds().unwrap()[0].name, "other");
    assert_eq!(f.items()[0].0, "o-1");
    assert_eq!(
        f.store.owed_purges(false).unwrap(),
        [trace_id("errors", "e-1"), trace_id("errors", "e-2")]
    );
    assert_eq!(f.store.owed_purges(true).unwrap(), [trace_id("errors", "")]);
    // Letting go of a purge empties the log of what the removal deleted.
    f.store
        .purges_done(&f.store.owed_purges(false).unwrap())
        .unwrap();
    let on_disk = f.on_disk();
    for plain in ["Title of e-1", "Title of e-2"] {
        assert!(!on_disk.contains(plain), "{plain}");
    }
    assert!(f.store.remove_feed(feed).is_err());
}

/// The rows go when a purge is let go, whether or not a reader lets the log be emptied then; what
/// the log still holds is owed to the next forget, which the daemon makes every pass.
#[test]
fn a_log_a_reader_keeps_is_forgotten_after_a_purge_is_let_go() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("e-1", 1, "Title of e-1")]);
    // A reader's snapshot from before the removal keeps the log the delete is in.
    let reader = f.sql();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items")
        .unwrap();
    f.store.remove_feed(feed).unwrap();
    // Both purges, as the daemon lets them go: each is let go though the log is kept, and the
    // forget owed by the first is owed again by the second.
    for prefix in [false, true] {
        let owed = f.store.owed_purges(prefix).unwrap();
        let e = f.store.purges_done(&owed).unwrap_err();
        assert!(e.is::<brain_index::db::LogKept>(), "{e:#}");
        assert_eq!(f.store.owed_purges(prefix).unwrap(), [""; 0], "let go");
    }
    assert!(
        f.on_disk().contains("Title of e-1"),
        "the reader kept the log"
    );
    reader.execute_batch("COMMIT").unwrap();
    f.store.forget_owed().unwrap();
    assert!(
        !f.on_disk().contains("Title of e-1"),
        "forgotten once the reader is gone"
    );
    assert_eq!(
        f.count("SELECT count(*) FROM meta WHERE key = 'log.forget_owed'"),
        0,
        "nothing is owed once the log is forgotten"
    );
}

/// A log a reader keeps is not asked after when no commit owes it.
#[test]
fn a_log_nothing_owes_is_not_forgotten() {
    let f = Feeds::new();
    let reader = f.sql();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items")
        .unwrap();
    f.add("errors", false);
    f.store.forget_owed().unwrap();
}

#[test]
fn a_purge_is_owed_until_it_is_done_and_once_for_a_name_removed_again() {
    let f = Feeds::new();
    for _ in 0..2 {
        let feed = f.add("errors", false);
        f.take(feed, &[rec("a", 1, "t")]);
        f.store.remove_feed(feed).unwrap();
    }
    let traced = [trace_id("errors", "a")];
    let named = [trace_id("errors", "")];
    assert_eq!(f.store.owed_purges(false).unwrap(), traced);
    f.store.purges_done(&traced).unwrap();
    assert_eq!(f.store.owed_purges(false).unwrap(), [""; 0]);
    assert_eq!(f.store.owed_purges(true).unwrap(), named);
    f.store.purges_done(&named).unwrap();
    assert_eq!(f.count("SELECT count(*) FROM item_purges"), 0);
    assert!(!f.on_disk().contains("item:errors:"));
}

#[test]
fn a_run_for_a_re_added_source_takes_nothing() {
    let f = Feeds::new();
    let old = f.add("errors", false);
    f.store.remove_feed(old).unwrap();
    let new = f.add("errors", false);
    assert_ne!(new, old);
    let ran = Ok(f.run(&[rec("a", 1, "t")], Some("1")));
    assert_eq!(
        take(&f.store, old, None, ran, VERSION, time(NOW)).unwrap(),
        None
    );
    assert_eq!(f.count("SELECT count(*) FROM items"), 0);
}

const NOTE: &str = "0195f2e0-0000-7000-8000-0000000000a1";

fn keyed_point(id: &str, at: &str, dims: Value, about: Value) -> Value {
    json!({"id": id, "rev": 1, "at": at, "about": about,
           "measures": [{"name": "errors", "value": 2, "unit": "count", "window": "PT1H",
                         "dims": dims}]})
}

#[test]
fn an_item_is_read_back_with_its_keys_and_tied_to_a_note_in_any_case() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let tied = json!({"id": "a", "rev": 1, "at": "2026-12-07T09:00:00Z", "title": "Weekly",
                      "gist": "It broke", "no_ai": true,
                      "about": [{"note": NOTE.to_uppercase()}, {"app": "shop"}]});
    let untied = json!({"id": "b", "rev": 1, "at": null, "about": [{"app": "shop"}]});
    f.take(feed, &[tied, untied]);
    let held = f.store.items_tied_to_note(&NOTE.parse().unwrap()).unwrap();
    assert_eq!(held.len(), 1);
    let a = &held[0];
    assert_eq!((a.feed.as_str(), a.source_id.as_str()), ("errors", "a"));
    assert_eq!(a.at, Some(time("2026-12-07T09:00:00Z")));
    assert_eq!(a.last_revised, time(NOW));
    assert_eq!(
        a.keys,
        [Key::Note(NOTE.to_owned()), Key::App("shop".to_owned())]
    );
    assert!(a.no_ai);
    assert_eq!(a.title.as_deref(), Some("Weekly"));
    assert_eq!(a.gist.as_deref(), Some("It broke"));
    let both = f.store.held(&[a.item, a.item + 1, a.item + 99]).unwrap();
    assert_eq!(both.len(), 2);
    assert_eq!(both[1].at, None);
}

#[test]
fn an_item_key_this_brain_cannot_read_is_an_error() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    f.take(feed, &[rec("a", 1, "t")]);
    f.sql()
        .execute(
            "INSERT INTO item_keys(item, kind, value) VALUES (1, 'person', 'x')",
            [],
        )
        .unwrap();
    assert!(f.store.held(&[1]).is_err());
}

#[test]
fn points_match_a_name_its_dims_its_keys_and_a_time() {
    let f = Feeds::new();
    let feed = f.add("errors", false);
    let shop = json!([{"app": "shop"}, {"note": NOTE}]);
    f.take(
        feed,
        &[
            keyed_point(
                "on",
                "2026-12-07T09:00:00Z",
                json!({"flag": "on", "x": "1"}),
                shop.clone(),
            ),
            keyed_point("off", "2026-12-07T11:00:00Z", json!({"flag": "off"}), shop),
            keyed_point(
                "other",
                "2026-12-07T13:00:00Z",
                json!({"flag": "on"}),
                json!([{"app": "other"}]),
            ),
        ],
    );
    let ends = |dims: &[(&str, &str)], about: &[Key], since: &str| {
        let dims = dims
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut ends: Vec<String> = f
            .store
            .points("errors", &dims, about, time(since))
            .unwrap()
            .iter()
            .map(|p| p.end.to_string())
            .collect();
        ends.sort();
        ends
    };
    let long_ago = "2026-01-01T00:00:00Z";
    assert_eq!(ends(&[], &[], long_ago).len(), 3);
    assert_eq!(ends(&[("flag", "on")], &[], long_ago).len(), 2);
    assert_eq!(ends(&[("flag", "on"), ("x", "1")], &[], long_ago).len(), 1);
    assert_eq!(ends(&[("flag", "on"), ("x", "2")], &[], long_ago).len(), 0);
    let shop = [Key::App("shop".into())];
    assert_eq!(ends(&[], &shop, long_ago).len(), 2);
    let both = [Key::App("shop".into()), Key::Note(NOTE.into())];
    assert_eq!(ends(&[], &both, long_ago).len(), 2);
    let none = [Key::App("shop".into()), Key::App("other".into())];
    assert_eq!(ends(&[], &none, long_ago).len(), 0);
    // The same words under another kind are another key.
    assert_eq!(ends(&[], &[Key::Flag("shop".into())], long_ago).len(), 0);
    // A window that ended at the time asked is read.
    assert_eq!(ends(&[], &[], "2026-12-07T11:00:00Z").len(), 2);
    assert_eq!(ends(&[], &[], "2026-12-07T11:00:01Z").len(), 1);
    assert!(
        f.store
            .points("other", &Default::default(), &[], time(long_ago))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_reader_s_key_is_read_as_a_records_is() {
    assert_eq!(
        Key::read("note", &NOTE.to_uppercase()),
        Ok(Key::Note(NOTE.to_owned()))
    );
    assert!(Key::read("note", "not-an-id").is_err());
    assert!(Key::read("colour", "red").is_err());
    assert!(Key::read("app", &"x".repeat(121)).is_err());
    assert!(Key::read("app", &"x".repeat(120)).is_ok());
}

// Items in the index and in search.

const AT: &str = "2026-12-07T09:00:00Z";

fn worded(id: &str, rev: i64, title: &str, gist: &str) -> Value {
    json!({"id": id, "rev": rev, "at": AT, "title": title, "gist": gist})
}

/// Takes `records` into the source `name`, which is added first when the store holds none by it;
/// the id of the source.
fn put_items(store: &Store, name: &str, personal: bool, records: &[Value]) -> i64 {
    let feed = match store.feed(name).unwrap() {
        Some(feed) => feed,
        None => {
            store
                .add_feed(name, &["true".into()], 15, personal, time(NOW))
                .unwrap();
            store.feed(name).unwrap().unwrap()
        }
    };
    let cursor = format!("{}+", feed.cursor.clone().unwrap_or_default());
    let mut out: String = records.iter().map(|r| format!("{r}\n")).collect();
    out += &format!("{}\n", json!({ "cursor": cursor }));
    let run = read_run(&out, &store.item_key().unwrap());
    let outcome = take(
        store,
        feed.id,
        feed.cursor.as_deref(),
        Ok(run),
        VERSION,
        time(NOW),
    );
    assert!(
        matches!(outcome, Ok(Some(Outcome::Taken(_)))),
        "{outcome:?}"
    );
    feed.id
}

impl Fixture {
    fn store_beside(&self) -> Store {
        Store::open(self.data.path()).unwrap()
    }

    /// The key of each item the index holds words of.
    fn item_keys(&self) -> Vec<String> {
        self.sql()
            .prepare("SELECT key FROM item_words ORDER BY key")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The keys of the items whose words the search index matches `word` on.
    fn item_fts(&self, word: &str) -> Vec<String> {
        self.sql()
            .prepare(
                "SELECT w.key FROM item_words_fts JOIN item_words w ON w.rowid = item_words_fts.rowid
                 WHERE item_words_fts MATCH ?1 ORDER BY w.key",
            )
            .unwrap()
            .query_map([word], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// How many rows the search index itself matches `word` on, whether or not a row is left to
    /// show for them.
    fn item_fts_hits(&self, word: &str) -> i64 {
        self.sql()
            .query_row(
                "SELECT count(*) FROM item_words_fts WHERE item_words_fts MATCH ?1",
                [word],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// What the index keeps on disk, its log included.
    fn index_bytes(&self) -> String {
        let mut on_disk = Vec::new();
        for entry in std::fs::read_dir(self.data.path()).unwrap() {
            let path = entry.unwrap().path();
            if path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(files::INDEX)
            {
                on_disk.extend(std::fs::read(path).unwrap());
            }
        }
        String::from_utf8_lossy(&on_disk).into_owned()
    }
}

#[test]
fn sync_items_leaves_out_no_ai_gone_and_personal() {
    let f = Fixture::new();
    let idx = f.index();
    let store = f.store_beside();
    put_items(
        &store,
        "errors",
        false,
        &[
            worded("a", 1, "alpha", "kept words"),
            json!({"id": "b", "rev": 1, "at": AT, "title": "bravo", "gist": "declined words",
                   "no_ai": true}),
            worded("c", 1, "charlie", "later gone"),
            json!({"id": "d", "rev": 1, "at": AT, "about": [{"app": "shop"}]}),
        ],
    );
    put_items(
        &store,
        "errors",
        false,
        &[json!({"id": "c", "rev": 2, "at": AT, "gone": true})],
    );
    put_items(
        &store,
        "mine",
        true,
        &[worded("e", 1, "echo", "personal words")],
    );
    // The store keeps no words of a gone item or a personal source's; a row that somehow did is
    // left out all the same.
    f.store()
        .execute(
            "UPDATE items SET title = 'planted', gist = 'words'
             WHERE source_id = 'c' OR feed = (SELECT id FROM feeds WHERE name = 'mine')",
            [],
        )
        .unwrap();
    assert_eq!(idx.sync_items().unwrap(), 1);
    assert_eq!(f.item_keys(), ["errors:a"]);
}

/// What a restore holds waits for the new yes in the index too: its words are not indexed until
/// the hold is lifted.
#[test]
fn sync_items_leaves_out_a_source_held_since_a_restore() {
    let f = Fixture::new();
    let idx = f.index();
    let store = f.store_beside();
    let held = put_items(
        &store,
        "held",
        false,
        &[worded("a", 1, "alpha", "kept words")],
    );
    put_items(
        &store,
        "open",
        false,
        &[worded("b", 1, "bravo", "more words")],
    );
    f.store()
        .execute("UPDATE feeds SET held_restored = 1 WHERE id = ?1", [held])
        .unwrap();
    assert_eq!(idx.sync_items().unwrap(), 1);
    assert_eq!(f.item_keys(), ["open:b"]);
    store.lift_restore_hold(held).unwrap();
    assert_eq!(idx.sync_items().unwrap(), 1);
    assert_eq!(f.item_keys(), ["held:a", "open:b"]);
}

#[test]
fn an_item_is_indexed_by_its_title_and_its_gist() {
    let f = Fixture::new();
    let idx = f.index();
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[
            worded("both", 1, "the title", "the gist"),
            json!({"id": "t", "rev": 1, "at": AT, "title": "only title"}),
            json!({"id": "g", "rev": 1, "at": AT, "gist": "only gist"}),
            worded("e", 1, "", "gist after an empty title"),
        ],
    );
    assert_eq!(idx.sync_items().unwrap(), 4);
    let words: Vec<(String, String)> = f
        .sql()
        .prepare("SELECT key, words FROM item_words ORDER BY key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        words,
        [
            ("errors:both".into(), "the title\nthe gist".into()),
            ("errors:e".into(), "gist after an empty title".into()),
            ("errors:g".into(), "only gist".into()),
            ("errors:t".into(), "only title".into()),
        ]
    );
}

#[test]
fn sync_items_writes_only_what_changed() {
    let f = Fixture::new();
    let mut idx = f.index();
    let store = f.store_beside();
    put_items(
        &store,
        "errors",
        false,
        &[
            worded("a", 1, "alpha quokka", "first gist"),
            worded("b", 1, "bravo", "second gist"),
        ],
    );
    assert_eq!(idx.sync_items().unwrap(), 2);
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let embedded = || f.count("SELECT count(*) FROM item_words WHERE embedded = 1");
    assert_eq!(
        (embedded(), f.count("SELECT count(*) FROM vectors")),
        (2, 2)
    );
    // Nothing changed, so nothing is written and nothing embedded again.
    assert_eq!(idx.sync_items().unwrap(), 0);
    assert_eq!(embedded(), 2);

    put_items(
        &store,
        "errors",
        false,
        &[worded("a", 2, "alpha numbat", "first gist")],
    );
    assert_eq!(idx.sync_items().unwrap(), 1);
    assert_eq!(embedded(), 1, "only the revised item is pending");
    assert_eq!(f.item_fts_hits("quokka"), 0);
    assert_eq!(f.item_fts("numbat"), ["errors:a"]);
    assert_eq!(f.item_fts("bravo"), ["errors:b"]);
    // The vector of the words it replaced goes with them.
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 1);
}

#[test]
fn a_re_added_source_points_its_rows_at_its_new_items() {
    let f = Fixture::new();
    let idx = f.index();
    let store = f.store_beside();
    let first = put_items(
        &store,
        "alpha",
        false,
        &[worded("a", 1, "same words", "same")],
    );
    put_items(
        &store,
        "beta",
        false,
        &[worded("b", 1, "other words", "other")],
    );
    idx.sync_items().unwrap();
    let item = |key: &str| -> i64 {
        f.sql()
            .query_row("SELECT item FROM item_words WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let before = item("alpha:a");
    store.remove_feed(first).unwrap();
    put_items(
        &store,
        "alpha",
        false,
        &[worded("a", 1, "same words", "same")],
    );
    let now: i64 = f
        .store()
        .query_row("SELECT id FROM items WHERE source_id = 'a'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_ne!(before, now, "the store gave the item another id");
    assert_eq!(idx.sync_items().unwrap(), 1);
    assert_eq!(item("alpha:a"), now);
}

/// How a source leaves: removed, or made personal, which clears its words from the store.
#[derive(Clone, Copy, Debug)]
enum Leaves {
    Removed,
    Personal,
}

#[test]
fn a_source_that_leaves_takes_its_words_and_vectors_from_the_index() {
    for how in [Leaves::Removed, Leaves::Personal] {
        let f = Fixture::new();
        f.put("kiln.md", "a note about the kiln\n");
        let mut idx = f.index();
        f.pass(&mut idx);
        let store = f.store_beside();
        let feed = put_items(
            &store,
            "errors",
            false,
            &[worded("a", 1, "quokka census", "marsupial counts")],
        );
        put_items(
            &store,
            "orders",
            false,
            &[worded("o", 1, "numbat orders", "pending")],
        );
        idx.sync_items().unwrap();
        idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
            .unwrap();
        assert_eq!(f.count("SELECT count(*) FROM vectors"), 3, "{how:?}");
        assert!(
            f.index_bytes().contains("quokka"),
            "{how:?}: nothing to forget"
        );

        match how {
            Leaves::Removed => drop(store.remove_feed(feed).unwrap()),
            Leaves::Personal => assert!(store.make_personal(feed).unwrap()),
        }
        assert_eq!(idx.sync_items().unwrap(), 1, "{how:?}");
        assert_eq!(f.item_keys(), ["orders:o"], "{how:?}");
        assert_eq!(f.item_fts_hits("quokka"), 0, "{how:?}");
        assert_eq!(f.item_fts("numbat"), ["orders:o"], "{how:?}");
        // The note's vector and the other source's stay.
        assert_eq!(f.count("SELECT count(*) FROM vectors"), 2, "{how:?}");
        assert_eq!(
            f.count("SELECT count(*) FROM vectors v JOIN notes n ON n.text_hash = v.text_hash"),
            1,
            "{how:?}"
        );
        let bytes = f.index_bytes();
        for gone in ["quokka", "marsupial"] {
            assert!(!bytes.contains(gone), "{how:?}: {gone} is still on disk");
        }
    }
}

#[test]
fn a_vector_another_item_holds_stays_until_that_item_goes() {
    let f = Fixture::new();
    let mut idx = f.index();
    let store = f.store_beside();
    let one = put_items(&store, "errors", false, &[worded("a", 1, "twin", "words")]);
    let two = put_items(&store, "orders", false, &[worded("a", 1, "twin", "words")]);
    idx.sync_items().unwrap();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!(
        f.count("SELECT count(*) FROM vectors"),
        1,
        "one text, one vector"
    );
    store.remove_feed(one).unwrap();
    idx.sync_items().unwrap();
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 1);
    store.remove_feed(two).unwrap();
    idx.sync_items().unwrap();
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 0);
}

#[test]
fn a_log_a_reader_keeps_is_forgotten_on_the_next_sync() {
    let f = Fixture::new();
    let idx = f.index();
    let store = f.store_beside();
    let feed = put_items(
        &store,
        "errors",
        false,
        &[worded("a", 1, "quokka census", "counts")],
    );
    idx.sync_items().unwrap();
    // A reader's snapshot from before the removal keeps the log the delete is in.
    let reader = f.sql();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM item_words")
        .unwrap();
    store.remove_feed(feed).unwrap();
    assert_eq!(
        idx.sync_items().unwrap(),
        1,
        "the removal committed, so it is done"
    );
    assert_eq!(f.item_keys(), Vec::<String>::new());
    assert!(
        f.index_bytes().contains("quokka"),
        "the reader kept the log"
    );
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(idx.sync_items().unwrap(), 0);
    assert_eq!(
        f.count("SELECT count(*) FROM meta WHERE key = 'log.forget_owed'"),
        0,
        "nothing is owed once the log is forgotten"
    );
    assert!(
        !f.index_bytes().contains("quokka"),
        "the log is forgotten once the reader is gone"
    );
}

#[test]
fn mend_leaves_item_rows_alone() {
    let f = Fixture::new();
    f.put("kiln.md", "a note about the kiln\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[worded("a", 1, "alpha", "words")],
    );
    idx.sync_items().unwrap();
    std::fs::remove_file(f.vault.path().join("kiln.md")).unwrap();
    assert_eq!(f.pass(&mut idx).removed, 1);
    assert_eq!(idx.note_count().unwrap(), 0);
    assert_eq!(f.item_keys(), ["errors:a"]);
    assert_eq!(f.item_fts("alpha"), ["errors:a"]);
}

fn embedded_flags(f: &Fixture) -> Vec<(String, i64)> {
    f.sql()
        .prepare("SELECT key, embedded FROM item_words ORDER BY key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn items_are_embedded_after_the_notes() {
    let f = Fixture::new();
    f.put("a.md", "first note\n");
    f.put("b.md", "second note\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[
            worded("a", 1, "alpha", "one"),
            worded("b", 1, "bravo", "two"),
        ],
    );
    idx.sync_items().unwrap();
    let picky = Picky::new("never", false);
    let e = idx.embed_pending(&picky, 2, crate::today()).unwrap();
    assert_eq!((e.done, e.failed, e.pending), (4, 0, 0));
    let batches = picky.batches.lock().unwrap();
    assert_eq!(batches.len(), 2, "{batches:?}");
    assert!(batches[0].iter().all(|t| t.contains("note")), "{batches:?}");
    assert_eq!(batches[1], ["alpha\none", "bravo\ntwo"]);
    assert_eq!(
        embedded_flags(&f),
        [("errors:a".into(), 1), ("errors:b".into(), 1)]
    );
}

#[test]
fn an_item_the_model_cannot_take_is_failed_on_its_own_and_not_said() {
    let f = Fixture::new();
    let mut idx = f.index();
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[
            worded("a", 1, "alpha", "fine"),
            worded("b", 1, "bravo", "poison"),
        ],
    );
    idx.sync_items().unwrap();
    let e = idx
        .embed_pending(&Picky::new("poison", false), 10, crate::today())
        .unwrap();
    assert_eq!((e.done, e.failed), (1, 1));
    assert_eq!(
        embedded_flags(&f),
        [("errors:a".into(), 1), ("errors:b".into(), -1)]
    );
    // Status counts skipped files by reason and names the withheld; an item's key is in neither.
    assert_eq!(f.count("SELECT count(*) FROM skipped"), 0);
}

#[test]
fn a_pending_item_is_counted_pending() {
    let f = Fixture::new();
    let mut idx = f.index();
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[
            worded("a", 1, "alpha", "one"),
            worded("b", 1, "bravo", "two"),
        ],
    );
    idx.sync_items().unwrap();
    let e = idx
        .embed_batch(&HashEmbedder::new(8), 1, crate::today())
        .unwrap();
    assert_eq!((e.done, e.pending), (1, 1));
}

#[test]
fn an_item_vector_of_another_model_is_made_again() {
    let f = Fixture::new();
    let mut idx = f.index();
    put_items(
        &f.store_beside(),
        "errors",
        false,
        &[worded("a", 1, "alpha", "one")],
    );
    idx.sync_items().unwrap();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    f.sql()
        .execute("UPDATE vectors SET model = 'an older model'", [])
        .unwrap();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!(
        f.count("SELECT count(*) FROM vectors WHERE model = 'hash'"),
        1
    );
}

const VENTS: &str = "how do the greenhouse roof vents open";

fn vent_query(text: &str) -> Query<'_> {
    Query {
        text,
        limit: 5,
        kinds: None,
        scope: Searched::Mine,
        rerank: true,
        today: crate::today(),
    }
}

/// Five notes on the greenhouse vents.
fn vent_notes(f: &Fixture) {
    for i in 1..=5 {
        f.put(
            &format!("vents-{i}.md"),
            &format!(
                "---\ntitle: Greenhouse vents, bay {i}\n---\nThe roof vents of bay {i} in the greenhouse open by themselves: a wax cylinder pushes each vent open once the bay is warmer than 24 degrees.\n"
            ),
        );
    }
}

/// Three items on the same subject, from a source that reports on it.
fn vent_items(f: &Fixture, ids: &[&str]) {
    let records: Vec<Value> = ids
        .iter()
        .map(|id| {
            worded(
                id,
                1,
                &format!("Vent check {id}"),
                "The greenhouse roof vents opened by themselves: the wax cylinder pushed the vent open when the bay passed 24 degrees.",
            )
        })
        .collect();
    put_items(&f.store_beside(), "greenhouse", false, &records);
}

fn all(ids: &[i64]) -> anyhow::Result<HashSet<i64>> {
    Ok(ids.iter().copied().collect())
}

#[test]
fn items_follow_notes_and_never_take_a_place() {
    let f = Fixture::new();
    vent_notes(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    let alone: Vec<String> = idx
        .search(&vent_query(VENTS), None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.path)
        .collect();
    assert_eq!(alone.len(), 5, "{alone:?}");

    vent_items(&f, &["a", "b", "c"]);
    idx.sync_items().unwrap();
    let with: Vec<String> = idx
        .search(&vent_query(VENTS), None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.path)
        .collect();
    assert_eq!(with, alone, "an item takes no note's place");
    let items = idx.search_items(&vent_query(VENTS), None, &all).unwrap();
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys.len(), 3, "{items:?}");
    assert!(
        keys.iter().all(|k| k.starts_with("greenhouse:")),
        "{keys:?}"
    );
    assert!(items.iter().all(|i| i.score >= brain_index::RERANK_FLOOR));
}

fn vent_fixture(ids: &[&str]) -> (Fixture, brain_index::Index) {
    let f = Fixture::new();
    vent_notes(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    vent_items(&f, ids);
    idx.sync_items().unwrap();
    (f, idx)
}

#[test]
fn no_more_items_than_are_shown_are_added() {
    let (_f, idx) = vent_fixture(&["a", "b", "c", "d", "e"]);
    let items = idx.search_items(&vent_query(VENTS), None, &all).unwrap();
    assert_eq!(items.len(), ITEMS_SHOWN);
}

#[test]
fn an_item_below_the_floor_is_not_added() {
    let (f, idx) = vent_fixture(&["a", "b"]);
    put_items(
        &f.store_beside(),
        "billing",
        false,
        &[worded(
            "i1",
            1,
            "Invoice numbering",
            "Invoices are numbered per customer, and the greenhouse customers start at 4000.",
        )],
    );
    idx.sync_items().unwrap();
    let q = vent_query(VENTS);
    // Its words match the question's, so only the cross-encoder's judging leaves it out.
    assert_eq!(f.item_fts("greenhouse").len(), 3);
    let keys: Vec<String> = idx
        .search_items(&q, None, &all)
        .unwrap()
        .into_iter()
        .map(|i| i.key)
        .collect();
    assert_eq!(keys, ["greenhouse:a", "greenhouse:b"]);
}

#[test]
fn no_reranker_adds_no_item() {
    let (_f, idx) = vent_fixture(&["a", "b", "c"]);
    let q = Query {
        rerank: false,
        ..vent_query(VENTS)
    };
    assert!(idx.search_items(&q, None, &all).unwrap().is_empty());
    assert!(
        !idx.search_items(&vent_query(VENTS), None, &all)
            .unwrap()
            .is_empty(),
        "the same search with a reranker finds them"
    );
}

#[test]
fn a_runtime_that_is_missing_is_said_not_taken_for_no_items() {
    let (_f, idx) = vent_fixture(&["a"]);
    // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
    unsafe { std::env::remove_var("ORT_DYLIB_PATH") };
    let err = idx
        .search_items(&vent_query(VENTS), None, &all)
        .unwrap_err();
    assert!(format!("{err:#}").contains("ONNX Runtime"), "{err:#}");
}

#[test]
fn a_gap_stays_a_gap_with_items() {
    let f = Fixture::new();
    f.put(
        "kiln.md",
        "---\ntitle: Kiln\n---\nThe kiln is fired on Fridays.\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    vent_items(&f, &["a", "b", "c"]);
    idx.sync_items().unwrap();
    let found = idx.search(&vent_query(VENTS), None).unwrap();
    assert!(is_gap(&found), "{:?}", found.hits);
    let items = idx.search_items(&vent_query(VENTS), None, &all).unwrap();
    assert_eq!(items.len(), 3, "the items answer what the notes do not");
}

#[test]
fn the_read_check_leaves_items_out() {
    let (f, idx) = vent_fixture(&["a", "b", "c"]);
    let ids: Vec<(String, i64)> = f
        .sql()
        .prepare("SELECT key, item FROM item_words ORDER BY key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let refused = ids[1].1;
    let asked = std::cell::RefCell::new(Vec::<i64>::new());
    let check = |items: &[i64]| -> anyhow::Result<HashSet<i64>> {
        asked.borrow_mut().extend(items);
        Ok(items.iter().copied().filter(|i| *i != refused).collect())
    };
    let items = idx.search_items(&vent_query(VENTS), None, &check).unwrap();
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys.len(), 2, "{items:?}");
    assert!(!keys.contains(&ids[1].0.as_str()), "{keys:?}");
    let mut asked = asked.into_inner();
    asked.sort();
    let mut every: Vec<i64> = ids.iter().map(|(_, i)| *i).collect();
    every.sort();
    assert_eq!(asked, every, "the check is asked about every item judged");
    assert_eq!(items.iter().map(|i| i.item).collect::<Vec<_>>().len(), 2);
}

#[test]
fn a_check_that_fails_fails_the_search() {
    let (_f, idx) = vent_fixture(&["a"]);
    let check = |_: &[i64]| -> anyhow::Result<HashSet<i64>> { anyhow::bail!("no decline list") };
    let err = idx
        .search_items(&vent_query(VENTS), None, &check)
        .unwrap_err();
    assert!(err.to_string().contains("no decline list"), "{err:#}");
}

#[test]
fn a_shared_only_search_adds_no_item() {
    let (_f, idx) = vent_fixture(&["a", "b", "c"]);
    let q = Query {
        scope: Searched::SharedOnly,
        ..vent_query(VENTS)
    };
    assert!(idx.search_items(&q, None, &all).unwrap().is_empty());
}

#[test]
fn a_kinds_search_adds_no_item() {
    let (_f, idx) = vent_fixture(&["a", "b", "c"]);
    let kinds = [brain_note::Kind::Knowledge];
    let q = Query {
        kinds: Some(&kinds),
        ..vent_query(VENTS)
    };
    assert!(idx.search_items(&q, None, &all).unwrap().is_empty());
}

#[test]
fn a_blank_search_adds_no_item() {
    let (_f, idx) = vent_fixture(&["a"]);
    // A blank question is no question, so no embedder is asked about it.
    let broken = HashEmbedder::new(0);
    let items = idx
        .search_items(&vent_query(" \t\0 "), Some(&broken), &all)
        .unwrap();
    assert!(items.is_empty());
}

#[test]
fn items_are_found_by_what_their_vectors_say_too() {
    let (_f, mut idx) = vent_fixture(&["a", "b", "c"]);
    idx.embed_pending(&HashEmbedder::new(256), 32, crate::today())
        .unwrap();
    let embedder = HashEmbedder::new(256);
    let items = idx
        .search_items(&vent_query(VENTS), Some(&embedder), &all)
        .unwrap();
    assert_eq!(items.len(), 3, "{items:?}");
}

#[test]
fn a_note_and_an_item_of_one_text_keep_their_own_vectors() {
    let f = Fixture::new();
    f.put("kiln.md", "---\ntitle: Kiln\n---\nfired on Fridays\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    // The text a note is embedded from, which an item's words can be too.
    let (title, tags, body): (String, String, String) = f
        .sql()
        .query_row(
            "SELECT c.title, c.tags, c.body FROM notes_content c",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(tags, "");
    let feed = put_items(
        &f.store_beside(),
        "errors",
        false,
        &[worded("a", 1, &title, &format!("\n{body}"))],
    );
    idx.sync_items().unwrap();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 2);
    f.store_beside().remove_feed(feed).unwrap();
    idx.sync_items().unwrap();
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 1);
    assert_eq!(
        f.count("SELECT count(*) FROM vectors v JOIN notes n ON n.text_hash = v.text_hash"),
        1
    );
}
