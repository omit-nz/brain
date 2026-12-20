//! `brain hours` and the `hours` tool: a week's minutes per client, the person's fixes, and that
//! neither says anything a window showed. Hours here come through the bridge, from a file the
//! test made.

use std::fs;

use serde_json::{Value, json};

use crate::hours_bridge::{Bridge, DAY, NOW, Seg, T, add, seg, stamp};
use crate::mcp::Mcp;

/// Days are counted from 04:00 UTC, whatever zone the tests run in.
const UTC: (&str, &str) = ("TZ", "UTC");
/// The week `T` is in, by its Monday.
const WEEK: &str = "2026-11-02";

/// `brain <args>` at `NOW`, with days counted in UTC: what it printed.
fn brain(b: &Bridge, args: &[&str]) -> String {
    brain_at(b, NOW, args)
}

fn brain_at(b: &Bridge, now: i64, args: &[&str]) -> String {
    let out =
        b.h.brain()
            .args(["--now", &stamp(now)])
            .args(args)
            .env(UTC.0, UTC.1)
            .output()
            .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "brain {args:?}: {err}");
    String::from_utf8(out.stdout).unwrap()
}

fn week(b: &Bridge) -> Value {
    serde_json::from_str(&brain(b, &["hours", "--week", WEEK, "--json"])).unwrap()
}

fn tool(b: &Bridge) -> Mcp {
    Mcp::start_with(&b.h, &[UTC])
}

/// Three minutes on Acme's site and two in a terminal nothing places on the Monday, ten in a
/// window named for Borealis on the Tuesday.
fn counted() -> Bridge {
    let b = Bridge::with(&[
        Seg {
            url: "https://acme.example.test/a",
            ..seg("web", "test.browser", "Home", T, 180)
        },
        seg("none", "test.term", "zsh", T + 300, 120),
        seg("title", "test.chat", "Borealis kickoff", T + DAY, 600),
    ]);
    b.pass(NOW);
    b
}

fn client(id: &str, name: &str, by_source: [u32; 4]) -> Value {
    let [rules, model, person, import] = by_source;
    json!({
        "id": id, "name": name, "minutes": by_source.iter().sum::<u32>(),
        "by_source": {"rules": rules, "model": model, "person": person, "import": import},
    })
}

fn day(day: &str, clients: Value, unassigned: u32) -> Value {
    json!({
        "day": day, "clients": clients, "unassigned_minutes": unassigned, "reviewed": false,
        "model": {"calls": 0, "tokens_in": 0, "tokens_out": 0, "cost_usd": 0},
    })
}

fn rest_of_the_week() -> Vec<Value> {
    ["04", "05", "06", "07", "08"]
        .iter()
        .map(|d| day(&format!("2026-11-{d}"), json!([]), 0))
        .collect()
}

fn accuracy(attributed: u32, moved: u32, unassigned: u32, active: u32) -> Value {
    json!({
        "attributed_minutes": attributed, "moved_minutes": moved,
        "unassigned_minutes": unassigned, "active_minutes": active,
    })
}

#[test]
fn hours_json_shape() {
    let b = counted();
    let mut days = vec![
        day(WEEK, json!([client("c1", "Acme", [3, 0, 0, 0])]), 2),
        day(
            "2026-11-03",
            json!([client("c2", "Borealis", [10, 0, 0, 0])]),
            0,
        ),
    ];
    days.extend(rest_of_the_week());
    let want = json!({
        "week": WEEK,
        "days": days,
        "accuracy": accuracy(13, 0, 2, 15),
        "gap": null,
    });
    assert_eq!(week(&b), want);
    // With no week named, the one the clock is in: a Monday before 04:00 is still last week.
    let monday_early = T + 7 * DAY - 19 * 3_600;
    let said = brain_at(&b, monday_early, &["hours", "--json"]);
    assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), want);
    let said = brain(&b, &["hours", "--json"]);
    let this: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(this["week"], "2026-11-09");

    assert_eq!(
        brain(&b, &["hours", "--week", "2026-11-05"]),
        "hours: the week of 2026-11-02, not reviewed\n\
         2026-11-02  Acme 0 h 3 min, unassigned 0 h 2 min\n\
         2026-11-03  Borealis 0 h 10 min\n"
    );
    assert_eq!(
        brain(&b, &["hours"]),
        "hours: the week of 2026-11-09, not reviewed\nnothing counted\n"
    );
}

