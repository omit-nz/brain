//! What brain tells of the items a source read: the `measures` tool and `brain show`, each through
//! one read check, and never an item's own words.

use std::path::PathBuf;
use std::sync::OnceLock;

use brain_hours::{Client, Hours};
use brain_index::items::{self, Outcome, read_run};
use brain_index::people::{Name, Scope, Source, note_decline};
use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::Home;
use super::mcp::{Mcp, indexed};

/// A note brain holds, which items are keyed to.
const NOTE: &str = "0195f2e0-0000-7000-8000-0000000000a1";

fn with_note() -> Home {
    indexed(&[(
        "tie.md",
        &format!("---\nid: {NOTE}\ntitle: Tie\nowner: robin\n---\nthe checkout work\n"),
    )])
}

fn data(h: &Home) -> PathBuf {
    h.home.path().join("data")
}

/// `minutes` before the test's own start, as a source writes a time. One start for every call, so
/// points a minute apart are a minute apart whatever second each is made in.
fn at(minutes: i64) -> String {
    static START: OnceLock<i64> = OnceLock::new();
    let start = *START.get_or_init(|| SystemClock.now().as_second());
    jiff::Timestamp::from_second(start - minutes * 60)
        .unwrap()
        .to_string()
}

/// Takes `records` into the source `name`, which is added first when brain holds none by it.
fn take(h: &Home, name: &str, personal: bool, records: &[Value]) {
    let store = Store::open(&data(h)).unwrap();
    let now = SystemClock.now();
    let feed = match store.feed(name).unwrap() {
        Some(feed) => feed,
        None => {
            store
                .add_feed(name, &["/bin/true".into()], 15, personal, now)
                .unwrap();
            store.feed(name).unwrap().unwrap()
        }
    };
    let cursor = format!("{}+", feed.cursor.clone().unwrap_or_default());
    let mut out: String = records.iter().map(|r| format!("{r}\n")).collect();
    out += &format!("{}\n", json!({ "cursor": cursor }));
    let run = read_run(&out, &store.item_key().unwrap());
    let taken = items::take(
        &store,
        feed.id,
        feed.cursor.as_deref(),
        Ok(run),
        "9.9.9",
        now,
    );
    assert!(matches!(taken, Ok(Some(Outcome::Taken(_)))), "{taken:?}");
}

/// A record of `errors` ending `minutes` ago, keyed to the note.
fn errors(id: &str, minutes: i64, value: f64) -> Value {
    json!({
        "id": id, "rev": 1, "at": at(minutes), "about": [{"note": NOTE}],
        "measures": [{"name": "errors", "value": value, "unit": "count", "window": "PT1H",
                      "dims": {}}]
    })
}

fn with(mut record: Value, field: &str, value: Value) -> Value {
    record[field] = value;
    record
}

/// One `<item>` of a reply, as an AI reads it.
#[derive(Debug)]
struct Shown {
    id: String,
    source: String,
    at: String,
    heard: String,
    about: String,
    body: String,
}

fn attribute(tag: &str, name: &str) -> String {
    let start = tag.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
    tag[start..].split('"').next().unwrap().to_owned()
}

