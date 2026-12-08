use brain_index::items::{Line, Rev, read_run};
use serde_json::json;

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
    assert!(matches!(dim("ana@shop.example"), Line::Bad { .. }));
}

#[test]
fn a_dimension_that_looks_like_a_phone_number_is_refused() {
    for v in [
        "+64 21 555 1234",
        "021 555 1234",
        "(09) 555-1234",
        "555-1234",
        "0215551234",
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
    ] {
        assert!(matches!(dim(v), Line::Record(_)), "{v}");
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
    ] {
        assert!(matches!(dim(v), Line::Record(_)), "{v}");
    }
    for v in ["a@b@shop.example", "+6421555", "2026-12-0"] {
        assert!(matches!(dim(v), Line::Bad { .. }), "{v}");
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
