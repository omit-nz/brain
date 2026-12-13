//! The bridge: hours counted from the segment file a capture already running on this computer
//! keeps, through `brain hours bridge` and the daemon. Every file here is made by the test.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use rusqlite::Connection;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::sessions::{ago, session, turn, work};

/// 2 November 2026, 22:00 UTC, in seconds: a five-minute mark.
pub(crate) const T: i64 = 1_793_656_800;
pub(crate) const DAY: i64 = 86_400;
/// When the first pass of most tests runs: a week and two hours after `T`.
pub(crate) const NOW: i64 = T + 7 * DAY + 7_200;

/// The capture's tables as it made them. Its text table is a view of a table that is not there,
/// so a query that touched it would fail.
const SCHEMA: &str = "
CREATE TABLE screen_apps (bundle_id TEXT PRIMARY KEY, name TEXT, type TEXT, chat_kind TEXT,
    enabled INTEGER, type_overridden INTEGER, first_seen INTEGER, last_seen INTEGER);
CREATE TABLE screen_segments (id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE,
    device TEXT NOT NULL, bundle_id TEXT, title TEXT, url TEXT, started_at INTEGER,
    ended_at INTEGER, company_id TEXT NULL, private INTEGER);
CREATE VIEW screen_text AS SELECT text FROM nowhere;
INSERT INTO screen_apps(bundle_id, name, type) VALUES
    ('test.browser', 'Browser', 'browser'), ('test.chat', 'Chat', 'chat'),
    ('test.term', 'Term', 'terminal'), ('test.editor', 'Editor', 'editor'),
    ('test.mux', 'Mux', 'other');
";

/// One row of the capture's segments: times in seconds, as it keeps them.
pub(crate) struct Seg {
    pub(crate) uid: &'static str,
    pub(crate) app: Option<&'static str>,
    pub(crate) title: &'static str,
    pub(crate) url: &'static str,
    pub(crate) start: i64,
    pub(crate) end: Option<i64>,
    pub(crate) private: Option<bool>,
}

pub(crate) fn seg(
    uid: &'static str,
    app: &'static str,
    title: &'static str,
    start: i64,
    secs: i64,
) -> Seg {
    Seg {
        uid,
        app: Some(app),
        title,
        url: "",
        start,
        end: Some(start + secs),
        private: Some(false),
    }
}

pub(crate) fn add(conn: &Connection, s: &Seg) {
    conn.execute(
        "INSERT INTO screen_segments(uid, device, bundle_id, title, url, started_at, ended_at,
             private) VALUES (?1, 'mac', ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![s.uid, s.app, s.title, s.url, s.start, s.end, s.private],
    )
    .unwrap();
}

pub(crate) fn stamp(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds).unwrap().to_string()
}

/// A span as `hours.db` keeps it: key, start, end, client, rule, kind of app, when written.
type Span = (
    String,
    i64,
    i64,
    Option<String>,
    Option<String>,
    String,
    i64,
);

/// Hours switched on for Acme (c1, with its site) and Borealis (c2), and the capture's file
/// named in the config with one more app to count as a terminal.
pub(crate) struct Bridge {
    pub(crate) h: Home,
    pub(crate) old: PathBuf,
}

impl Bridge {
    pub(crate) fn new() -> Bridge {
        let h = Home::new();
        h.init();
        h.run(&["clients", "add", "c1", "Acme"]);
        h.run(&["clients", "domain", "c1", "acme.example.test"]);
        h.run(&["clients", "add", "c2", "Borealis"]);
        let folder = h.user.path().join("capture");
        fs::create_dir(&folder).unwrap();
        let b = Bridge {
            old: folder.join("screen.db"),
            h,
        };
        b.config(&format!(
            "\n[hours]\nold_capture = '{}'\nterminals = [\"test.mux\"]\n",
            b.old.display()
        ));
        b.switch("on");
        drop(b.fresh());
        b
    }

    fn config(&self, more: &str) {
        let path = self.h.home.path().join("config/config.toml");
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str(more);
        fs::write(&path, text).unwrap();
    }

    pub(crate) fn hours(&self) -> Connection {
        Connection::open(self.h.home.path().join("data/hours.db")).unwrap()
    }

    /// The person's answer to hours' own question, as the window would keep it.
    pub(crate) fn switch(&self, answer: &str) {
        self.hours()
            .execute(
                "INSERT OR REPLACE INTO settings(key, value) VALUES ('hours', ?1)",
                [answer],
            )
            .unwrap();
    }

    /// The capture's file made again, with no segment.
    pub(crate) fn fresh(&self) -> Connection {
        let _ = fs::remove_file(&self.old);
        let conn = Connection::open(&self.old).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn
    }

    /// The capture's file, opened as the capture itself would.
    pub(crate) fn capture(&self) -> Connection {
        Connection::open(&self.old).unwrap()
    }

    pub(crate) fn with(rows: &[Seg]) -> Bridge {
        let b = Bridge::new();
        let conn = b.capture();
        for row in rows {
            add(&conn, row);
        }
        b
    }