fn shown(reply: &str) -> Vec<Shown> {
    reply
        .lines()
        .filter(|l| l.starts_with("<item "))
        .map(|line| {
            let (tag, rest) = line.split_once('>').unwrap();
            Shown {
                id: attribute(tag, "id"),
                source: attribute(tag, "source"),
                at: attribute(tag, "at"),
                heard: attribute(tag, "heard"),
                about: attribute(tag, "about"),
                body: rest.strip_suffix("</item>").unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

fn ids(reply: &str) -> Vec<String> {
    shown(reply).into_iter().map(|s| s.id).collect()
}

fn measures(h: &Home, args: Value) -> (String, bool) {
    Mcp::start(h).text("measures", args)
}

fn show(h: &Home) -> String {
    h.run(&["show", NOTE])
}

fn decline(h: &Home, name: &str, scope: Scope) {
    let store = Store::open(&data(h)).unwrap();
    let who = [Name::new(name).unwrap()];
    note_decline(&store, &who, scope, Source::Told, "test", SystemClock.now()).unwrap();
}

#[test]
fn a_no_ai_record_reaches_no_door() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[
            with(errors("hidden", 10, 5.0), "no_ai", json!(true)),
            errors("shown", 120, 7.0),
        ],
    );
    let (said, error) = measures(&h, json!({"name": "errors"}));
    assert!(!error, "{said}");
    assert_eq!(ids(&said), ["item:errors:shown"], "{said}");
    let tied = show(&h);
    assert!(tied.contains("item:errors:shown"), "{tied}");
    assert!(!tied.contains("item:errors:hidden"), "{tied}");
}

#[test]
fn an_ai_decline_withholds_the_item() {
    let h = with_note();
    decline(&h, "Ana Ruiz", Scope::Ai);
    take(
        &h,
        "errors",
        false,
        &[
            with(errors("named", 10, 5.0), "gist", json!("Ana Ruiz hit it")),
            with(errors("plain", 120, 7.0), "gist", json!("Checkout failed")),
            with(
                errors("titled", 240, 9.0),
                "title",
                json!("Ana Ruiz outage"),
            ),
        ],
    );
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:plain"], "{said}");
    let tied = show(&h);
    assert!(tied.contains("item:errors:plain"), "{tied}");
    assert!(!tied.contains("item:errors:named"), "{tied}");
    assert!(!tied.contains("item:errors:titled"), "{tied}");
}

/// The held side is folded, so a name is found as the person who said no would be: through what
/// folding drops.
#[test]
fn a_decline_is_found_through_what_folding_drops() {
    let h = with_note();
    decline(&h, "Bo Ling", Scope::Ai);
    take(
        &h,
        "errors",
        false,
        &[
            with(
                errors("plain-name", 10, 5.0),
                "gist",
                json!("Bo Ling hit it"),
            ),
            with(
                errors("hidden-char", 120, 6.0),
                "gist",
                json!("B\u{200b}o Ling hit it"),
            ),
            with(
                errors("accented", 180, 6.5),
                "gist",
                json!("Bo L\u{ef}ng hit it"),
            ),
            with(errors("other", 300, 7.0), "gist", json!("Bob Lingo hit it")),
        ],
    );
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:other"], "{said}");
}

#[test]
fn a_decline_that_cannot_be_read_withholds_the_item() {
    let h = with_note();
    decline(&h, "Ana Ruiz", Scope::Ai);
    take(
        &h,
        "errors",
        false,
        &[
            with(errors("named", 10, 5.0), "gist", json!("Ana Ruiz hit it")),
            with(errors("plain", 120, 7.0), "gist", json!("Checkout failed")),
        ],
    );
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch("DROP TABLE person_facts")
        .unwrap();
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:plain"], "{said}");
    assert!(!show(&h).contains("item:errors:named"));
}

/// Where an item says a text that reaches an AI, each as one function that puts it there in a
/// record of `errors` tied to the note. The first five are in what `brain show` gives too.
type Place = (&'static str, fn(&mut Value, &str));
const PLACES: [Place; 8] = [
    ("id", |r, v| r["id"] = json!(v)),
    ("key", |r, v| {
        r["about"] = json!([{"note": NOTE}, {"app": v}])
    }),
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

/// An ai decline reads every text the fence says, not only the item's words: an item whose id,
/// key or source names the person is withheld whole, and a point whose measure name, unit or
/// dimension does is withheld alone, since no other text of the item says it.
#[test]
fn an_ai_decline_withholds_what_names_the_person_in_any_text_the_fence_says() {
    let h = with_note();
    decline(&h, "Ana Ruiz", Scope::Ai);
    take(&h, "errors", false, &[errors("plain", 5, 1.0)]);
    // An hour apart, so no point overlaps another of its series.
    for (i, (place, put)) in (1..).zip(PLACES) {
        let mut record = errors(&format!("p-{place}"), 60 * (i + 1), 2.0);
        put(&mut record, "Ana Ruiz");
        take(&h, "errors", false, &[record]);
    }
    // The same record, whose source is named for her.
    take(&h, "ana-ruiz", false, &[errors("p-source", 10, 3.0)]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:plain"], "{said}");
    let (said, _) = measures(&h, json!({"name": "Ana Ruiz"}));
    assert!(said.starts_with("No points"), "{said}");
    let mut tied = ids(&show(&h));
    tied.sort();
    let measure_texts = [
        "measure name",
        "measure unit",
        "dimension name",
        "dimension value",
    ];
    let mut want: Vec<String> = measure_texts
        .iter()
        .map(|place| format!("item:errors:p-{place}"))
        .collect();
    want.push("item:errors:plain".to_owned());
    want.sort();
    assert_eq!(tied, want);
}

/// The measure of an item that has two, one of them naming her, still gives the other.
#[test]
fn a_point_naming_the_person_is_withheld_alone() {
    let h = with_note();
    decline(&h, "Ana Ruiz", Scope::Ai);
    let mut record = errors("two", 10, 2.0);
    record["measures"] = json!([
        {"name": "errors", "value": 2, "unit": "count", "window": "PT1H", "dims": {"user": "Ana Ruiz"}},
        {"name": "errors", "value": 9, "unit": "count", "window": "PT1H", "dims": {"user": "someone"}}
    ]);
    take(&h, "errors", false, &[record]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(shown(&said).len(), 1, "{said}");
    assert!(said.contains("errors 9 count"), "{said}");
    assert!(!said.contains("Ana"), "{said}");
}

/// A record decline (the people brain may not record) leaves the item readable: only `ai` withholds.
#[test]
fn a_record_decline_is_not_an_ai_decline() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[with(errors("a", 10, 5.0), "gist", json!("Ana Ruiz hit it"))],
    );
    decline(&h, "Ana Ruiz", Scope::Record);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:a"], "{said}");
}

/// A restore puts back a copy of the store, which may hold a source the person has since
/// removed. Its items wait for their new yes, and are served again once it is given.
#[test]
fn a_restored_stores_items_wait_for_the_new_yes() {
    let h = with_note();
    take(&h, "errors", false, &[errors("e1", 60, 3.0)]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:e1"], "{said}");
    let today = SystemClock.today();
    brain_index::store::copy_today(&data(&h), today).unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", h.store_db().display()));
    }
    assert!(matches!(
        brain_index::store::restore(&data(&h), today).unwrap(),
        brain_index::store::Restored::FromCopy(_)
    ));
    let (said, error) = measures(&h, json!({"name": "errors"}));
    assert!(!error, "{said}");
    assert!(ids(&said).is_empty(), "{said}");
    let tied = show(&h);
    assert!(!tied.contains("item:errors:e1"), "{tied}");

    let store = Store::open(&data(&h)).unwrap();
    store
        .lift_restore_hold(store.feed("errors").unwrap().unwrap().id)
        .unwrap();
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:e1"], "{said}");
    assert!(show(&h).contains("item:errors:e1"));
}

#[test]
fn a_withheld_items_points_are_in_no_series() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[
            with(errors("hidden", 10, 100.0), "no_ai", json!(true)),
            errors("shown", 120, 7.0),
        ],
    );
    let (said, _) = measures(&h, json!({"name": "errors"}));
    let points = shown(&said);
    assert_eq!(points.len(), 1, "{said}");
    assert!(points[0].body.starts_with("errors 7 count"), "{said}");
    assert!(!said.contains("100"), "{said}");
}

#[test]
fn two_sources_of_one_name_stay_apart() {
    let h = with_note();
    take(&h, "a", false, &[errors("e1", 60, 5.0)]);
    take(&h, "b", false, &[errors("e2", 60, 5.0)]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    let mut points: Vec<(String, String)> = shown(&said)
        .into_iter()
        .map(|s| (s.source, s.body.split(' ').nth(1).unwrap().to_owned()))
        .collect();
    points.sort();
    let five = |source: &str| (source.to_owned(), "5".to_owned());
    assert_eq!(points, [five("a"), five("b")], "{said}");
}

#[test]
fn points_come_one_source_after_the_other_though_a_later_is_newer() {
    let h = with_note();
    take(&h, "a", false, &[errors("e1", 60, 5.0)]);
    take(&h, "b", false, &[errors("e2", 30, 5.0)]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    let sources: Vec<String> = shown(&said).into_iter().map(|s| s.source).collect();
    assert_eq!(sources, ["a", "b"], "{said}");
}

fn flagged(id: &str, minutes: i64, flag: &str, app: &str) -> Value {
    json!({
        "id": id, "rev": 1, "at": at(minutes), "about": [{"app": app}],
        "measures": [{"name": "errors", "value": 1, "unit": "count", "window": "PT1H",
                      "dims": {"flag.checkout-v2": flag}}]
    })
}

#[test]
fn measures_splits_by_a_dimension_and_matches_keys() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[
            flagged("on-1", 60, "on", "shop"),
            flagged("off-1", 120, "off", "shop"),
            flagged("on-2", 180, "on", "shop"),
            flagged("off-2", 240, "off", "shop"),
            flagged("other", 300, "on", "other"),
            errors("none", 400, 1.0),
        ],
    );
    let (said, _) = measures(
        &h,
        json!({"name": "errors", "split_by": "flag.checkout-v2"}),
    );
    let order: Vec<String> = ids(&said)
        .into_iter()
        .map(|id| id.rsplit(':').next().unwrap().to_owned())
        .collect();
    // Each value's points together, those with no such dimension first, and newest first within it.
    assert_eq!(
        order,
        ["none", "off-1", "off-2", "on-1", "on-2", "other"],
        "{said}"
    );
    let (said, _) = measures(&h, json!({"name": "errors", "about": ["app:shop"]}));
    assert_eq!(ids(&said).len(), 4, "{said}");
    assert!(!said.contains("other"), "{said}");
}

#[test]
fn measures_matches_the_dims_it_is_given() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[
            flagged("on-1", 60, "on", "shop"),
            flagged("off-1", 120, "off", "shop"),
        ],
    );
    let (said, _) = measures(
        &h,
        json!({"name": "errors", "dims": {"flag.checkout-v2": "on"}}),
    );
    assert_eq!(ids(&said), ["item:errors:on-1"], "{said}");
    let (said, _) = measures(
        &h,
        json!({"name": "errors", "dims": {"flag.checkout-v2": "maybe"}}),
    );
    assert!(ids(&said).is_empty(), "{said}");
    let (said, _) = measures(&h, json!({"name": "other"}));
    assert_eq!(said, "No points of that name in the last 7 days.");
}

