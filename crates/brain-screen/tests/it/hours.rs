//! Hours from the screen store's closed segments: each placed by the rules or left alone, never
//! a title in the hours store, and a screen delete taking the unlocked spans of its time with it.
//! Every client, app and title here is made up.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use brain_hours::{AppType, Hours, Line, SignKind, Signals, Switch, Typed};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::clock::day_start;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use brain_screen::{Keys, MIGRATIONS, NewSegment, Older, Store, ToHours, took_over};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use tempfile::TempDir;
use zeroize::Zeroizing;

pub(crate) const MIN: i64 = 60;

/// A title no rule reads and no file may hold.
const CANARY: &str = "Quillfeather-Canary-50417";

pub(crate) fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

/// 04:00 on Monday 7 December 2026 in Auckland, in seconds: a day start and a block start.
pub(crate) fn monday() -> i64 {
    day_start("2026-12-07T10:00:00+13:00".parse().unwrap(), &tz()).as_second()
}

/// The screen store's key, held by the test.
const KEY: [u8; 32] = [7; 32];

pub(crate) struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(KEY.to_vec())))
    }

    fn store(&self, _key: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// The hours store of a data folder a writer has made, with hours on.
pub(crate) fn hours_store(dirs: &Dirs) -> Hours {
    for migrations in [
        brain_index::store::MIGRATIONS,
        brain_hours::BRAIN_HOURS_MIGRATIONS,
    ] {
        let brain = dirs.data.join(files::BRAIN);
        drop(db::open(&brain, migrations, Durability::Full).unwrap());
    }
    let made = Path::new(files::BRAIN_MADE);
    write_atomic(&dirs.data, made, b"", Privacy::Private).unwrap();
    let hours = Hours::open_in(&dirs.data, tz()).unwrap();
    hours.set_switch(Switch::On).unwrap();
    hours
}

pub(crate) fn no_signals(_: i64) -> anyhow::Result<Signals> {
    Ok(Signals::default())
}

/// What a delete places with: no terminals, nothing recorded.
pub(crate) fn forget_to(hours: &Hours) -> ToHours<'_> {
    ToHours {
        hours,
        terminals: &[],
        signals: &no_signals,
    }
}

/// A row of the older capture, its app of kind other.
pub(crate) fn older(source_id: i64, uid: &str) -> Older<'_> {
    Older {
        source_id,
        uid,
        kind: AppType::Other,
    }
}

/// A data folder with hours on and the screen store.
pub(crate) struct World {
    _home: TempDir,
    pub(crate) dirs: Dirs,
    pub(crate) hours: Hours,
    pub(crate) store: Store,
    /// A folder the repository sign names, real on every OS.
    pub(crate) repo: PathBuf,
}

impl World {
    pub(crate) fn new() -> World {
        let home = TempDir::new().unwrap();
        let dirs = Dirs::from_home(home.path());
        let hours = hours_store(&dirs);
        let repo = dirs.data.join("work").join("lumen");
        fs::create_dir_all(&repo).unwrap();
        directory(&hours, &repo);
        let store = Store::open(&dirs, &TestKey).unwrap();
        World {
            _home: home,
            dirs,
            hours,
            store,
            repo,
        }
    }