    /// `brain hours bridge` at `now`: what it printed, both streams.
    pub(crate) fn pass(&self, now: i64) -> String {
        let out = self
            .h
            .brain()
            .args(["--now", &stamp(now), "hours", "bridge"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}{err}");
        format!("{said}{err}").trim().to_string()
    }

    fn spans(&self) -> Vec<Span> {
        let conn = self.hours();
        let mut stmt = conn
            .prepare(
                "SELECT key, start_ms, end_ms, client_id, rule, app_type, written_at_ms
                 FROM hour_spans ORDER BY start_ms, key",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })
            .unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Each span's segment and client, in time order.
    fn placed(&self) -> Vec<(String, Option<String>)> {
        let uid = |key: &str| key.split(':').nth(2).unwrap().to_string();
        let spans = self.spans().into_iter();
        spans.map(|s| (uid(&s.0), s.3)).collect()
    }
}

fn span(
    uid: &str,
    start: i64,
    end: i64,
    client: Option<&str>,
    rule: Option<&str>,
    app: &str,
) -> Span {
    (
        format!("seg:old:{uid}:{}", start * 1000),
        start * 1000,
        end * 1000,
        client.map(String::from),
        rule.map(String::from),
        app.to_string(),
        NOW * 1000,
    )
}

#[test]
fn bridge_backfills_from_the_oldest() {
    let b = Bridge::with(&[
        Seg {
            url: "https://acme.example.test/a",
            ..seg("first", "test.browser", "Home", T - 40 * DAY, 60)
        },
        Seg {
            url: "https://www.acme.example.test/invoices",
            ..seg("web", "test.browser", "Invoices", T, 120)
        },
        seg("title", "test.chat", "Borealis kickoff", T + 300, 60),
        // Across a five-minute mark: two pieces.
        seg("long", "test.term", "zsh", T + 590, 20),
        seg("editor", "test.editor", "main.rs", T + 700, 10),
        // An app the capture calls something else, counted as a terminal by the config.
        seg("mux", "test.mux", "zsh", T + 900, 30),
        // An app the capture never listed, and a segment with no app at all.
        seg("unlisted", "test.unlisted", "Acme notes", T + 1200, 30),
        Seg {
            app: None,
            ..seg("bare", "", "Borealis plan", T + 1500, 30)
        },
        Seg {
            private: Some(true),
            ..seg("private", "test.chat", "Acme secret", T + 1800, 30)
        },
        Seg {
            private: None,
            ..seg("unflagged", "test.chat", "Acme unknown", T + 2100, 30)
        },
        Seg {
            end: None,
            ..seg("open", "test.chat", "Acme now", T + 2400, 0)
        },
        // A row no capture wrote: a day and a second long.
        seg("endless", "test.chat", "Acme", T + 3000, DAY + 1),
        seg("day", "test.chat", "x", T - 30 * DAY, DAY),
    ]);
    assert_eq!(b.pass(NOW), "hours: segments 11, pieces 297, placed 5");
    let want = vec![
        span(
            "first",
            T - 40 * DAY,
            T - 40 * DAY + 60,
            Some("c1"),
            Some("web"),
            "browser",
        ),
        span("web", T, T + 120, Some("c1"), Some("web"), "browser"),
        span(
            "title",
            T + 300,
            T + 360,
            Some("c2"),
            Some("title"),
            "other",
        ),
        span("long", T + 590, T + 600, None, None, "terminal"),
        span("long", T + 600, T + 610, None, None, "terminal"),
        span("editor", T + 700, T + 710, None, None, "editor"),
        span("mux", T + 900, T + 930, None, None, "terminal"),
        span(
            "unlisted",
            T + 1200,
            T + 1230,
            Some("c1"),
            Some("title"),
            "other",
        ),
        span(
            "bare",
            T + 1500,
            T + 1530,
            Some("c2"),
            Some("title"),
            "other",
        ),
    ];
    // A segment of a whole day is read, in its 288 pieces; they are left out of the list here.
    let (day, rest): (Vec<Span>, Vec<Span>) = b
        .spans()
        .into_iter()
        .partition(|s| s.0.starts_with("seg:old:day:"));
    assert_eq!(day.len(), 288);
    assert_eq!(rest, want);
}

#[test]
fn bridge_is_idempotent() {
    let b = Bridge::with(&[
        seg("first", "test.chat", "Acme", T - 40 * DAY, 60),
        seg("recent", "test.chat", "Acme", NOW - 7_200, 60),
    ]);
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 2, placed 2");
    let once = b.spans();
    // Again at once: what ended in the last day is read again, and nothing changes.
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(b.spans(), once);

    // An hour on, a pass reads again what ended in the day before the last pass, and what is new.
    add(
        &b.capture(),
        &seg("late", "test.chat", "Borealis", NOW + 600, 60),
    );
    let later = NOW + 3_600;
    assert_eq!(b.pass(later), "hours: segments 2, pieces 2, placed 2");
    let written: Vec<(String, i64)> = b.spans().into_iter().map(|s| (s.0, s.6)).collect();
    let key = |uid: &str, start: i64| format!("seg:old:{uid}:{}", start * 1000);
    assert_eq!(
        written,
        vec![
            (key("first", T - 40 * DAY), NOW * 1000),
            (key("recent", NOW - 7_200), later * 1000),
            (key("late", NOW + 600), later * 1000),
        ]
    );
}

#[test]
fn bridge_gap_on_bad_file() {
    let b = Bridge::new();
    let gap = "hours: nothing counted: the capture's file";
    fs::remove_file(&b.old).unwrap();
    assert_eq!(b.pass(NOW), format!("{gap} is not there"));
    fs::write(&b.old, "").unwrap();
    assert_eq!(b.pass(NOW), format!("{gap} cannot be read"));
    fs::remove_file(&b.old).unwrap();
    let other = Connection::open(&b.old).unwrap();
    other
        .execute_batch("CREATE TABLE screen_segments (uid TEXT, started_at INTEGER)")
        .unwrap();
    drop(other);
    assert_eq!(b.pass(NOW), format!("{gap} cannot be read"));

    let holder = b.fresh();
    add(
        &holder,
        &seg("first", "test.chat", "Acme", T - 40 * DAY, 60),
    );
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert_eq!(b.pass(NOW), format!("{gap} is in use"));
    assert_eq!(b.spans(), vec![]);
    // A pass that counted nothing is not a pass: the next reads from the oldest still.
    holder.execute_batch("ROLLBACK").unwrap();
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
}

#[test]
fn bridge_never_opens_a_real_path() {
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
    let folder = b.old.parent().unwrap();
    let state = || -> (Vec<u8>, SystemTime, Vec<String>) {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let changed = fs::metadata(&b.old).unwrap().modified().unwrap();
        (fs::read(&b.old).unwrap(), changed, names)
    };
    let before = state();
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(state(), before);
}

#[test]
fn a_capture_no_longer_named_counts_nothing_more() {
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
    b.pass(NOW);
    let once = b.spans();
    assert_eq!(once.len(), 1);
    // The capture's file is no longer named, as an old release's save leaves the config.
    let path = b.h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.split("\n[hours]").next().unwrap()).unwrap();
    add(&b.capture(), &seg("two", "test.chat", "Acme", NOW, 60));
    assert_eq!(
        b.pass(NOW + 3_600),
        "hours: nothing counted: no capture's file is named"
    );
    assert_eq!(b.spans(), once);
}

#[test]
fn bridge_reads_a_live_wal_file() {
    let b = Bridge::new();
    let writer = Connection::open(&b.old).unwrap();
    let mode: String = writer
        .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    writer
        .execute_batch("PRAGMA wal_autocheckpoint = 0")
        .unwrap();
    add(&writer, &seg("one", "test.chat", "Acme", NOW - 7_200, 60));
    // Still in the writer's log, and the writer still open.
    let mut log = b.old.clone().into_os_string();
    log.push("-wal");
    assert!(fs::metadata(&log).unwrap().len() > 0);
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    add(&writer, &seg("two", "test.chat", "Acme", NOW - 3_600, 60));
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 2, placed 2");
}

#[test]
fn bridge_skips_locked_weeks() {
    let b = Bridge::with(&[
        seg("locked", "test.chat", "Acme", T - 14 * DAY, 60),
        seg("open", "test.chat", "Acme", T, 60),
    ]);
    b.hours()
        .execute(
            "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES (?1, 1, 1)",
            [week_of(T - 14 * DAY)],
        )
        .unwrap();
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("open".to_string(), Some("c1".to_string()))]
    );
}