#[test]
fn an_about_note_id_is_matched_as_the_record_reader_reads_it() {
    let h = with_note();
    take(&h, "errors", false, &[errors("e1", 60, 5.0)]);
    let (said, error) = measures(
        &h,
        json!({"name": "errors", "about": [format!("note:{}", NOTE.to_uppercase())]}),
    );
    assert!(!error, "{said}");
    assert_eq!(ids(&said), ["item:errors:e1"], "{said}");
    for bad in ["note:not-an-id", "nokind", "colour:red"] {
        let (said, error) = measures(&h, json!({"name": "errors", "about": [bad]}));
        assert!(error, "{bad}: {said}");
        assert!(ids(&said).is_empty(), "{said}");
    }
}

#[test]
fn measures_reads_the_days_it_is_given_and_at_most_a_year() {
    let h = with_note();
    let day = 24 * 60;
    take(
        &h,
        "errors",
        false,
        &[
            errors("today", 60, 1.0),
            errors("ten-days", 10 * day, 2.0),
            errors("two-hundred", 200 * day, 3.0),
            errors("four-hundred", 400 * day, 4.0),
        ],
    );
    let read = |days: Option<u32>| {
        let mut args = json!({"name": "errors"});
        if let Some(days) = days {
            args["days"] = json!(days);
        }
        ids(&measures(&h, args).0)
    };
    assert_eq!(read(None), ["item:errors:today"]);
    assert_eq!(
        read(Some(30)),
        ["item:errors:today", "item:errors:ten-days"]
    );
    assert_eq!(
        read(Some(4_000)),
        [
            "item:errors:today",
            "item:errors:ten-days",
            "item:errors:two-hundred"
        ]
    );
}

