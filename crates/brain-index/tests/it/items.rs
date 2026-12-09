use brain_index::activity::{Activity, Reported};
use brain_index::files;
use brain_index::items::{
    Counts, End, FLOOD, Key, Line, Outcome, Rev, Run, read_run, take, trace_id,
};
use brain_index::people::{
    Name, Scope, Source as PersonSource, held_names, names_in, note_decline,
};
use brain_index::store::Store;
use jiff::Timestamp;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