#[test]
fn bridge_needs_hours_on() {
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
    for answered in [true, false] {
        b.switch("off");
        if !answered {
            b.hours()
                .execute("DELETE FROM settings WHERE key = 'hours'", [])
                .unwrap();
        }
        // A file that cannot be read is not even tried.
        fs::write(&b.old, "").unwrap();
        assert_eq!(b.pass(NOW), "hours: off; nothing is counted");
        assert_eq!(b.spans(), vec![]);
    }
}

#[test]
fn bridge_reads_no_text_table() {
    let canary = "CANARY-7f3a";
    let b = Bridge::new();
    let conn = Connection::open(&b.old).unwrap();
    conn.execute(
        "UPDATE screen_apps SET name = ?1 WHERE bundle_id = 'test.browser'",
        [canary],
    )
    .unwrap();
    let url = format!("https://acme.example.test/{canary}");
    let title = format!("Acme {canary}");
    conn.execute(
        "INSERT INTO screen_segments(uid, device, bundle_id, title, url, started_at, ended_at,
             private) VALUES ('one', 'mac', 'test.browser', ?1, ?2, ?3, ?4, 0)",
        rusqlite::params![title, url, T, T + 60],
    )
    .unwrap();
    drop(conn);
    // The text table of this file cannot be read at all, and the pass goes through.
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    for entry in fs::read_dir(b.h.home.path().join("data")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = fs::read(&path).unwrap();
            let found = bytes.windows(canary.len()).any(|w| w == canary.as_bytes());
            assert!(!found, "{} holds a title or an address", path.display());
        }
    }
}

/// Time the app rule placed is read again when the app becomes a terminal, whether the capture
/// types it so or the config names it, with nothing else changed. The segments here end a week
/// before the pass, past what a pass reads again on its own.
#[test]
fn an_app_that_becomes_a_terminal_loses_what_its_sign_placed() {
    let b = Bridge::with(&[
        seg("chat", "test.chat", "inbox", T, 60),
        seg("browser", "test.browser", "inbox", T + 300, 60),
    ]);
    b.h.run(&["clients", "project", "p2", "c2", "Borealis chat"]);
    for app in ["test.chat", "test.browser"] {
        b.h.run(&["clients", "sign", "p2", "app", app]);
    }
    b.pass(NOW);
    let placed = |uid: &str| b.placed().into_iter().find(|(u, _)| u == uid).unwrap().1;
    assert_eq!(placed("chat"), Some("c2".into()));
    assert_eq!(placed("browser"), Some("c2".into()));
    let path = b.h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let named = config.replace(
        r#"terminals = ["test.mux"]"#,
        r#"terminals = ["test.mux", "test.chat"]"#,
    );
    assert_ne!(named, config);
    fs::write(&path, named).unwrap();
    b.pass(NOW);
    assert_eq!(placed("chat"), None);
    b.capture()
        .execute(
            "UPDATE screen_apps SET type = 'terminal' WHERE bundle_id = 'test.browser'",
            [],
        )
        .unwrap();
    b.pass(NOW);
    assert_eq!(placed("browser"), None);
}