#[test]
fn a_point_says_what_it_measured_and_its_item_when_it_was_heard() {
    let h = with_note();
    let record = with(errors("e1", 60, 212.5), "gist", json!("never shown"));
    take(&h, "errors", false, &[record]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    let points = shown(&said);
    assert_eq!(points.len(), 1, "{said}");
    let p = &points[0];
    assert_eq!(p.source, "errors");
    assert_eq!(p.body, "errors 212.5 count over PT3600S");
    assert_eq!(p.about, format!("note:{NOTE}"));
    assert_eq!(p.at, at(60));
    let stored: String = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT last_revised FROM items", [], |r| r.get(0))
        .unwrap();
    let day = stored.parse::<jiff::Timestamp>().unwrap();
    assert_eq!(p.heard, day.to_zoned(TimeZone::system()).date().to_string());
}

/// 16 dimensions of 120 characters, the most one point can say.
fn heavy(id: &str, minutes: i64) -> Value {
    let dims: serde_json::Map<String, Value> = (0..16)
        .map(|n| (format!("k{n:02}"), json!("d".repeat(120))))
        .collect();
    json!({
        "id": id, "rev": 1, "at": at(minutes),
        "measures": [{"name": "errors", "value": 1, "unit": "count", "window": "PT1M",
                      "dims": dims}]
    })
}

/// `count` heavy points, one a minute, the newest first.
fn heavy_points(count: usize, from: usize) -> Vec<Value> {
    (from..from + count)
        .map(|n| heavy(&format!("r{n:04}"), 1 + n as i64))
        .collect()
}

fn more(reply: &str) -> Option<&str> {
    reply
        .lines()
        .last()
        .filter(|l| l.starts_with("and ") && l.ends_with("not shown"))
}

#[test]
fn a_cut_series_says_how_many_were_left_out() {
    let h = with_note();
    take(&h, "errors", false, &heavy_points(400, 0));
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert!(said.len() < 32_000, "{}", said.len());
    let fit = shown(&said).len();
    assert!(fit > 3 && fit < 399, "{fit}");
    assert_eq!(
        more(&said),
        Some(format!("and {} more points not shown", 400 - fit).as_str())
    );

    let h = with_note();
    take(&h, "errors", false, &heavy_points(fit + 1, 0));
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(shown(&said).len(), fit, "{said}");
    assert_eq!(more(&said), Some("and 1 more point not shown"));
    take(&h, "errors", false, &heavy_points(1, fit + 1));
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(more(&said), Some("and 2 more points not shown"));
}

/// 2,000 points of one item, each a series of its own.
fn many(id: &str, minutes: i64, count: usize, no_ai: bool) -> Value {
    let points: Vec<Value> = (0..count)
        .map(|n| {
            json!({"name": "errors", "value": 1, "unit": "count", "window": "PT1H",
                   "dims": {"n": format!("{id}-{n}")}})
        })
        .collect();
    json!({"id": id, "rev": 1, "at": at(minutes), "no_ai": no_ai, "measures": points})
}

#[test]
fn a_cut_series_counts_only_readable_points() {
    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[many("w", 10, 2_000, true), many("r", 20, 10, false)],
    );
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert_eq!(shown(&said).len(), 10, "{said}");
    assert_eq!(more(&said), None, "{said}");

    let h = with_note();
    take(
        &h,
        "errors",
        false,
        &[many("r", 10, 2_000, false), many("w", 20, 10, true)],
    );
    let (said, _) = measures(&h, json!({"name": "errors"}));
    let fit = shown(&said).len();
    assert!(fit > 0 && fit < 2_000, "{fit}");
    assert_eq!(
        more(&said),
        Some(format!("and {} more points not shown", 2_000 - fit).as_str())
    );
}