#[test]
fn move_writes_person_spans() {
    let b = counted();
    let mut m = tool(&b);
    let moved = |m: &mut Mcp, start: i64, end: i64, to: &str| {
        m.text(
            "hours",
            json!({"action": "move", "start": stamp(start), "end": stamp(end), "to": to}),
        )
    };
    // Half of Tuesday's ten minutes was Acme's, and one of Monday's three was nobody's.
    let (said, err) = moved(&mut m, T + DAY, T + DAY + 300, "c1");
    assert!(!err, "{said}");
    assert_eq!(said, "hours: that time is now Acme's");
    let (said, err) = moved(&mut m, T, T + 60, "out");
    assert!(!err, "{said}");
    assert_eq!(said, "hours: that time is out of the count");

    let got = week(&b);
    assert_eq!(
        got["days"][0],
        day(WEEK, json!([client("c1", "Acme", [2, 0, 0, 0])]), 2)
    );
    let tuesday = json!([
        client("c1", "Acme", [0, 0, 5, 0]),
        client("c2", "Borealis", [5, 0, 0, 0]),
    ]);
    assert_eq!(got["days"][1], day("2026-11-03", tuesday, 0));
    assert_eq!(got["accuracy"], accuracy(13, 6, 2, 15));

    for (start, end, to, why) in [
        (T, T + 60, "nope", "no client nope"),
        (T + 60, T, "c1", "ends after it starts"),
    ] {
        let (said, err) = moved(&mut m, start, end, to);
        assert!(err && said.contains(why), "{said}");
    }
    let (said, err) = m.text(
        "hours",
        json!({"action": "move", "start": stamp(T), "to": "c1"}),
    );
    assert!(err && said.contains("move needs end"), "{said}");
    let (said, err) = m.text(
        "hours",
        json!({"action": "move", "start": "monday", "end": stamp(T), "to": "c1"}),
    );
    assert!(err && said.contains("start is not a time"), "{said}");
    assert_eq!(week(&b), got);

    // With hours off nothing is moved, and the tool says so.
    b.switch("off");
    let (said, err) = moved(&mut m, T + 120, T + 180, "c2");
    assert!(err && said.contains("hours are off"), "{said}");
    b.switch("on");
    assert_eq!(week(&b), got);
}

#[test]
fn the_tool_shows_a_week_with_its_unassigned_stretches() {
    let b = counted();
    let mut m = tool(&b);
    let (said, err) = m.text("hours", json!({"action": "week", "week": "2026-11-04"}));
    assert!(!err, "{said}");
    let mut want = week(&b);
    want["unassigned"] = json!([{
        "start": "2026-11-02T22:05:00+00:00",
        "end": "2026-11-02T22:07:00+00:00",
        "app_type": "terminal",
    }]);
    assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), want);
    let (said, err) = m.text("hours", json!({"action": "sum"}));
    assert!(err && said.contains("week, move or reopen"), "{said}");
}

fn lock(b: &Bridge) {
    b.hours()
        .execute(
            "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES (?1, 1, 1)",
            [WEEK],
        )
        .unwrap();
}