/// Every change to how the bridge reads an app's kind is read again, with nothing else changed:
/// an app the capture types an editor, a kind it could not read that it now can, and a kind
/// the hours show for time nothing placed.
#[test]
fn every_change_to_a_kind_the_bridge_reads_is_read_again() {
    let b = Bridge::with(&[
        seg("chat", "test.chat", "inbox", T, 60),
        seg("blob", "test.blob", "inbox", T + 300, 60),
        seg("plain", "test.plain", "inbox", T + 600, 60),
    ]);
    let capture = b.capture();
    capture
        .execute(
            "INSERT INTO screen_apps(bundle_id, name, type) VALUES ('test.blob', 'Blob', ?1),
                 ('test.plain', 'Plain', 'other')",
            [b"chat".to_vec()],
        )
        .unwrap();
    b.h.run(&["clients", "project", "p2", "c2", "Borealis chat"]);
    for app in ["test.chat", "test.blob"] {
        b.h.run(&["clients", "sign", "p2", "app", app]);
    }
    b.pass(NOW);
    let placed = |uid: &str| b.placed().into_iter().find(|(u, _)| u == uid).map(|p| p.1);
    assert_eq!(placed("chat"), Some(Some("c2".into())));
    assert_eq!(placed("blob"), None);
    let retype = |app: &str, kind: &str| {
        capture
            .execute(
                "UPDATE screen_apps SET type = ?2 WHERE bundle_id = ?1",
                [app, kind],
            )
            .unwrap();
        b.pass(NOW);
    };
    retype("test.chat", "editor");
    assert_eq!(placed("chat"), Some(None));
    retype("test.blob", "chat");
    assert_eq!(placed("blob"), Some(Some("c2".into())));
    retype("test.plain", "browser");
    let kind = b
        .spans()
        .into_iter()
        .find(|s| s.0.contains(":plain:"))
        .unwrap()
        .5;
    assert_eq!(kind, "browser");
}

/// A new app of kind other, or an app retyped to other, reads as it did with no row, so it is no
/// reason to read every segment again.
#[test]
fn a_new_app_or_a_retype_that_reads_as_other_reads_nothing_again() {
    let b = Bridge::with(&[seg("chat", "test.chat", "inbox", T, 60)]);
    b.pass(NOW);
    let capture = b.capture();
    capture
        .execute(
            "INSERT INTO screen_apps(bundle_id, name, type) VALUES ('test.new', 'New', 'other')",
            [],
        )
        .unwrap();
    capture
        .execute(
            "UPDATE screen_apps SET type = 'other' WHERE bundle_id = 'test.chat'",
            [],
        )
        .unwrap();
    let said = b.pass(NOW);
    assert!(said.starts_with("hours: segments 0"), "{said}");
}

/// A segment of an app whose kind the capture kept in a form no kind has is left out and said,
/// so an app sign never places it as an app of no kind. The rest read as the capture's own join
/// would: an app of no kind is no terminal, an app row with no bundle id is no segment's, and an
/// app the config names is a terminal whatever its kind is kept as.
#[test]
fn bridge_counts_a_segment_of_an_app_it_cannot_read_as_unread() {
    let b = Bridge::with(&[
        seg("blob", "test.blob", "inbox", T, 60),
        seg("null", "test.null", "inbox", T + 300, 60),
        seg("mux", "test.mux", "inbox", T + 600, 60),
    ]);
    let capture = b.capture();
    let app = "INSERT INTO screen_apps(bundle_id, name, type) VALUES (?1, 'App', ?2)";
    let blob = |text: &str| rusqlite::types::Value::Blob(text.as_bytes().to_vec());
    let text = |text: &str| rusqlite::types::Value::Text(text.into());
    capture
        .execute(app, rusqlite::params![text("test.blob"), blob("terminal")])
        .unwrap();
    capture
        .execute(
            app,
            rusqlite::params![text("test.null"), rusqlite::types::Null],
        )
        .unwrap();
    capture
        .execute(app, rusqlite::params![blob("test.gone"), text("chat")])
        .unwrap();
    capture
        .execute(
            "UPDATE screen_apps SET type = ?1 WHERE bundle_id = 'test.mux'",
            [blob("other")],
        )
        .unwrap();
    b.h.run(&["clients", "project", "p2", "c2", "Borealis chat"]);
    for app in ["test.blob", "test.null", "test.mux"] {
        b.h.run(&["clients", "sign", "p2", "app", app]);
    }
    assert_eq!(
        b.pass(NOW),
        "hours: segments 2, pieces 2, placed 1; segments that could not be read 1"
    );
    let placed = |uid: &str| b.placed().into_iter().find(|(u, _)| u == uid).map(|p| p.1);
    assert_eq!(placed("blob"), None);
    assert_eq!(placed("null"), Some(Some("c2".into())));
    assert_eq!(placed("mux"), Some(None));
}

/// One row the capture kept in a form no segment has is left out and said, and the rest count.
#[test]
fn bridge_counts_past_a_row_it_cannot_read() {
    let b = Bridge::with(&[seg("good", "test.chat", "Acme", T, 60)]);
    let conn = b.capture();
    let row = "INSERT INTO screen_segments(uid, device, bundle_id, title, url, started_at,
        ended_at, private) VALUES (?1, 'mac', 'test.chat', 'Acme', '', ?2, ?3, ?4)";
    // An end that is not a whole number of seconds, and a private flag that is a word.
    conn.execute(
        row,
        rusqlite::params!["real", T + 300, 0.5 + (T + 360) as f64, 0],
    )
    .unwrap();
    conn.execute(row, rusqlite::params!["word", T + 600, T + 660, "maybe"])
        .unwrap();
    assert_eq!(
        b.pass(NOW),
        "hours: segments 1, pieces 1, placed 1; segments that could not be read 2"
    );
    assert_eq!(
        b.placed(),
        vec![("good".to_string(), Some("c1".to_string()))]
    );
    // The pass counted, so the next reads on from it.
    add(&conn, &seg("next", "test.chat", "Acme", NOW + 600, 60));
    assert_eq!(b.pass(NOW + 3_600), "hours: segments 1, pieces 1, placed 1");
}

