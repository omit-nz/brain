//! Hours from the screen store's closed segments: each placed by the rules or left alone, never
//! a title in the hours store, and a screen delete taking the unlocked spans of its time with it.
//! Every client, app and title here is made up.

use std::fs;
use std::path::{Path, PathBuf};

use brain_hours::{Hours, Line, SignKind, Signals, Switch, Typed};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::clock::day_start;
use brain_platform::fs::{Privacy, write_atomic};
use brain_screen::{NewSegment, Store, ToHours, took_over};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use tempfile::TempDir;

const MIN: i64 = 60;

/// A title no rule reads and no file may hold.
const CANARY: &str = "Quillfeather-Canary-50417";

fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

/// 04:00 on Monday 7 December 2026 in Auckland, in seconds: a day start and a block start.
fn monday() -> i64 {
    day_start("2026-12-07T10:00:00+13:00".parse().unwrap(), &tz()).as_second()
}

/// A data folder a writer has made, hours on, and the screen store in its own folder.
struct World {
    dir: TempDir,
    hours: Hours,
    store: Store,
    /// A folder the repository sign names, real on every OS.
    repo: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = TempDir::new().unwrap();
        for migrations in [
            brain_index::store::MIGRATIONS,
            brain_hours::BRAIN_HOURS_MIGRATIONS,
        ] {
            let brain = dir.path().join(files::BRAIN);
            drop(db::open(&brain, migrations, Durability::Full).unwrap());
        }
        let made = Path::new(files::BRAIN_MADE);
        write_atomic(dir.path(), made, b"", Privacy::Private).unwrap();
        let hours = Hours::open_in(dir.path(), tz()).unwrap();
        hours.set_switch(Switch::On).unwrap();
        let repo = dir.path().join("work").join("lumen");
        fs::create_dir_all(&repo).unwrap();
        directory(&hours, &repo);
        let store = Store::open(&dir.path().join("screen").join("screen.db")).unwrap();
        World {
            dir,
            hours,
            store,
            repo,
        }
    }

    /// Opens a segment and closes it `mins` minutes later, placing it with `signals`.
    fn closed(&self, seg: NewSegment, mins: i64, signals: Signals) -> i64 {
        let id = self.store.open_segment(&seg).unwrap();
        let signals = move |_| Ok(signals.clone());
        let to = ToHours {
            hours: &self.hours,
            terminals: &["test.term".to_string()],
            signals: &signals,
        };
        self.store
            .close(id, seg.started_at + mins * MIN, &to, now())
            .unwrap();
        id
    }

    /// Each span: its start in seconds, client, rule.
    fn spans(&self) -> Vec<(i64, Option<String>, Option<String>)> {
        let conn = Connection::open(self.dir.path().join(files::BRAIN)).unwrap();
        let mut stmt = conn
            .prepare("SELECT start_ms, client_id, rule FROM hour_spans ORDER BY start_ms, key")
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)? / 1000, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn segments(&self) -> i64 {
        let conn = Connection::open(self.dir.path().join("screen").join("screen.db")).unwrap();
        conn.query_row("SELECT count(*) FROM screen_segments", [], |r| r.get(0))
            .unwrap()
    }
}

fn now() -> i64 {
    (monday() + 30 * 86_400) * 1000
}

/// Lumen Studio (with its site, and a project signed by a folder, a branch, a word and an app)
/// and Harbourline Joinery, which only a quote names.
fn directory(hours: &Hours, repo: &Path) {
    use brain_hours::Client;
    for (id, name) in [("c1", "Lumen Studio"), ("c2", "Harbourline Joinery")] {
        let client = Client {
            id: id.into(),
            name: name.into(),
            active: true,
        };
        hours.client_add(&client).unwrap();
    }
    hours.domain_add("c1", "lumen.example.test").unwrap();
    hours.project_add("p1", "c1", "Site rebuild").unwrap();
    for (kind, value) in [
        (SignKind::Repo, repo.to_str().unwrap()),
        (SignKind::Branch, "lumen/"),
        (SignKind::Word, "Moonbeam"),
        (SignKind::App, "test.lumenapp"),
    ] {
        hours.sign_add("p1", kind, value).unwrap();
    }
}

fn seg(app: &str, title: &str, url: &str, at: i64) -> NewSegment {
    NewSegment {
        bundle_id: app.into(),
        title: title.into(),
        url: url.into(),
        started_at: at,
        private: false,
    }
}