#[test]
fn move_on_locked_week_is_refused() {
    let b = counted();
    lock(&b);
    let before = week(&b);
    assert_eq!(before["days"][0]["reviewed"], true);
    assert_eq!(before["days"][6]["reviewed"], true);
    let mut m = tool(&b);
    let args = json!({"action": "move", "start": stamp(T), "end": stamp(T + 60), "to": "c2"});
    let (said, err) = m.text("hours", args);
    assert!(err, "{said}");
    assert!(
        said.contains("that week is reviewed; reopen asks the person to open it again"),
        "{said}"
    );
    assert_eq!(week(&b), before);
    assert!(
        brain(&b, &["hours", "--week", WEEK])
            .starts_with("hours: the week of 2026-11-02, reviewed\n")
    );
}

#[cfg(unix)]
#[test]
fn reopen_needs_the_window() {
    use crate::clients::window::{daemon, shown, stub};
    use crate::daemon::until;

    let b = counted();
    let no = stub(&b.h, 1, 0);
    let yes = stub(&b.h, 0, 0);
    let reopen = |window: &str| {
        let mut m = Mcp::start_with(&b.h, &[UTC, ("BRAIN_TEST_DIALOG", window)]);
        m.text("hours", json!({"action": "reopen", "week": WEEK}))
    };
    let (said, err) = reopen(&no);
    assert!(!err, "{said}");
    assert_eq!(said, "hours: that week is not reviewed, so it is open");

    lock(&b);
    let (said, err) = reopen(&no);
    assert!(!err, "{said}");
    assert_eq!(
        said,
        "hours: a window asks the person whether to open that week again"
    );
    let d = daemon(&b.h, &no);
    until("the window", || shown(&b.h).len() == 1, || d.stderr());
    assert_eq!(
        shown(&b.h),
        vec!["Open your hours for the week of 2 November 2026 again, so they can be changed?"]
    );
    let kept = |key: &str| -> bool {
        b.hours()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key = ?1)",
                [key],
                |r| r.get(0),
            )
            .unwrap()
    };
    until("the no kept", || !kept("reopen"), || d.stderr());
    drop(d);
    assert_eq!(week(&b)["days"][0]["reviewed"], true);
    // A no is an answer: nothing asks again until someone does. With the switch unanswered, the
    // next daemon's first window is its question, which a week still waiting would come before.
    b.hours()
        .execute("DELETE FROM settings WHERE key = 'hours'", [])
        .unwrap();
    let d = daemon(&b.h, &yes);
    until("the next window", || shown(&b.h).len() == 2, || d.stderr());
    until("the switch kept", || kept("hours"), || d.stderr());
    // And the reopen is not asked after it either: a week waiting comes before the switch, so
    // with the switch unanswered again the window after is its question once more.
    b.hours()
        .execute("DELETE FROM settings WHERE key = 'hours'", [])
        .unwrap();
    until("the window after", || shown(&b.h).len() == 3, || d.stderr());
    until("the switch kept again", || kept("hours"), || d.stderr());
    drop(d);
    let asked = shown(&b.h);
    let reopens: Vec<_> = asked
        .iter()
        .filter(|text| text.starts_with("Open your hours"))
        .collect();
    assert_eq!(reopens.len(), 1, "{asked:?}");

    reopen(&yes);
    let d = daemon(&b.h, &yes);
    let open = || week(&b)["days"][0]["reviewed"] == false;
    until("the week opened", open, || d.stderr());
}