/// Times no closed segment has: in milliseconds, an end before the start, an end still to come.
/// None is read, where the first would be cut into two hundred pieces far in the future.
#[test]
fn bridge_leaves_a_row_with_times_that_cannot_be() {
    let b = Bridge::with(&[
        seg("good", "test.chat", "Acme", T, 60),
        seg("millis", "test.chat", "Acme", T * 1000, 60_000),
        Seg {
            end: Some(T + 900 - 60),
            ..seg("backwards", "test.chat", "Acme", T + 900, 0)
        },
        Seg {
            end: Some(T + 1_200),
            ..seg("huge", "test.chat", "Acme", i64::MAX, 0)
        },
        seg("ahead", "test.chat", "Acme", NOW + 3_600, 60),
        seg("ancient", "test.chat", "Acme", i64::MIN + 10, 60),
    ]);
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("good".to_string(), Some("c1".to_string()))]
    );
}

/// The 0.8.0 release drops `[hours]` from the config when it saves it. While hours are on, a
/// capture no longer named is a gap hours say, where counting nothing quietly would read as a
/// week with no work; off, nothing is said.
#[test]
fn a_capture_no_longer_named_is_said_while_hours_are_on() {
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    fs::remove_file(&b.old).unwrap();
    assert_eq!(
        b.pass(NOW + 60),
        "hours: nothing counted: the capture's file is not there"
    );
    let path = b.h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.split("\n[hours]").next().unwrap()).unwrap();
    let gap = "no capture's file is named";
    assert_eq!(
        b.pass(NOW + 3_600),
        format!("hours: nothing counted: {gap}")
    );
    let shown = b.h.run(&["hours"]);
    assert!(shown.ends_with(&format!(": {gap}\n")), "{shown}");
    assert!(!shown.contains("the capture's file"), "{shown}");
    b.switch("off");
    assert_eq!(b.pass(NOW + 7_200), "hours: off; nothing is counted");
    let shown = b.h.run(&["hours"]);
    assert!(!shown.contains(gap), "{shown}");
}

/// A pass where nothing is named to count from makes no hours store.
#[test]
fn a_pass_with_no_capture_named_makes_no_store() {
    let h = Home::new();
    h.init();
    let said = h.run(&["hours", "bridge"]);
    assert_eq!(
        said.trim(),
        "hours: no capture's file is named to count from"
    );
    assert!(!h.home.path().join("data/hours.db").exists());
}

/// Another file named as the capture's is read from its oldest segment, whenever the last pass
/// over the file before it ran.
#[test]
fn another_capture_file_is_read_from_its_oldest() {
    let b = Bridge::with(&[seg("recent", "test.chat", "Acme", NOW - 7_200, 60)]);
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
    let other = b.old.with_file_name("restored.db");
    let conn = Connection::open(&other).unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    add(
        &conn,
        &seg("old", "test.chat", "Borealis", T - 40 * DAY, 60),
    );
    let path = b.h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let (from, to) = (b.old.display().to_string(), other.display().to_string());
    assert!(config.contains(&from));
    fs::write(&path, config.replace(&from, &to)).unwrap();
    assert_eq!(b.pass(LATER), "hours: segments 1, pieces 1, placed 1");
    let want = vec![
        ("old".to_string(), Some("c2".to_string())),
        ("recent".to_string(), Some("c1".to_string())),
    ];
    assert_eq!(b.placed(), want);
    assert_eq!(b.pass(LATER), "hours: segments 0, pieces 0, placed 0");
}

/// `brain hours bridge` held where it has read everything and written nothing, while `meanwhile`
/// runs: what the pass printed once let go.
fn pass_held(b: &Bridge, now: i64, meanwhile: impl FnOnce()) -> String {
    let gate = b.h.user.path().join("pass-gate");
    fs::write(&gate, "").unwrap();
    let pass =
        b.h.command()
            .args(["--now", &stamp(now), "hours", "bridge"])
            .env("BRAIN_TEST_BRIDGE_GATE", &gate)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
    let waiting = gate.with_extension("waiting");
    until("the held pass", || waiting.exists(), String::new);
    meanwhile();
    fs::remove_file(&waiting).unwrap();
    let out = pass.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}{err}");
    format!("{said}{err}").trim().to_string()
}

/// Hours switched off while a pass reads: it writes nothing and is not a pass, so what it owed
/// is still owed once hours are on again.
#[test]
fn hours_switched_off_during_a_pass_is_no_pass() {
    let b = Bridge::with(&[seg("old", "test.chat", "Acme", T - 40 * DAY, 60)]);
    let said = pass_held(&b, NOW, || b.switch("off"));
    assert_eq!(said, "hours: off; nothing is counted");
    assert_eq!(b.spans(), vec![]);
    let kept: i64 = b
        .hours()
        .query_row(
            "SELECT count(*) FROM settings WHERE key LIKE 'bridge%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, 0);
    b.switch("on");
    assert_eq!(b.pass(LATER), "hours: segments 1, pieces 1, placed 1");
}

/// A change to the client list while a pass reads is not lost: that pass placed by the list as
/// it was, and the next reads everything again.
#[test]
fn a_change_during_a_pass_is_read_at_the_next() {
    let b = Bridge::with(&[on_site("site", "Home", T - 40 * DAY)]);
    let said = pass_held(&b, NOW, || {
        b.h.run(&["clients", "domain", "c2", "corvid.example.test"]);
    });
    assert_eq!(said, "hours: segments 1, pieces 1, placed 0");
    assert_eq!(b.pass(LATER), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("site".to_string(), Some("c2".to_string()))]
    );
}