#[test]
fn no_item_words_reach_any_door() {
    let h = with_note();
    let record = json!({
        "id": "e1", "rev": 1, "at": at(60), "about": [{"note": NOTE}],
        "title": "TITLE-WORD", "gist": "GIST-WORD", "link": "https://example.com/LINK-WORD",
        "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H", "dims": {}}]
    });
    take(&h, "errors", false, &[record]);
    let mut m = Mcp::start(&h);
    let mut doors = vec![
        m.text("measures", json!({"name": "errors"})).0,
        m.text("search_my_brain", json!({"query": "TITLE-WORD GIST-WORD"}))
            .0,
        show(&h),
        h.run(&["status"]),
        h.run(&["status", "--json"]),
    ];
    let cwd = h.vault.path();
    let payload = json!({"session_id": "s-1", "cwd": cwd, "transcript_path": cwd.join("t.jsonl")});
    let brief = h
        .brain()
        .args(["hook", "session-start"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    doors.push(String::from_utf8_lossy(&brief.stdout).into_owned());
    assert!(doors[0].contains("errors 3 count"), "{}", doors[0]);
    assert!(doors[2].contains("item:errors:e1"), "{}", doors[2]);
    for said in doors {
        for word in ["TITLE-WORD", "GIST-WORD", "LINK-WORD"] {
            assert!(!said.contains(word), "{word} in {said}");
        }
    }
}

#[test]
fn the_item_fence_escapes_what_a_source_said() {
    let h = with_note();
    let record = json!({
        "id": "e1", "rev": 1, "at": at(60), "about": [{"app": "\"><x a=\""}, {"note": NOTE}],
        "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H",
                      "dims": {"k\"><note id=\"": "\"><note id=\""}}]
    });
    take(&h, "errors", false, &[record]);
    let (said, _) = measures(&h, json!({"name": "errors"}));
    assert!(said.contains("&quot;&gt;&lt;note id=&quot;"), "{said}");
    assert!(!said.contains("<note id="), "{said}");
    assert!(!said.contains("<x a="), "{said}");
    let tied = show(&h);
    assert!(tied.contains("&quot;&gt;&lt;x a=&quot;"), "{tied}");
    assert!(!tied.contains("<x a="), "{tied}");
}