fn typed(cwd: Option<&Path>, branch: Option<&str>) -> Signals {
    Signals {
        typed: Some(Typed {
            cwd: cwd.map(|p| p.to_string_lossy().into_owned()),
            branch: branch.map(String::from),
        }),
        ..Signals::default()
    }
}

#[test]
fn a_closed_segment_becomes_an_hour_span_by_the_rules() {
    let w = World::new();
    let at = |block: i64| monday() + block * 5 * MIN;
    let quote = Signals {
        lines: vec![Line {
            at_ms: at(0) * 1000,
            room: "room-a".into(),
            text: "back on the Harbourline Joinery quote".into(),
        }],
        ..Signals::default()
    };
    let cases = [
        (seg("test.term", "zsh", "", at(0)), quote, "c2", "line"),
        (
            seg("test.term", "zsh", "", at(1)),
            typed(Some(&w.repo.join("src")), None),
            "c1",
            "repository",
        ),
        (
            seg("test.term", "zsh", "", at(2)),
            typed(None, Some("lumen/menu")),
            "c1",
            "branch",
        ),
        (
            seg(
                "test.browser",
                "Home",
                "https://www.lumen.example.test/a",
                at(3),
            ),
            Signals::default(),
            "c1",
            "web",
        ),
        (
            seg("test.notes", "Moonbeam draft", "", at(4)),
            Signals::default(),
            "c1",
            "title",
        ),
        (
            seg("test.lumenapp", "Canvas", "", at(5)),
            Signals::default(),
            "c1",
            "app",
        ),
    ];
    let mut want = Vec::new();
    for (seg, signals, client, rule) in cases {
        want.push((seg.started_at, Some(client.into()), Some(rule.into())));
        w.closed(seg, 4, signals);
    }
    assert_eq!(w.spans(), want);
}

#[test]
fn an_undecided_segment_writes_no_span() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Lunch list", "", monday()),
        12,
        Signals::default(),
    );
    // A private one is not read at all, though its title would place it.
    let private = NewSegment {
        private: true,
        ..seg("test.notes", "Moonbeam", "", monday() + 15 * MIN)
    };
    w.closed(private, 4, Signals::default());
    assert_eq!(w.spans(), Vec::new());
    // The segments stay in the screen store, for part 2 to decide.
    assert_eq!(w.segments(), 2);
}

#[test]
fn a_screen_delete_removes_unlocked_hour_spans_in_its_span() {
    let w = World::new();
    let last_week = monday() - 7 * 86_400;
    // A reviewed week: what it holds stays whatever the screen store loses.
    w.closed(
        seg("test.notes", "Moonbeam", "", last_week),
        4,
        Signals::default(),
    );
    w.hours.lock_week(last_week * 1000, now()).unwrap();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        9,
        Signals::default(),
    );
    w.closed(
        seg("test.notes", "Moonbeam", "", monday() + 20 * MIN),
        4,
        Signals::default(),
    );
    assert_eq!(w.spans().len(), 4);

    let gone = w
        .store
        .forget(last_week, monday() + 10 * MIN, &w.hours)
        .unwrap();

    assert_eq!(gone, 2);
    assert_eq!(w.segments(), 1);
    let starts: Vec<i64> = w.spans().into_iter().map(|(s, ..)| s).collect();
    assert_eq!(starts, [last_week, monday() + 20 * MIN]);
}

#[test]
fn no_title_reaches_the_hours_store() {
    let w = World::new();
    let title = format!("{CANARY} Moonbeam");
    let url = format!("https://lumen.example.test/{CANARY}");
    // The older capture's row, moved in before brain's own capture took over.
    let moved = seg("test.notes", &title, "", monday() - 20 * MIN);
    let to = ToHours {
        hours: &w.hours,
        terminals: &[],
        signals: &|_| Ok(Signals::default()),
    };
    w.store
        .move_in("row-7", &moved, moved.started_at + 60, &to, now())
        .unwrap();
    w.closed(
        seg("test.browser", &title, &url, monday()),
        7,
        Signals::default(),
    );
    w.closed(
        seg("test.notes", CANARY, "", monday() + 10 * MIN),
        3,
        Signals::default(),
    );
    assert!(w.spans().len() >= 3, "the canary segments were placed");
    assert!(took_over(&w.hours).unwrap().is_some());
    drop(w.store);
    drop(w.hours);
    for entry in fs::read_dir(w.dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_file()
            || !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("brain")
        {
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let held = bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes());
        assert!(!held, "{} holds the canary", path.display());
    }
}