/// The person's decision quoted in a lane's room, the room's client line, and an app counted as
/// a terminal by the config: the line rule end to end, under the name `brain init` was given.
#[test]
fn bridge_places_a_terminal_by_a_room_line() {
    let b = Bridge::with(&[
        seg("mux", "test.mux", "zsh", T, 120),
        seg("chat", "test.chat", "zsh", T + 120, 60),
    ]);
    let local = jiff::Timestamp::from_second(T + 60)
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::system());
    let quote = format!("riley {}: yes, ship it.", local.strftime("%H:%M"));
    let room = |at: i64, text: &str| {
        let now = stamp(at);
        let args = [
            "--now",
            &now,
            "room",
            "post",
            "--room",
            "lane-kiln",
            "--as",
            "manager",
            text,
        ];
        b.h.run(&args);
    };
    room(T - 3_600, "client: c2");
    room(T + 200, &quote);
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 2, placed 1");
    let want = vec![
        ("mux".to_string(), Some("c2".to_string())),
        ("chat".to_string(), None),
    ];
    assert_eq!(b.placed(), want);
}

/// Where the person last typed into a session places a terminal, once reading sessions is on.
#[test]
fn bridge_places_a_terminal_by_the_typed_into_folder() {
    let typed = ago(2 * 3_600);
    // From the next five-minute mark, so it is one piece.
    let start = (typed.as_second() / 300 + 1) * 300;
    let b = Bridge::with(&[seg("term", "test.term", "zsh", start, 20)]);
    b.h.run(&["clients", "project", "kiln", "c2", "Kiln"]);
    b.h.run(&["clients", "sign", "kiln", "repo", &work("kiln")]);
    let now = ago(0).as_second();
    assert_eq!(b.pass(now), "hours: segments 1, pieces 1, placed 0");

    b.h.run(&["transcripts", "on"]);
    // A session's first question is the prompt it was started with; the second was typed.
    let text = [
        turn(
            "s1",
            "u1",
            &work("kiln"),
            ago(3 * 3_600),
            "start here",
            "ok",
        ),
        turn("s1", "u2", &work("kiln"), typed, "and now this", "done"),
    ]
    .concat();
    session(&b.h, "-work-kiln", "s1", &text);
    b.h.run(&["transcripts", "run"]);
    assert_eq!(b.pass(now), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("term".to_string(), Some("c2".to_string()))]
    );
}

/// Hours placed by where the person typed stay placed once that can no longer be read: reading
/// sessions is switched off, and then a change to the client list has every segment read again.
#[test]
fn placed_hours_outlive_what_placed_them() {
    let typed = ago(2 * 3_600);
    let start = (typed.as_second() / 300 + 1) * 300;
    let b = Bridge::with(&[seg("term", "test.term", "zsh", start, 20)]);
    b.h.run(&["clients", "project", "kiln", "c2", "Kiln"]);
    b.h.run(&["clients", "sign", "kiln", "repo", &work("kiln")]);
    b.h.run(&["transcripts", "on"]);
    let text = [
        turn(
            "s1",
            "u1",
            &work("kiln"),
            ago(3 * 3_600),
            "start here",
            "ok",
        ),
        turn("s1", "u2", &work("kiln"), typed, "and now this", "done"),
    ]
    .concat();
    session(&b.h, "-work-kiln", "s1", &text);
    b.h.run(&["transcripts", "run"]);
    let now = ago(0).as_second();
    let placed = "hours: segments 1, pieces 1, placed 1";
    assert_eq!(b.pass(now), placed);
    let kiln = vec![("term".to_string(), Some("c2".to_string()))];
    assert_eq!(b.placed(), kiln);

    b.h.run(&["transcripts", "off"]);
    assert_eq!(b.pass(now), placed);
    assert_eq!(b.placed(), kiln);
    b.h.run(&["clients", "add", "c3", "Corvid"]);
    assert_eq!(b.pass(now), placed);
    assert_eq!(b.placed(), kiln);
    let first: Option<String> = b
        .hours()
        .query_row("SELECT first_client FROM hour_spans", [], |r| r.get(0))
        .unwrap();
    assert_eq!(first.as_deref(), Some("c2"));

    // The client itself gone, nothing holds the hours to it.
    b.h.run(&["clients", "remove", "c2"]);
    assert_eq!(b.pass(now), "hours: segments 1, pieces 1, placed 0");
    assert_eq!(b.placed(), vec![("term".to_string(), None)]);
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn bridge_counts_a_linked_room() {
        let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
        let now = stamp(T);
        b.h.run(&[
            "--now", &now, "room", "post", "--room", "real", "--as", "manager", "words",
        ]);
        let rooms = b.h.vault.path().join("rooms");
        symlink(rooms.join("real"), rooms.join("linked")).unwrap();
        assert_eq!(
            b.pass(NOW),
            "hours: segments 1, pieces 1, placed 1; rooms or posts that could not be read 1"
        );
    }

    #[test]
    fn bridge_refuses_a_linked_rooms_folder() {
        let b = Bridge::with(&[seg("one", "test.chat", "Acme", T, 60)]);
        let elsewhere = b.h.user.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, b.h.vault.path().join("rooms")).unwrap();
        let out =
            b.h.brain()
                .args(["--now", &stamp(NOW), "hours", "bridge"])
                .output()
                .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(b.spans(), vec![]);
        // A pass that failed is a gap like a file that could not be read: hours say so, where
        // the days counted before would read as current.
        let hours = || b.h.run(&["--now", &stamp(NOW), "hours"]);
        assert!(
            hours().ends_with("nothing counted: the last count failed\n"),
            "{}",
            hours()
        );
        fs::remove_file(b.h.vault.path().join("rooms")).unwrap();
        assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 1");
        assert!(!hours().contains("failed"), "{}", hours());
    }
}