/// The window names one week, and its yes opens that week, whatever is asked for while it is
/// open.
#[cfg(unix)]
#[test]
fn a_reopen_window_answers_for_the_week_it_showed() {
    use crate::clients::window::{daemon, held, shown};
    use crate::daemon::until;

    const NEXT: &str = "2026-11-09";
    let b = counted();
    lock(&b);
    b.hours()
        .execute(
            "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES (?1, 1, 1)",
            [NEXT],
        )
        .unwrap();
    let (slow, release) = held(&b.h, 0);
    let reopen = |week: &str| {
        let mut m = Mcp::start_with(&b.h, &[UTC, ("BRAIN_TEST_DIALOG", &slow)]);
        m.text("hours", json!({"action": "reopen", "week": week}))
    };
    let locked = |monday: &str| -> bool {
        let reviewed = "SELECT locked_at_ms IS NOT NULL FROM weeks WHERE monday = ?1";
        b.hours()
            .query_row(reviewed, [monday], |r| r.get(0))
            .unwrap()
    };
    reopen(WEEK);
    let d = daemon(&b.h, &slow);
    until("the window", || shown(&b.h).len() == 1, || d.stderr());
    assert!(shown(&b.h)[0].contains("2 November 2026"));
    reopen(NEXT);
    // The later week is asked for while the first window is still open, and then answered.
    fs::write(&release, "").unwrap();
    until(
        "the second window",
        || shown(&b.h).len() == 2,
        || d.stderr(),
    );
    assert!(!locked(WEEK), "the yes was to the week of 2 November");
    assert!(
        locked(NEXT),
        "nobody has answered for the week of 9 November"
    );
    // The week asked for while the window was open gets a window of its own.
    fs::write(&release, "").unwrap();
    assert!(
        shown(&b.h)[1].contains("9 November 2026"),
        "{:?}",
        shown(&b.h)
    );
    until("the later week opened", || !locked(NEXT), || d.stderr());
}

#[test]
fn hours_outputs_carry_no_screen_metadata() {
    let canary = "CANARY-7f3a";
    let b = Bridge::new();
    let conn = b.capture();
    conn.execute(
        "INSERT INTO screen_apps(bundle_id, name, type) VALUES (?1, ?1, 'terminal')",
        [format!("test.{canary}")],
    )
    .unwrap();
    let term = format!("test.{canary}");
    let rows = [
        (
            "web",
            "test.browser",
            format!("Acme {canary}"),
            format!("https://acme.example.test/{canary}"),
        ),
        (
            "term",
            term.as_str(),
            format!("{canary} zsh"),
            String::new(),
        ),
    ];
    for (n, (uid, app, title, url)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO screen_segments(uid, device, bundle_id, title, url, started_at, ended_at,
                 private) VALUES (?1, 'mac', ?2, ?3, ?4, ?5, ?6, 0)",
            rusqlite::params![
                uid,
                app,
                title,
                url,
                T + 300 * n as i64,
                T + 300 * n as i64 + 120
            ],
        )
        .unwrap();
    }
    drop(conn);
    let mut said = vec![b.pass(NOW)];
    for args in [
        &["hours"][..],
        &["hours", "--json"],
        &["hours", "--week", WEEK],
        &["hours", "--week", WEEK, "--json"],
    ] {
        said.push(brain(&b, args));
    }
    let mut m = tool(&b);
    for args in [
        json!({"action": "week", "week": WEEK}),
        json!({"action": "move", "start": stamp(T + 300), "end": stamp(T + 360), "to": "c1"}),
        json!({"action": "reopen", "week": WEEK}),
        json!({"action": "week", "week": WEEK}),
    ] {
        said.push(m.text("hours", args).0);
    }
    // Something was counted, so there was something to leak.
    let shown: Value = serde_json::from_str(&said[5]).unwrap();
    assert_eq!(shown["days"][0]["clients"][0]["minutes"], 2);
    assert_eq!(shown["unassigned"][0]["app_type"], "terminal");
    for text in &said {
        for word in [canary, "test.browser", "acme.example.test", "zsh"] {
            assert!(!text.contains(word), "{word} in: {text}");
        }
    }
}