    pub(crate) fn to<'a>(
        &'a self,
        signals: &'a dyn Fn(i64) -> anyhow::Result<Signals>,
    ) -> ToHours<'a> {
        ToHours {
            hours: &self.hours,
            terminals: &[],
            signals,
        }
    }

    /// Opens a segment and closes it `mins` minutes later, placing it with `signals`.
    pub(crate) fn closed(&self, seg: NewSegment, mins: i64, signals: Signals) -> i64 {
        let id = self.store.open_segment(&seg).unwrap();
        let signals = move |_| Ok(signals.clone());
        let terminals = ["test.term".to_string()];
        let to = ToHours {
            terminals: &terminals,
            ..self.to(&signals)
        };
        self.store
            .close_segment(id, seg.started_at + mins * MIN, &to, now())
            .unwrap();
        id
    }

    /// Each span: its start in seconds, client, rule.
    pub(crate) fn spans(&self) -> Vec<(i64, Option<String>, Option<String>)> {
        let conn = Connection::open(self.dirs.data.join(files::BRAIN)).unwrap();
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

    /// Each span: its key, start and end, in milliseconds.
    pub(crate) fn keyed(&self) -> Vec<(String, i64, i64)> {
        let conn = Connection::open(self.dirs.data.join(files::BRAIN)).unwrap();
        let mut stmt = conn
            .prepare("SELECT key, start_ms, end_ms FROM hour_spans ORDER BY start_ms, key")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Deletes segment `id` through a connection of its own, as another process would.
    pub(crate) fn drop_segment(&self, id: i64) {
        let conn = self.screen();
        conn.execute("DELETE FROM screen_segments WHERE id = ?1", [id])
            .unwrap();
    }

    /// Writes `n` closed segments a minute long, two minutes apart from Monday, straight into
    /// the store, as a capture of weeks would leave them, none placed yet.
    pub(crate) fn many(&self, n: i64) {
        let mut conn = self.screen();
        let tx = conn.transaction().unwrap();
        for i in 0..n {
            let at = monday() + i * 2 * MIN;
            tx.execute(
                "INSERT INTO screen_segments (bundle_id, title, url, started_at, ended_at, private)
                 VALUES ('test.notes', 'Moonbeam', '', ?1, ?2, 0)",
                [at, at + MIN],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }

    /// Makes today's daily copy of the hours record, the only one, and gives its path.
    pub(crate) fn copy(&self) -> std::path::PathBuf {
        let today = "2027-01-06".parse().unwrap();
        assert!(brain_index::store::copy_today(&self.dirs.data, today).unwrap());
        let copies = self.dirs.data.join(files::BRAIN_COPIES);
        let mut all = std::fs::read_dir(copies).unwrap();
        all.next().unwrap().unwrap().path()
    }

    /// The screen store, opened under the test's key beside the store's own connection.
    pub(crate) fn screen(&self) -> Connection {
        let path = self.dirs.data.join(files::SCREEN_DIR).join("screen.db");
        db::open_keyed(&path, MIGRATIONS, &KEY).unwrap()
    }

    /// Each segment's end, in the order they were opened, read under the test's key.
    pub(crate) fn ends(&self) -> Vec<Option<i64>> {
        let conn = self.screen();
        let mut stmt = conn
            .prepare("SELECT ended_at FROM screen_segments ORDER BY id")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }
}

pub(crate) fn now() -> i64 {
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

pub(crate) fn seg(app: &str, title: &str, url: &str, at: i64) -> NewSegment {
    NewSegment {
        bundle_id: app.into(),
        title: title.into(),
        url: url.into(),
        started_at: at,
        private: false,
        stretch_id: None,
    }
}

pub(crate) fn typed(cwd: Option<&Path>, branch: Option<&str>) -> Signals {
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
    // The segments stay in the screen store, closed, for part 2 to decide.
    assert_eq!(w.ends().len(), 2);
    assert!(w.ends().iter().all(Option::is_some));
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
        .forget(last_week, monday() + 10 * MIN, &forget_to(&w.hours), now())
        .unwrap();

    assert_eq!(gone, 2);
    assert_eq!(w.ends().len(), 1);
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
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    w.store
        .move_in(
            &older(7, "row-7"),
            &moved,
            moved.started_at + 60,
            &to,
            now(),
        )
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
    let data = w.dirs.data.clone();
    drop(w.store);
    drop(w.hours);
    for entry in fs::read_dir(&data).unwrap() {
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

#[test]
fn a_failed_placement_leaves_the_segment_open() {
    let w = World::new();
    let id = w
        .store
        .open_segment(&seg("test.notes", "Moonbeam", "", monday()))
        .unwrap();
    let failing = |_| anyhow::bail!("the sessions could not be read");
    let to = w.to(&failing);
    let end = monday() + 4 * MIN;
    assert!(w.store.close_segment(id, end, &to, now()).is_err());
    assert_eq!(w.ends(), [None]);
    assert_eq!(w.spans(), Vec::new());
    // Nor did brain's capture take over: the bridge still counts.
    assert_eq!(took_over(&w.hours).unwrap(), None);

    // The next close places it.
    let none = |_| Ok(Signals::default());
    let to = w.to(&none);
    assert_eq!(w.store.close_segment(id, end, &to, now()).unwrap(), 1);
    assert_eq!(w.ends(), [Some(end)]);
    assert_eq!(w.spans().len(), 1);
    assert_eq!(took_over(&w.hours).unwrap(), Some(monday() * 1000));
}

/// A store opened by a brain that knew only the first two steps, a row in it with every column
/// set, then opened by this one: the rebuild that keeps ids from being given again keeps the
/// row as it was, and the next row takes a higher id.
#[test]
fn a_store_from_before_ids_were_kept_keeps_its_segments() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("screen.db");
    let row = "SELECT id, bundle_id, title, url, started_at, ended_at, private, stretch_id, marked,
         moved_uid, moved_kind FROM screen_segments";
    type Row = (
        i64,
        String,
        String,
        String,
        i64,
        i64,
        i64,
        i64,
        i64,
        String,
        String,
    );
    let read = |conn: &Connection| -> Vec<Row> {
        let mut stmt = conn.prepare(row).unwrap();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
            ))
        });
        rows.unwrap().map(Result::unwrap).collect()
    };
    let before = {
        let conn = db::open_keyed(&path, &MIGRATIONS.first(2), &KEY).unwrap();
        conn.execute(
            "INSERT INTO screen_segments(id, bundle_id, title, url, started_at, ended_at, private,
                 stretch_id, marked, moved_uid, moved_kind)
             VALUES (7, 'test.notes', 'Moonbeam', 'https://example.test/', 100, 160, 1, 3, 1,
                 'row-7', 'editor')",
            [],
        )
        .unwrap();
        read(&conn)
    };
    let conn = db::open_keyed(&path, MIGRATIONS, &KEY).unwrap();
    assert_eq!(read(&conn), before);
    conn.execute("DELETE FROM screen_segments", []).unwrap();
    conn.execute(
        "INSERT INTO screen_segments(bundle_id, title, url, started_at, private)
         VALUES ('test.notes', '', '', 200, 0)",
        [],
    )
    .unwrap();
    assert!(conn.last_insert_rowid() > 7);
}