/// The daemon makes a pass on its own, and says only what needs someone, once.
#[test]
fn the_daemon_bridges_on_its_own() {
    // The daemon's clock is the real one, and a pass reads again only the day before the last.
    let hour_ago = (ago(3_600).as_second() / 300) * 300;
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", hour_ago, 60)]);
    let every = [
        ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ("BRAIN_TEST_BRIDGE_EVERY_MS", "300"),
    ];
    let d = Daemon::start_with(&b.h, &every);
    until("the first pass", || b.spans().len() == 1, || d.stderr());
    add(
        &b.capture(),
        &seg("two", "test.chat", "Acme", hour_ago + 300, 60),
    );
    until("a later pass", || b.spans().len() == 2, || d.stderr());
    assert!(!d.stderr().contains("hours:"), "{}", d.stderr());

    // A pass may hold the file for a moment, and Windows removes no file that is held.
    until(
        "the file gone",
        || fs::remove_file(&b.old).is_ok(),
        || d.stderr(),
    );
    let gap = "hours: nothing counted: the capture's file is not there";
    until("the gap said", || d.stderr().contains(gap), || d.stderr());
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(d.stderr().matches(gap).count(), 1, "{}", d.stderr());
}

/// A daemon whose bridge pass waits at a gate, and the file that is there while it waits.
fn held(b: &Bridge, more: &[(&str, &str)]) -> (Daemon, PathBuf) {
    let gate = b.h.user.path().join("bridge-gate");
    fs::write(&gate, "").unwrap();
    let mut env = vec![
        ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ("BRAIN_TEST_BRIDGE_EVERY_MS", "300"),
        ("BRAIN_TEST_BRIDGE_GATE", gate.to_str().unwrap()),
    ];
    env.extend_from_slice(more);
    let d = Daemon::start_with(&b.h, &env);
    let waiting = gate.with_extension("waiting");
    until("the held pass", || waiting.exists(), || d.stderr());
    // A saved note is read while the pass waits: the loop has turned.
    let before = d.passes();
    b.h.put("saved.md", "a note about pelicans\n");
    d.wait_for_passes(before + 1);
    (d, waiting)
}

/// A pass over weeks of segments takes a minute, and the daemon's loop does not wait for it.
#[test]
fn the_daemon_goes_on_while_a_pass_runs() {
    let hour_ago = (ago(3_600).as_second() / 300) * 300;
    let b = Bridge::with(&[seg("one", "test.chat", "Acme", hour_ago, 60)]);
    let (d, waiting) = held(&b, &[]);
    assert!(waiting.exists(), "{}", d.stderr());
    assert_eq!(b.spans(), vec![]);
    fs::remove_file(&waiting).unwrap();
    until("the pass", || b.spans().len() == 1, || d.stderr());
}

/// A pass holds the store a window's answer is written to, so hours' windows wait for it.
#[cfg(unix)]
#[test]
fn hours_windows_wait_for_a_running_pass() {
    use crate::clients::window::{shown, stub};

    let b = Bridge::with(&[]);
    b.hours()
        .execute_batch(
            "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES ('2026-11-02', 1, 1);
             INSERT INTO settings(key, value) VALUES ('reopen', '2026-11-02');",
        )
        .unwrap();
    let yes = stub(&b.h, 0, 0);
    let (d, waiting) = held(&b, &[("BRAIN_TEST_DIALOG", &yes)]);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(shown(&b.h), Vec::<String>::new(), "{}", d.stderr());
    fs::remove_file(&waiting).unwrap();
    until("the window", || shown(&b.h).len() == 1, || d.stderr());
}

/// Two days after `NOW`: a pass then reads again only what ended after `NOW - DAY`, unless the
/// directory changed.
const LATER: i64 = NOW + 2 * DAY;

fn on_site(uid: &'static str, title: &'static str, start: i64) -> Seg {
    Seg {
        url: "https://corvid.example.test/board",
        ..seg(uid, "test.browser", title, start, 60)
    }
}

/// The Monday of the week `seconds` is in, as `hours.db` keeps a week.
fn week_of(seconds: i64) -> String {
    let tz = jiff::tz::TimeZone::system();
    let at = jiff::Timestamp::from_second(seconds).unwrap();
    let start = brain_platform::clock::week_start(at, &tz);
    start.to_zoned(tz).date().to_string()
}

/// A repository named as a project's sign after its hours were counted places them at the next
/// pass, however old they are.
#[test]
fn adding_a_repo_sign_reclaims_unassigned() {
    let typed = ago(3 * DAY);
    let start = (typed.as_second() / 300 + 1) * 300;
    let b = Bridge::with(&[seg("term", "test.term", "zsh", start, 20)]);
    b.h.run(&["transcripts", "on"]);
    let text = [
        turn(
            "s1",
            "u1",
            &work("kiln"),
            ago(3 * DAY + 3_600),
            "start here",
            "ok",
        ),
        turn("s1", "u2", &work("kiln"), typed, "and now this", "done"),
    ]
    .concat();
    session(&b.h, "-work-kiln", "s1", &text);
    b.h.run(&["transcripts", "run"]);
    let now = ago(0).as_second();
    assert_eq!(b.pass(now), "hours: segments 1, pieces 1, placed 0");
    // Nothing changed, so what ended days ago is not read again.
    assert_eq!(b.pass(now), "hours: segments 0, pieces 0, placed 0");

    b.h.run(&["clients", "project", "kiln", "c2", "Kiln"]);
    b.h.run(&["clients", "sign", "kiln", "repo", &work("kiln")]);
    assert_eq!(b.pass(now), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("term".to_string(), Some("c2".to_string()))]
    );
    assert_eq!(b.pass(now), "hours: segments 0, pieces 0, placed 0");
}