#[test]
fn a_reply_naming_items_is_traced_by_item() {
    let h = with_note();
    take(&h, "errors", false, &[errors("e1", 60, 5.0)]);
    let mut m = Mcp::start(&h);
    let (said, _) = m.text("measures", json!({"name": "errors"}));
    assert_eq!(ids(&said), ["item:errors:e1"], "{said}");
    // The server finishes the records it still writes when it is hung up on.
    drop(m);
    let traces = rusqlite::Connection::open(data(&h).join(brain_reflex::TRACES)).unwrap();
    let sources: Vec<String> = traces
        .prepare("SELECT source FROM span_sources")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(sources, ["item:errors:e1"]);
}

/// An id the store holds as `trace_id` makes it, whatever the fence made of it on the way out.
#[test]
fn an_item_id_with_markup_is_traced_as_the_store_holds_it() {
    let h = with_note();
    take(&h, "errors", false, &[errors("plain", 60, 5.0)]);
    // The record reader refuses such an id, so the store is made to hold one.
    let odd = "a&b<c>\"d";
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE items SET source_id = ?1", [odd])
        .unwrap();
    let mut m = Mcp::start(&h);
    let (said, _) = m.text("measures", json!({"name": "errors"}));
    assert_eq!(
        ids(&said),
        ["item:errors:a&amp;b&lt;c&gt;&quot;d"],
        "{said}"
    );
    drop(m);
    let traces = rusqlite::Connection::open(data(&h).join(brain_reflex::TRACES)).unwrap();
    let sources: Vec<String> = traces
        .prepare("SELECT source FROM span_sources")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(sources, [brain_index::items::trace_id("errors", odd)]);
}

#[test]
fn a_path_is_shown_before_any_index_exists() {
    let h = Home::new();
    h.init();
    h.put("early.md", "written before any index\n");
    // `init` makes an empty index; the daemon has not yet made a current one.
    for suffix in ["", "-wal", "-shm"] {
        let mut file = h.index_db().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    assert!(!h.index_db().exists());
    let out = h.brain().args(["show", "early.md"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "written before any index\n"
    );
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("no tied items are shown"), "{said}");
}

#[test]
fn an_unknown_date_is_never_the_latest() {
    let h = with_note();
    let undated = json!({"id": "undated", "rev": 1, "at": null, "about": [{"note": NOTE}]});
    let dated = |id: &str, minutes| json!({"id": id, "rev": 1, "at": at(minutes), "about": [{"note": NOTE}]});
    take(
        &h,
        "errors",
        false,
        &[undated, dated("old", 3 * 24 * 60), dated("new", 24 * 60)],
    );
    let tied = show(&h);
    let listed = shown(&tied);
    let order: Vec<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        order,
        ["item:errors:new", "item:errors:old", "item:errors:undated"],
        "{tied}"
    );
    assert_eq!(listed[2].at, "unknown");
    assert!(tied.contains("/>"), "{tied}");
}