#[test]
fn a_gap_is_shown_never_a_zero() {
    let b = counted();
    assert_eq!(week(&b)["gap"], Value::Null);
    fs::remove_file(&b.old).unwrap();
    b.pass(NOW + 3_600);
    let gap = json!({"since": "2026-11-10T00:00:00Z", "why": "the capture's file is not there"});
    assert_eq!(week(&b)["gap"], gap);
    let said = brain(&b, &["hours", "--week", WEEK]);
    let last = said.lines().last().unwrap();
    assert_eq!(
        last,
        "nothing counted since 2026-11-10T00:00:00Z: the capture's file is not there"
    );
    let (said, err) = tool(&b).text("hours", json!({"action": "week", "week": "soon"}));
    assert!(err && said.contains("soon is not a day"), "{said}");
    // The file back, the next pass counts and the gap is gone.
    add(&b.fresh(), &seg("again", "test.chat", "Acme", NOW, 60));
    b.pass(NOW + 7_200);
    assert_eq!(week(&b)["gap"], Value::Null);

    // A gap before anything was ever counted has no time to name.
    let b = Bridge::new();
    fs::remove_file(&b.old).unwrap();
    b.pass(NOW);
    let gap = json!({"since": null, "why": "the capture's file is not there"});
    assert_eq!(week(&b)["gap"], gap);
    assert_eq!(
        brain(&b, &["hours"]),
        "hours: the week of 2026-11-09, not reviewed\nnothing counted\n\
         nothing counted: the capture's file is not there\n"
    );
}

/// Where no window can open, a reviewed week stays shut and nothing is left waiting to ask.
#[cfg(not(target_os = "macos"))]
#[test]
fn reopen_is_refused_where_no_window_opens() {
    let b = counted();
    lock(&b);
    let mut m = tool(&b);
    let (said, err) = m.text("hours", json!({"action": "reopen", "week": WEEK}));
    assert!(
        err && said.contains("this computer cannot open one"),
        "{said}"
    );
    let waiting: i64 = b
        .hours()
        .query_row(
            "SELECT count(*) FROM settings WHERE key = 'reopen'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(waiting, 0);
    let (said, err) = m.text("hours", json!({"action": "reopen", "week": "2026-11-09"}));
    assert!(!err, "{said}");
    assert_eq!(said, "hours: that week is not reviewed, so it is open");
}

/// A week of many short stretches: the tool shows the longest, and says how many it left out.
#[test]
fn the_tool_shows_the_longest_stretches_of_many() {
    let b = Bridge::new();
    let conn = b.capture();
    let uids: Vec<String> = (0..52).map(|n| format!("s{n}")).collect();
    for (n, uid) in uids.iter().enumerate() {
        let n = n as i64;
        // A minute each, ten minutes apart; the last two are longer, the very last the longest.
        let secs = 60 + (n - 49).max(0) * 30;
        conn.execute(
            "INSERT INTO screen_segments(uid, device, bundle_id, title, url, started_at, ended_at,
                 private) VALUES (?1, 'mac', 'test.term', 'zsh', '', ?2, ?3, 0)",
            rusqlite::params![uid, T + 600 * n, T + 600 * n + secs],
        )
        .unwrap();
    }
    drop(conn);
    b.pass(NOW);
    let mut m = tool(&b);
    let (said, err) = m.text("hours", json!({"action": "week", "week": WEEK}));
    assert!(!err, "{said}");
    let shown: Value = serde_json::from_str(&said).unwrap();
    let stretches = shown["unassigned"].as_array().unwrap();
    assert_eq!(stretches.len(), 50);
    assert_eq!(shown["unassigned_left_out"], 2);
    let at = |n: i64, secs: i64| {
        json!({
            "start": format!("{}+00:00", stamp(T + 600 * n).trim_end_matches('Z')),
            "end": format!("{}+00:00", stamp(T + 600 * n + secs).trim_end_matches('Z')),
            "app_type": "terminal",
        })
    };
    // The longest first, then the rest in time order: the two newest of a minute are left out.
    assert_eq!(stretches[0], at(51, 120));
    assert_eq!(stretches[1], at(50, 90));
    assert_eq!(stretches[2], at(0, 60));
    assert_eq!(stretches[49], at(47, 60));
}