/// A room's client line naming a client the list did not have yet places its lines once the
/// client is added.
#[test]
fn adding_a_client_reclaims_its_room_lines() {
    let b = Bridge::with(&[seg("mux", "test.mux", "zsh", T, 120)]);
    let local = jiff::Timestamp::from_second(T + 60)
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::system());
    let quote = format!("riley {}: yes, ship it.", local.strftime("%H:%M"));
    for (at, text) in [(T - 3_600, "client: c3"), (T + 200, quote.as_str())] {
        let now = stamp(at);
        b.h.run(&[
            "--now",
            &now,
            "room",
            "post",
            "--room",
            "lane-kiln",
            "--as",
            "manager",
            text,
        ]);
    }
    assert_eq!(b.pass(NOW), "hours: segments 1, pieces 1, placed 0");
    b.h.run(&["clients", "add", "c3", "Corvid"]);
    assert_eq!(b.pass(LATER), "hours: segments 1, pieces 1, placed 1");
    assert_eq!(
        b.placed(),
        vec![("mux".to_string(), Some("c3".to_string()))]
    );
}

/// Reading again after a directory change rewrites what the rules placed in open weeks and
/// nothing else: not a reviewed week, and not what a model, the person or an import placed.
#[test]
fn recompute_leaves_model_person_import_and_locked() {
    let b = Bridge::with(&[
        on_site("locked", "Home", T - 14 * DAY),
        on_site("open", "Home", T),
    ]);
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 2, placed 0");
    let conn = b.hours();
    conn.execute(
        "INSERT INTO weeks(monday, asked_at_ms, locked_at_ms) VALUES (?1, 1, 1)",
        [week_of(T - 14 * DAY)],
    )
    .unwrap();
    for (n, source) in ["model", "person", "import"].into_iter().enumerate() {
        let start = (T + 600 * (n as i64 + 1)) * 1000;
        conn.execute(
            "INSERT INTO hour_spans(key, start_ms, end_ms, client_id, app_type, source,
                 first_client, written_at_ms) VALUES (?1, ?2, ?3, 'c1', 'other', ?1, 'c1', 5)",
            rusqlite::params![source, start, start + 60_000],
        )
        .unwrap();
    }
    let others = |b: &Bridge| -> Vec<Span> {
        let spans = b.spans().into_iter();
        spans.filter(|s| !s.0.starts_with("seg:")).collect()
    };
    let before = others(&b);
    assert_eq!(before.len(), 3);

    b.h.run(&["clients", "domain", "c2", "corvid.example.test"]);
    assert_eq!(b.pass(LATER), "hours: segments 2, pieces 1, placed 1");
    let want = vec![
        ("locked".to_string(), None),
        ("open".to_string(), Some("c2".to_string())),
    ];
    let spans = b.spans().into_iter();
    let segments: Vec<_> = spans
        .filter(|s| s.0.starts_with("seg:"))
        .map(|s| (s.0.split(':').nth(2).unwrap().to_string(), s.3))
        .collect();
    assert_eq!(segments, want);
    assert_eq!(others(&b), before);
}

/// The client first placed follows a reading again until the person was asked about the week, and
/// stays from then on, so a move the directory made after the ask counts as one.
#[test]
fn recompute_keeps_frozen_first_client() {
    let b = Bridge::with(&[
        on_site("asked", "Acme", T - 14 * DAY),
        on_site("fresh", "Acme", T),
    ]);
    assert_eq!(b.pass(NOW), "hours: segments 2, pieces 2, placed 2");
    b.hours()
        .execute(
            "INSERT INTO weeks(monday, asked_at_ms) VALUES (?1, 1)",
            [week_of(T - 14 * DAY)],
        )
        .unwrap();
    b.h.run(&["clients", "domain", "c2", "corvid.example.test"]);
    assert_eq!(b.pass(LATER), "hours: segments 2, pieces 2, placed 2");
    let conn = b.hours();
    let mut stmt = conn
        .prepare("SELECT client_id, first_client FROM hour_spans ORDER BY start_ms")
        .unwrap();
    let placed: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let pair = |now: &str, first: &str| (now.to_string(), first.to_string());
    assert_eq!(placed, vec![pair("c2", "c1"), pair("c2", "c2")]);
}

/// An app sign places a chat app's time, even time counted before the sign was added, and never a
/// terminal: not one the capture calls a terminal, nor one the config names, whatever the case
/// of its bundle id.
#[test]
fn bridge_places_an_app_by_its_sign_but_never_a_terminal() {
    let b = Bridge::with(&[
        seg("chat", "test.chat", "inbox", T, 60),
        seg("term", "test.term", "inbox", T + 300, 60),
        seg("mux", "test.mux", "inbox", T + 600, 60),
        seg("term-upper", "TEST.TERM", "inbox", T + 1200, 60),
        seg("mux-mixed", "Test.Mux", "inbox", T + 1500, 60),
        Seg {
            app: None,
            ..seg("none", "", "inbox", T + 900, 60)
        },
    ]);
    b.pass(NOW);
    assert!(b.placed().iter().all(|(_, client)| client.is_none()));
    b.h.run(&["clients", "project", "p2", "c2", "Borealis chat"]);
    for app in ["TEST.CHAT", "test.term", "test.mux"] {
        b.h.run(&["clients", "sign", "p2", "app", app]);
    }
    b.pass(NOW);
    let placed = |uid: &str| b.placed().into_iter().find(|(u, _)| u == uid).unwrap().1;
    assert_eq!(placed("chat"), Some("c2".into()));
    for uid in ["term", "mux", "term-upper", "mux-mixed", "none"] {
        assert_eq!(placed(uid), None, "{uid}");
    }
}

/// `brain hours bridge` with no daemon running brings a lost record back, as `brain hours` does.
#[test]
fn a_bridge_with_no_daemon_brings_back_a_lost_record() {
    let b = Bridge::new();
    let data = b.h.home.path().join("data");
    assert!(brain_hours::copy_today(&data, jiff::civil::date(2026, 11, 2)).unwrap());
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("hours.db{end}")));
    }
    let said = b.pass(NOW);
    assert!(!said.contains("notes"), "{said}");
    assert!(data.join("hours.db").is_file());
}