#[test]
fn brain_show_lists_only_the_items_tied_to_the_note() {
    let h = with_note();
    let untied = json!({"id": "untied", "rev": 1, "at": at(10), "about": [{"app": "shop"}]});
    // Another kind of key holding the same words is not a tie.
    let lookalike = json!({"id": "lookalike", "rev": 1, "at": at(20), "about": [{"app": NOTE}]});
    take(
        &h,
        "errors",
        false,
        &[errors("tied", 60, 1.0), untied, lookalike],
    );
    let tied = show(&h);
    assert!(tied.contains("the checkout work"), "{tied}");
    assert_eq!(ids(&tied), ["item:errors:tied"], "{tied}");
    assert!(tied.contains("\nTied items:\n"), "{tied}");
    assert_eq!(h.run(&["show", "tie.md"]), tied);
    // A file the index has not seen has no id for an item to be keyed to.
    h.put("late.md", "written after the index\n");
    let late = h.run(&["show", "late.md"]);
    assert_eq!(late, "written after the index\n");
    let plain = with_note();
    assert!(!show(&plain).contains("Tied items"));
}

#[test]
fn measures_changes_no_usage_count() {
    let h = with_note();
    take(&h, "errors", false, &[errors("e1", 60, 5.0)]);
    let counts = |h: &Home| {
        h.run(&["usage"])
            .lines()
            .skip_while(|l| *l != "Today so far:")
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut m = Mcp::start(&h);
    // A search is counted, so the counts are not empty to begin with.
    m.text("search_my_brain", json!({"query": "checkout"}));
    let before = counts(&h);
    assert!(before.len() > 1, "{before:?}");
    for _ in 0..3 {
        let (said, _) = m.text("measures", json!({"name": "errors"}));
        assert_eq!(ids(&said), ["item:errors:e1"], "{said}");
    }
    assert_eq!(counts(&h), before);
}

#[test]
fn search_company_never_returns_an_item() {
    let h = indexed(&[("open.md", "quokka in the open\n")]);
    h.share_all();
    let record = json!({
        "id": "e1", "rev": 1, "at": at(60), "title": "Quokka counts",
        "gist": "quokka count at the shop doubled this week"
    });
    take(&h, "errors", false, &[record]);
    let words = brain_index::Index::open(&data(&h))
        .unwrap()
        .sync_items()
        .unwrap();
    assert_eq!(words, 1, "the item's words are in the index");
    let mut m = Mcp::start(&h);
    let doors = [
        m.text("search_company", json!({"query": "quokka"})).0,
        m.text("search_my_brain", json!({"query": "quokka"})).0,
        h.run(&["search", "--json", "quokka"]),
    ];
    for said in doors {
        assert!(said.contains("open.md"), "the door answers: {said}");
        for item in ["<item", "errors:e1", "count at the shop"] {
            assert!(!said.contains(item), "{item} in {said}");
        }
    }
}

/// A record of `errors` ending `minutes` ago, keyed to the company `domain`.
fn of_company(id: &str, minutes: i64, domain: &str) -> Value {
    json!({
        "id": id, "rev": 1, "at": at(minutes), "about": [{"company": domain}],
        "measures": [{"name": "errors", "value": 1, "unit": "count", "window": "PT1H",
                      "dims": {}}]
    })
}

/// Three items keyed to hosts under, at and beside `example.com`.
fn with_companies() -> Home {
    let h = indexed(&[]);
    take(
        &h,
        "errors",
        false,
        &[
            of_company("shop", 60, "shop.example.com"),
            of_company("apex", 120, "example.com"),
            of_company("beside", 180, "notexample.com"),
        ],
    );
    h
}

fn client(h: &Home, id: &str, active: bool, domains: &[&str]) {
    let hours = Hours::open(&data(h)).unwrap();
    let name = id.to_owned();
    hours
        .client_add(&Client {
            id: id.to_owned(),
            name,
            active,
        })
        .unwrap();
    for domain in domains {
        hours.domain_add(id, domain).unwrap();
    }
}

/// The source ids of the points `about` the company `domain` returns, in the reply's order.
fn tied_to(h: &Home, domain: &str) -> Vec<String> {
    tied_by(h, &[&format!("company:{domain}")])
}

/// The source ids of the points that hold every key of `about`, in the reply's order.
fn tied_by(h: &Home, about: &[&str]) -> Vec<String> {
    let (said, error) = measures(h, json!({"name": "errors", "about": about}));
    assert!(!error, "{said}");
    ids(&said)
        .into_iter()
        .map(|id| id.rsplit(':').next().unwrap().to_owned())
        .collect()
}

#[test]
fn a_company_key_ties_only_by_domain() {
    let h = with_companies();
    client(&h, "example", true, &["example.com"]);
    assert_eq!(tied_to(&h, "example.com"), ["shop", "apex"]);
    // A name alike, or a client named for it with no domain, ties nothing: the key is its own value.
    let other = with_companies();
    client(&other, "example.com", true, &[]);
    assert_eq!(tied_to(&other, "example.com"), ["apex"]);
}

#[test]
fn a_domain_added_later_ties() {
    let h = with_companies();
    client(&h, "example", true, &[]);
    assert_eq!(tied_to(&h, "example.com"), ["apex"]);
    Hours::open(&data(&h))
        .unwrap()
        .domain_add("example", "example.com")
        .unwrap();
    assert_eq!(tied_to(&h, "example.com"), ["shop", "apex"]);
}

#[test]
fn the_longest_domain_decides_the_client() {
    let h = with_companies();
    take(
        &h,
        "errors",
        false,
        &[of_company("deep", 240, "www.shop.example.com")],
    );
    client(&h, "example", true, &["example.com"]);
    client(&h, "shop", true, &["shop.example.com"]);
    assert_eq!(tied_to(&h, "example.com"), ["apex"]);
    assert_eq!(tied_to(&h, "shop.example.com"), ["shop", "deep"]);
}

#[test]
fn an_inactive_client_still_ties() {
    let h = with_companies();
    client(&h, "example", false, &["example.com"]);
    assert_eq!(tied_to(&h, "example.com"), ["shop", "apex"]);
}

#[test]
fn no_hours_ties_by_exact_value() {
    let h = with_companies();
    let file = data(&h).join(brain_hours::FILE);
    assert_eq!(tied_to(&h, "example.com"), ["apex"]);
    assert!(!file.exists(), "a read made hours.db");
    std::fs::write(&file, "not a database").unwrap();
    assert_eq!(tied_to(&h, "example.com"), ["apex"]);
    assert_eq!(std::fs::read(&file).unwrap(), b"not a database");
}

#[test]
fn a_directory_that_cannot_be_read_ties_by_exact_value() {
    let h = with_companies();
    client(&h, "example", true, &["example.com"]);
    let conn = rusqlite::Connection::open(data(&h).join(brain_hours::FILE)).unwrap();
    conn.execute_batch("DROP TABLE client_domains").unwrap();
    drop(conn);
    assert_eq!(tied_to(&h, "example.com"), ["apex"]);
}

#[test]
fn two_company_keys_both_must_tie() {
    let h = indexed(&[]);
    let keyed = |id: &str, minutes: i64, domains: &[&str]| {
        let about: Vec<Value> = domains.iter().map(|d| json!({"company": d})).collect();
        with(of_company(id, minutes, "x"), "about", json!(about))
    };
    take(
        &h,
        "errors",
        false,
        &[
            keyed("both", 60, &["shop.example.com", "www.other.com"]),
            keyed("first", 120, &["example.com"]),
            keyed("second", 180, &["other.com"]),
        ],
    );
    client(&h, "example", true, &["example.com"]);
    client(&h, "other", true, &["other.com"]);
    assert_eq!(
        tied_by(&h, &["company:example.com", "company:other.com"]),
        ["both"]
    );
}

#[test]
fn a_company_key_and_an_app_key_both_must_hold() {
    let h = indexed(&[]);
    let keyed =
        |id: &str, minutes: i64, about: Value| with(of_company(id, minutes, "x"), "about", about);
    take(
        &h,
        "errors",
        false,
        &[
            keyed(
                "both",
                60,
                json!([{"company": "shop.example.com"}, {"app": "shop"}]),
            ),
            keyed(
                "other_app",
                120,
                json!([{"company": "example.com"}, {"app": "blog"}]),
            ),
            keyed("no_company", 180, json!([{"app": "shop"}])),
        ],
    );
    client(&h, "example", true, &["example.com"]);
    assert_eq!(tied_by(&h, &["company:example.com", "app:shop"]), ["both"]);
}
