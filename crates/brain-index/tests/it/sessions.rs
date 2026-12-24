use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::people::{Name, Scope, Source, note_decline};
use brain_index::sessions::{
    BRAIN_SESSIONS_MIGRATIONS, CACHE_SESSIONS_MIGRATIONS, Exchange, Hit,
    LEGACY_SESSIONS_MIGRATIONS, Parsed, Sessions, Switch, Taken, Which, project_name,
    project_under,
};
use brain_index::store;
use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use rusqlite::Connection;

/// Noon here on a day of November 2026.
fn at(day: i8) -> Timestamp {
    let noon = date(2026, 11, day).at(12, 0, 0, 0);
    noon.to_zoned(TimeZone::system()).unwrap().timestamp()
}

fn day(day: i8) -> Date {
    date(2026, 11, day)
}

fn ex(uuid: &str, session: &str, on: i8, text: &str) -> Exchange {
    Exchange {
        uuid: uuid.into(),
        records: vec![uuid.into()],
        session: session.into(),
        cwd: Some("/work/kiln".into()),
        branch: None,
        at: at(on),
        until: at(on),
        agent: false,
        typed: false,
        text: text.into(),
        title: None,
    }
}

/// A data folder as a writer's start leaves it: both files, every sessions step, and the marker.
fn ready() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let brain = dir.path().join(files::BRAIN);
    for migrations in [store::MIGRATIONS, BRAIN_SESSIONS_MIGRATIONS] {
        drop(db::open(&brain, migrations, Durability::Full).unwrap());
    }
    // One file holds the index and what was said, as a writer's start makes it.
    for migrations in [db::INDEX_MIGRATIONS, CACHE_SESSIONS_MIGRATIONS] {
        let cache = dir.path().join(files::CACHE);
        drop(db::open(&cache, migrations, Durability::Normal).unwrap());
    }
    fs::write(dir.path().join(files::BRAIN_MADE), "").unwrap();
    dir
}

fn sql(data: &Path, file: &str) -> Connection {
    Connection::open(data.join(file)).unwrap()
}

fn count(data: &Path, file: &str, sql_of: &str) -> i64 {
    sql(data, file).query_row(sql_of, [], |r| r.get(0)).unwrap()
}

fn mirror_complete(data: &Path) -> bool {
    count(
        data,
        files::CACHE,
        "SELECT count(*) FROM fence_meta WHERE key = 'fence_mirror_complete' AND value = '1'",
    ) == 1
}

struct Store {
    dir: tempfile::TempDir,
    s: Sessions,
}

impl Store {
    /// A store switched on, today the 28th.
    fn new() -> Store {
        let dir = ready();
        let mut s = Sessions::open(dir.path(), at(28), "1").unwrap();
        s.set_switch(Switch::On).unwrap();
        Store { dir, s }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    fn take(&mut self, file: &str, exchanges: Vec<Exchange>) -> Taken {
        self.titled(file, exchanges, Vec::new())
    }

    fn titled(
        &mut self,
        file: &str,
        exchanges: Vec<Exchange>,
        titles: Vec<(String, String, u8)>,
    ) -> Taken {
        let read = Parsed {
            exchanges,
            titles,
            withheld: 0,
            agents: false,
        };
        self.s.take_file(Path::new(file), (1, 1), &read).unwrap()
    }

    fn find(&self, query: &str) -> Vec<Hit> {
        self.s.search(query, 10, None, None).unwrap()
    }

    fn texts(&self, query: &str) -> Vec<String> {
        self.find(query).into_iter().map(|h| h.text).collect()
    }

    /// Whether any file in the data folder, however deep, holds `needle` in its bytes.
    fn holds(&self, needle: &str) -> bool {
        held_under(self.dir.path(), needle)
    }
}

fn held_under(dir: &Path, needle: &str) -> bool {
    fs::read_dir(dir).unwrap().flatten().any(|e| {
        if e.path().is_dir() {
            return held_under(&e.path(), needle);
        }
        let bytes = fs::read(e.path()).unwrap_or_default();
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    })
}

#[test]
fn an_exchange_is_found_by_one_of_its_words() {
    let mut t = Store::new();
    t.titled(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "where is the glaze\n\non the top shelf")],
        vec![("s1".into(), "Glazes".into(), 1)],
    );
    let hits = t.find("which shelf holds the glazes?");
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.session, "s1");
    assert_eq!(hit.title.as_deref(), Some("Glazes"));
    assert_eq!(hit.cwd.as_deref(), Some("/work/kiln"));
    assert_eq!(hit.at, at(20));
    assert!(!hit.agent);
    assert!(hit.text.contains("top shelf"));
    assert_eq!(hit.score, None);
}

/// A session never finds itself: what it is asking now is not an answer to it.
#[test]
fn a_search_leaves_out_the_session_asking() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, "where is the glaze\n\non the top shelf"),
            ex("u2", "s2", 21, "where is the glaze\n\nin the kiln shed"),
        ],
    );
    let hits = t.s.search("glaze", 10, None, Some("s1")).unwrap();
    let sessions: Vec<&str> = hits.iter().map(|h| h.session.as_str()).collect();
    assert_eq!(sessions, ["s2"]);
}

#[test]
fn a_query_of_stopwords_finds_nothing() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "this is the one that we had")],
    );
    assert!(t.find("what is the").is_empty());
    assert!(t.find("").is_empty());
    assert!(t.find("\"AND NOT (").is_empty());
}

#[test]
fn an_unrelated_exchange_falls_below_the_floor() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex(
                "u1",
                "s1",
                20,
                "how hot does the kiln get for a glaze firing\n\n1240 degrees",
            ),
            ex(
                "u2",
                "s2",
                20,
                "what colour should the kiln shed door be\n\ngreen would suit it",
            ),
        ],
    );
    let hits =
        t.s.search(
            "what temperature is the glaze fired at in the kiln",
            10,
            Some(brain_index::rerank::local().unwrap()),
            None,
        )
        .unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].session, "s1");
    assert!(hits[0].score.is_some_and(|score| score >= 0.0));
}

/// Notes' rule for a short search holds for past sessions too: three words or fewer keep the
/// exchanges holding every one that names something, though the cross-encoder puts them under the
/// floor. Anything longer, or a word none holds, is judged as before.
#[test]
fn a_short_search_keeps_the_exchanges_holding_its_words() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex(
                "u1",
                "s1",
                20,
                "the plumber wants a booking form and asked for a meeting next Thursday\n\nI will draft it",
            ),
            ex("u2", "s2", 21, "prune the apple trees in July\n\nnoted"),
        ],
    );
    let found = |words: &str| -> Vec<String> {
        let hits =
            t.s.search(words, 10, Some(brain_index::rerank::local().unwrap()), None)
                .unwrap();
        assert!(hits.iter().all(|h| h.score.is_some()), "{words}");
        hits.into_iter().map(|h| h.session).collect()
    };
    for words in ["meeting", "our - meeting", "booking form thursday"] {
        assert_eq!(found(words), ["s1"], "{words}");
    }
    // "the?" reaches the judging, unlike "what is the", and names nothing to hold.
    for words in [
        "meeting zeppelin",
        "next draft will form",
        "what is the",
        "the?",
    ] {
        assert_eq!(found(words), Vec::<String>::new(), "{words}");
    }
}

/// An AI tool can send any text, and SQLite reads a NUL as the end of a string.
#[test]
fn a_nul_in_a_query_separates_words() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "where is the glaze")]);
    assert_eq!(t.texts("glaze\0shelf").len(), 1);
}

#[test]
fn reading_again_replaces_an_exchange() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let mut longer = ex("u1", "s1", 20, "glaze shelf by the window");
    longer.records.push("a1".into());
    t.take("a.jsonl", vec![longer]);
    assert_eq!(t.texts("glaze"), ["glaze shelf by the window"]);
}

/// A fork holds the same records under another session id, and may hold fewer of them.
#[test]
fn a_shorter_copy_never_replaces_a_longer_one() {
    let mut long = ex("u1", "s1", 20, "glaze shelf and the whole answer");
    long.records.push("a1".into());
    let short = ex("u1", "s2", 20, "glaze shelf");
    for (first, then) in [(&long, &short), (&short, &long)] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![first.clone()]);
        t.take("b.jsonl", vec![then.clone()]);
        assert_eq!(t.texts("glaze"), [long.text.clone()]);
    }
    for session in ["s1", "s2"] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![long.clone()]);
        t.take("b.jsonl", vec![short.clone()]);
        let gone =
            t.s.delete(&Which::Session(session.into()), &Default::default(), at(28))
                .unwrap();
        assert_eq!(gone.exchanges, 1, "{session}");
        assert!(t.find("glaze").is_empty(), "{session}");
    }
}

/// A longer file read again holds its own records, whatever a fork of it added.
#[test]
fn a_fork_with_its_own_answer_never_pins_the_first() {
    let mut t = Store::new();
    let mut first = ex("u1", "s1", 20, "glaze shelf, first answer");
    first.records.push("a1".into());
    let mut fork = ex("u1", "s2", 20, "glaze shelf, another answer");
    fork.records.push("b1".into());
    t.take("a.jsonl", vec![first.clone()]);
    t.take("b.jsonl", vec![fork]);
    assert_eq!(t.texts("glaze"), [first.text.clone()]);
    first.records.push("a2".into());
    first.text = "glaze shelf, first answer, and more".into();
    t.take("a.jsonl", vec![first.clone()]);
    assert_eq!(t.texts("glaze"), [first.text.clone()]);
    // A record first seen in the fork is one of the text kept once a longer reading holds it.
    let mut both = first.clone();
    both.records.push("b1".into());
    both.text = "glaze shelf, both answers".into();
    t.take("a.jsonl", vec![both.clone()]);
    t.take("a.jsonl", vec![first]);
    assert_eq!(t.texts("glaze"), [both.text]);
}

#[test]
fn a_title_goes_with_its_last_exchange() {
    let one = || {
        let mut t = Store::new();
        t.titled(
            "a.jsonl",
            vec![ex("u1", "s1", 2, "glaze shelf")],
            vec![("s1".into(), "qzvx7title".into(), 2)],
        );
        assert!(t.holds("qzvx7title"));
        t
    };
    let mut t = one();
    assert_eq!(t.s.skip(Path::new("/work/kiln")).unwrap().exchanges, 1);
    assert!(!t.holds("qzvx7title"), "after skip");
    let mut t = one();
    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    assert!(!t.holds("qzvx7title"), "after delete");
    let mut t = one();
    t.s.set_days(7).unwrap();
    assert_eq!(t.s.prune(at(28)).unwrap(), 1);
    assert!(!t.holds("qzvx7title"), "after prune");
}

#[test]
fn a_paused_store_marks_no_file_read() {
    let mut t = Store::new();
    t.s.set_paused(true).unwrap();
    assert_eq!(
        t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]),
        Taken::Off
    );
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
    t.s.set_paused(false).unwrap();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]);
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), Some((1, 1)));
    t.s.forget_reads().unwrap();
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
}

#[test]
fn off_or_paused_refuses_every_row() {
    let dir = ready();
    let mut s = Sessions::open(dir.path(), at(28), "1").unwrap();
    let read = Parsed {
        exchanges: vec![ex("u1", "s1", 20, "glaze")],
        titles: vec![("s1".into(), "Glazes".into(), 1)],
        withheld: 0,
        agents: false,
    };
    // Never asked reads as off.
    assert_eq!(s.settings().unwrap().switch, None);
    for switch in [None, Some(Switch::Off)] {
        if let Some(switch) = switch {
            s.set_switch(switch).unwrap();
        }
        let taken = s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
        assert_eq!(taken, Taken::Off);
    }
    s.set_switch(Switch::On).unwrap();
    s.set_paused(true).unwrap();
    let taken = s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
    assert_eq!(taken, Taken::Off);
    assert!(s.search("glaze", 10, None, None).unwrap().is_empty());
}

#[test]
fn a_deleted_exchange_leaves_no_bytes_in_the_store_or_its_log() {
    let mut t = Store::new();
    // Held open, so closing the writer never folds the log away by itself.
    let other = sql(t.dir.path(), files::CACHE);
    other
        .query_row("SELECT count(*) FROM session_exchanges", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
    );
    // A second, so the index keeps a segment that held the deleted words.
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    assert!(t.holds("qzvx7word"));
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert!(!gone.log_kept);
    assert!(!t.holds("qzvx7word"));
    drop(other);
}

#[test]
fn a_tombstoned_session_or_range_is_refused() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 10, "glaze one"),
            ex("u2", "s2", 12, "glaze two"),
        ],
    );
    let preview =
        t.s.preview(
            &Which::Days {
                from: day(12),
                to: day(13),
                folders: Vec::new(),
            },
            &Default::default(),
        )
        .unwrap();
    assert_eq!(preview.exchanges, 1);
    assert_eq!(preview.sessions, ["s2"]);
    assert_eq!(preview.by_folder.get("/work/kiln"), Some(&1));
    assert_eq!(t.find("glaze").len(), 2, "a preview deletes nothing");

    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    t.s.delete(
        &Which::Days {
            from: day(12),
            to: day(13),
            folders: vec!["/work/kiln".into()],
        },
        &Default::default(),
        at(28),
    )
    .unwrap();
    assert!(t.find("glaze").is_empty());

    // The same records under another session id, new records of the deleted session, and a
    // new record dated inside the deleted days under the named folder.
    let mut other_folder = ex("u6", "s6", 13, "glaze in another folder");
    other_folder.cwd = Some("/work/loom".into());
    let taken = t.take(
        "b.jsonl",
        vec![
            ex("u1", "s9", 10, "glaze copied by a fork"),
            ex("u3", "s1", 20, "glaze said later in the deleted session"),
            ex("u4", "s4", 13, "glaze dated inside the deleted days"),
            ex("u5", "s5", 14, "glaze after the days"),
            other_folder,
        ],
    );
    assert_eq!(
        taken,
        Taken::Read {
            stored: 2,
            refused: 3
        }
    );
    let mut texts = t.texts("glaze");
    texts.sort();
    assert_eq!(texts, ["glaze after the days", "glaze in another folder"]);
}

/// An answer that went on into a later day is words said that day: deleting the day takes it,
/// and a copy read again is refused.
#[test]
fn deleting_a_day_takes_what_was_said_on_it_whenever_it_began() {
    let mut t = Store::new();
    let mut long = ex("u1", "s1", 10, "glaze, finished two days later");
    long.until = at(12);
    t.take(
        "a.jsonl",
        vec![long.clone(), ex("u2", "s2", 14, "glaze after")],
    );
    let day_of = |d: i8| Which::Days {
        from: day(d),
        to: day(d),
        folders: Vec::new(),
    };
    assert_eq!(
        t.s.preview(&day_of(9), &Default::default())
            .unwrap()
            .exchanges,
        0
    );
    assert_eq!(
        t.s.preview(&day_of(13), &Default::default())
            .unwrap()
            .exchanges,
        0
    );
    for on in [10, 11, 12] {
        assert_eq!(
            t.s.preview(&day_of(on), &Default::default())
                .unwrap()
                .exchanges,
            1,
            "{on}"
        );
    }
    t.s.delete(&day_of(12), &Default::default(), at(28))
        .unwrap();
    assert_eq!(t.texts("glaze"), ["glaze after"]);
    // The same span under another record, as a rewritten file would give.
    long.uuid = "u9".into();
    long.records = vec!["u9".into()];
    t.take("b.jsonl", vec![long]);
    assert_eq!(t.texts("glaze"), ["glaze after"]);
}

/// A session deleted before any of it was read is still never read.
#[test]
fn a_session_deleted_before_it_was_read_is_refused() {
    let mut t = Store::new();
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert_eq!(gone.exchanges, 0);
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze")]);
    assert!(t.find("glaze").is_empty());
}

#[test]
fn a_skipped_folder_takes_what_is_under_it() {
    let mut t = Store::new();
    let in_folder = |uuid: &str, cwd: &str| {
        let mut e = ex(uuid, uuid, 20, &format!("glaze {uuid}"));
        e.cwd = Some(cwd.into());
        e
    };
    let all = vec![
        in_folder("top", "/work/kiln"),
        in_folder("under", "/work/kiln/.claude/worktrees/a"),
        in_folder("beside", "/work/kiln-shed"),
    ];
    t.take("a.jsonl", all.clone());
    assert_eq!(t.s.skip(Path::new("/work/kiln")).unwrap().exchanges, 2);
    assert_eq!(t.texts("glaze"), ["glaze beside"]);
    assert_eq!(t.s.skipped().unwrap(), [PathBuf::from("/work/kiln")]);
    t.take("a.jsonl", all.clone());
    assert_eq!(t.texts("glaze"), ["glaze beside"]);
    t.s.unskip(Path::new("/work/kiln")).unwrap();
    assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
    t.take("a.jsonl", all);
    assert_eq!(t.find("glaze").len(), 3);
}

#[test]
fn pruning_drops_what_is_older_than_the_window() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, "glaze old"),
            ex("u2", "s2", 27, "glaze new"),
        ],
    );
    t.s.set_days(7).unwrap();
    assert_eq!(t.s.prune(at(28)).unwrap(), 1);
    assert_eq!(t.texts("glaze"), ["glaze new"]);
    // And what is older is never taken in.
    let taken = t.take("b.jsonl", vec![ex("u3", "s3", 20, "glaze old again")]);
    assert_eq!(
        taken,
        Taken::Read {
            stored: 0,
            refused: 1
        }
    );
}

#[test]
fn a_new_version_drops_what_now_holds_a_secret() {
    let mut t = Store::new();
    let secret = format!("password={}", "q7".repeat(6));
    t.titled(
        "a.jsonl",
        vec![
            ex("u1", "s1", 20, &format!("glaze {secret}")),
            ex("u2", "s2", 20, "glaze shelf"),
            ex("u3", "s3", 20, "glaze kiln"),
        ],
        vec![("s3".into(), format!("about {secret}"), 2)],
    );
    let again = Sessions::open(&t.path(), at(28), "1").unwrap();
    assert_eq!(again.search("glaze", 10, None, None).unwrap().len(), 3);
    let newer = Sessions::open(&t.path(), at(28), "2").unwrap();
    let mut left = newer.search("glaze", 10, None, None).unwrap();
    left.sort_by(|a, b| a.session.cmp(&b.session));
    let kept: Vec<_> = left
        .iter()
        .map(|h| (h.session.as_str(), &h.title))
        .collect();
    assert_eq!(kept, [("s2", &None), ("s3", &None)]);
    assert!(!t.holds(&secret));
}

#[test]
fn days_outside_7_to_365_read_as_the_nearest() {
    let mut t = Store::new();
    assert_eq!(t.s.settings().unwrap().days, 90);
    for (set, read) in [(1, 7), (7, 7), (200, 200), (365, 365), (9999, 365)] {
        t.s.set_days(set).unwrap();
        assert_eq!(t.s.settings().unwrap().days, read);
    }
}

#[test]
fn a_lower_title_never_replaces_a_higher() {
    let mut t = Store::new();
    let title = |t: &mut Store, text: &str, rank: u8| {
        t.titled(
            "a.jsonl",
            vec![ex("u1", "s1", 20, "glaze")],
            vec![("s1".into(), text.into(), rank)],
        );
        t.find("glaze")[0].title.clone().unwrap()
    };
    assert_eq!(title(&mut t, "first turn", 0), "first turn");
    assert_eq!(title(&mut t, "made by the model", 1), "made by the model");
    assert_eq!(
        title(&mut t, "named by the person", 2),
        "named by the person"
    );
    assert_eq!(title(&mut t, "made again", 1), "named by the person");
    assert_eq!(title(&mut t, "named again", 2), "named again");
}

/// A title is a session's own: an agent's briefing never names it, and dropping agent rows
/// takes nothing else.
#[test]
fn agent_rows_give_no_title_and_drop_apart() {
    let mut t = Store::new();
    let mut agent = ex("a1", "s1", 20, "glaze briefing for an agent");
    agent.agent = true;
    t.titled(
        "s1/agent.jsonl",
        vec![agent],
        vec![("s1".into(), "Briefing".into(), 0)],
    );
    assert_eq!(t.find("glaze")[0].title, None);
    t.titled(
        "s1.jsonl",
        vec![ex("u1", "s1", 20, "glaze question")],
        vec![("s1".into(), "Glazes".into(), 0)],
    );
    assert_eq!(t.s.set_agents(false).unwrap().exchanges, 1);
    let left = t.find("glaze");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].title.as_deref(), Some("Glazes"));
}

/// The rows are gone at the first try, so the next finds none to take and must not say done.
#[test]
fn a_repeated_drop_of_agents_still_says_the_log_is_kept() {
    let mut t = Store::new();
    let mut said = ex("a1", "s1", 20, "the qzvx7word from an agent");
    said.agent = true;
    t.take("s1/agent.jsonl", vec![said]);
    t.take("s2.jsonl", vec![ex("u1", "s2", 20, "an unrelated line")]);
    let reader = sql(t.dir.path(), files::CACHE);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM session_exchanges")
        .unwrap();

    for (attempt, dropped) in [("first", 1), ("again", 0)] {
        let gone = t.s.set_agents(false).unwrap();
        assert_eq!(
            (gone.exchanges, gone.log_kept),
            (dropped, true),
            "{attempt}"
        );
        assert!(t.holds("qzvx7word"), "{attempt}");
    }

    drop(reader);
    assert!(!t.s.set_agents(false).unwrap().log_kept);
    assert!(!t.holds("qzvx7word"));
}

fn said_by_agent(t: &mut Store) {
    t.s.set_agents(true).unwrap();
    let mut said = ex("a1", "s1", 20, "glaze briefing for an agent");
    said.agent = true;
    let read = Parsed {
        exchanges: vec![said],
        agents: true,
        ..Parsed::default()
    };
    t.s.take_file(Path::new("agent.jsonl"), (1, 1), &read)
        .unwrap();
}

#[test]
fn the_cut_untick_child() {
    if let Ok(data) = std::env::var("BRAIN_TEST_UNTICK_CRASH") {
        let mut s = Sessions::open(Path::new(&data), at(28), "1").unwrap();
        s.set_agents(false).unwrap();
    }
}

/// The untick and the words it drops are two files, so a cut between them is finished by the
/// next open and no later command.
#[test]
fn an_untick_cut_once_recorded_still_drops_what_agents_said() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze question")]);
    said_by_agent(&mut t);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["sessions::the_cut_untick_child", "--exact"])
        .env("BRAIN_TEST_UNTICK_CRASH", t.path())
        .env("BRAIN_TEST_ABORT_AT", "fence-committed")
        .status()
        .unwrap();
    assert!(!status.success(), "the child did not stop at the gate");
    assert_eq!(t.find("glaze").len(), 2, "cut too late");

    let again = Sessions::open(&t.path(), at(28), "1").unwrap();

    let left = again.search("glaze", 10, None, None).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].text, "glaze question");
}

#[test]
fn unticking_agents_takes_their_words_out_of_a_kept_store() {
    let mut t = Store::new();
    said_by_agent(&mut t);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    let held = "SELECT count(*) FROM session_exchanges";
    assert_eq!(count(&t.path(), ASIDE, held), 1);

    t.s.set_agents(false).unwrap();

    assert_eq!(count(&t.path(), ASIDE, held), 0);
    assert!(!t.holds("briefing"));
}

/// A record that was lost says nothing of agents, which is not an untick.
#[test]
fn what_agents_said_stays_until_they_are_unticked() {
    let mut t = Store::new();
    let mut said = ex("a1", "s1", 20, "glaze briefing for an agent");
    said.agent = true;
    t.take("s1/agent.jsonl", vec![said]);

    t.s.skip(Path::new("/elsewhere")).unwrap();

    assert_eq!(t.find("glaze").len(), 1);
}

/// A pass with nothing past the window has nothing to empty the log for.
#[test]
fn a_prune_with_nothing_old_leaves_the_log() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let log = t.path().join(format!("{}-wal", files::CACHE));
    assert!(fs::metadata(&log).unwrap().len() > 0);

    assert_eq!(t.s.prune(at(28)).unwrap(), 0);

    assert!(fs::metadata(&log).unwrap().len() > 0);
}

/// What agents said is read under one choice and written under the same, or not at all.
#[test]
fn a_choice_about_agents_made_under_a_read_holds() {
    let mut t = Store::new();
    let mut said = ex("u1", "s1", 20, "glaze from an agent");
    said.agent = true;
    for (parsed, chosen) in [(true, false), (false, true)] {
        t.s.set_agents(chosen).unwrap();
        let read = Parsed {
            exchanges: vec![said.clone()],
            agents: parsed,
            ..Parsed::default()
        };
        let taken = t.s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
        assert_eq!(taken, Taken::Off, "{parsed} {chosen}");
        assert_eq!(t.s.read_state(Path::new("a.jsonl")).unwrap(), None);
        assert!(t.find("glaze").is_empty());
    }
}

/// A caller's exchange of an agent is refused once agents are unticked, as the next look over the
/// words would drop it.
#[test]
fn an_agents_words_are_refused_once_agents_are_unticked() {
    let mut t = Store::new();
    t.s.set_agents(false).unwrap();
    let mut said = ex("a1", "s1", 20, "glaze briefing for an agent");
    said.agent = true;

    let taken = t.take("s1/agent.jsonl", vec![said]);

    assert_eq!(
        taken,
        Taken::Read {
            stored: 0,
            refused: 1
        }
    );
}

/// A file read again as it was leaves the full text index as it was.
#[test]
fn reading_the_same_words_again_rewrites_no_index() {
    let mut t = Store::new();
    let said = vec![
        ex("u1", "s1", 20, "glaze shelf"),
        ex("u2", "s2", 20, "kiln door"),
    ];
    t.take("a.jsonl", said.clone());
    let index = |t: &Store| -> Vec<(i64, Vec<u8>)> {
        let conn = sql(t.dir.path(), files::CACHE);
        let mut st = conn
            .prepare("SELECT id, block FROM session_exchanges_fts_data ORDER BY id")
            .unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let before = index(&t);
    t.take("a.jsonl", said);
    assert_eq!(index(&t), before);
}

/// What the person typed, `minute` minutes past noon on the 20th.
fn typed(uuid: &str, minute: i64, folder: &str, branch: Option<&str>) -> Exchange {
    let said = at(20) + jiff::SignedDuration::from_mins(minute);
    Exchange {
        cwd: Some(folder.into()),
        branch: branch.map(String::from),
        at: said,
        until: said,
        typed: true,
        ..ex(uuid, "s1", 20, "words")
    }
}

#[test]
fn typed_before_takes_the_newest_typed_exchange_in_the_window() {
    let mut store = Store::new();
    let unasked = Exchange {
        typed: false,
        ..typed("u3", 8, "/work/other", None)
    };
    store.take(
        "a.jsonl",
        vec![
            typed("u1", 0, "/work/kiln", None),
            typed("u2", 5, "/work/bolt", Some("fix/glaze")),
            unasked,
        ],
    );
    let ms = |minute: i64| (at(20) + jiff::SignedDuration::from_mins(minute)).as_millisecond();
    let before = |minute: i64| store.s.typed_before(ms(minute), 600_000).unwrap();
    let got = before(9).unwrap();
    assert_eq!(got.cwd.as_deref(), Some("/work/bolt"));
    assert_eq!(got.branch.as_deref(), Some("fix/glaze"));
    // One typed after the moment asked about is not before it.
    assert_eq!(before(4).unwrap().cwd.as_deref(), Some("/work/kiln"));
    // The window's first instant is inside it; one millisecond later is not.
    assert_eq!(before(15).unwrap().cwd.as_deref(), Some("/work/bolt"));
    assert!(store.s.typed_before(ms(15) + 1, 600_000).unwrap().is_none());
}

/// A copy of a session that holds an exchange as its first never takes away what a fuller
/// file said of it, whichever is read first.
#[test]
fn a_copy_never_takes_the_typed_flag_away() {
    for copy_first in [true, false] {
        let mut store = Store::new();
        let full = typed("u1", 0, "/work/kiln", None);
        let copy = Exchange {
            typed: false,
            ..full.clone()
        };
        let (first, second) = if copy_first {
            (copy, full)
        } else {
            (full, copy)
        };
        store.take("a.jsonl", vec![first]);
        store.take("b.jsonl", vec![second]);
        let ms = at(20).as_millisecond();
        assert!(
            store.s.typed_before(ms, 1).unwrap().is_some(),
            "{copy_first}"
        );
    }
}

/// The sessions store as the release before the typed migration made it.
const FIRST: &brain_index::db::Migrations = &brain_index::db::Migrations {
    namespace: "sessions",
    steps: &[(
        "0001_sessions",
        include_str!("../../migrations/sessions/0001_sessions.sql"),
    )],
};

#[test]
fn typed_migration_reads_every_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.db");
    let old = db::open(&path, FIRST, Durability::Normal).unwrap();
    old.execute_batch(
        "INSERT INTO reads(file, size, mtime_ns, withheld) VALUES ('a.jsonl', 1, 1, 0);
         INSERT INTO exchanges(uuid, session, at, until, agent, text)
         VALUES ('u1', 's1', 1, 1, 0, 'said before the flag');",
    )
    .unwrap();
    drop(old);
    let new = db::open(&path, LEGACY_SESSIONS_MIGRATIONS, Durability::Normal).unwrap();
    let rows = |table: &str| -> i64 {
        new.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(rows("reads"), 0);
    // What was stored before is kept, typed by nobody until its file is read again.
    assert_eq!(rows("exchanges WHERE typed = 0"), 1);
}

/// The last released brain knows one migration: it refuses the store.
#[test]
fn old_daemon_refuses_typed_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcripts.db");
    drop(db::open(&path, LEGACY_SESSIONS_MIGRATIONS, Durability::Normal).unwrap());
    let err = db::open(&path, FIRST, Durability::Normal).unwrap_err();
    assert!(
        err.downcast_ref::<brain_index::sessions::Newer>().is_some(),
        "{err:#}"
    );
}

/// A store a person has never switched on is none, and looking makes nothing.
#[test]
fn looking_for_a_store_nobody_switched_on_makes_nothing() {
    let none = tempfile::tempdir().unwrap();
    assert!(
        Sessions::open_existing(none.path(), at(28), "1")
            .unwrap()
            .is_none()
    );
    assert_eq!(fs::read_dir(none.path()).unwrap().count(), 0);

    let dir = ready();
    assert!(
        Sessions::open_existing(dir.path(), at(28), "1")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        count(
            dir.path(),
            files::BRAIN,
            "SELECT count(*) FROM session_meta WHERE key = 'switch'"
        ),
        0
    );
    Sessions::open(dir.path(), at(28), "1")
        .unwrap()
        .set_switch(Switch::Off)
        .unwrap();
    assert!(
        Sessions::open_existing(dir.path(), at(28), "1")
            .unwrap()
            .is_some()
    );
}

#[test]
fn opening_a_store_a_writer_has_not_made_makes_none() {
    let dir = tempfile::tempdir().unwrap();
    let err = Sessions::open(dir.path(), at(28), "1").err().unwrap();
    assert!(err.downcast_ref::<store::Updating>().is_some(), "{err:#}");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

const FUTURE: &db::Migrations = &db::Migrations {
    namespace: "sessions",
    steps: &[
        (
            "0001_sessions_truth",
            include_str!("../../migrations/brain_sessions/0001_sessions_truth.sql"),
        ),
        ("0099_future", "CREATE TABLE future(x);"),
    ],
};

/// A store a newer brain moved on is refused, not read as none.
#[test]
fn opening_an_existing_store_from_a_newer_brain_is_refused() {
    let dir = ready();
    drop(db::open(&dir.path().join(files::BRAIN), FUTURE, Durability::Full).unwrap());
    let err = Sessions::open_existing(dir.path(), at(28), "1")
        .err()
        .expect("a newer store opened");
    assert!(
        err.downcast_ref::<brain_index::sessions::Newer>().is_some(),
        "{err:#}"
    );
}

/// Every way of taking words out leaves none in `cache.db`, `brain.db`, their copies, or a
/// store set aside before.
#[test]
fn a_delete_leaves_no_byte_in_cache_brain_or_copies() {
    let mut t = Store::new();
    t.titled(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
        vec![("s1".into(), "about vhk9title".into(), 1)],
    );
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    let aside = t.path().join("transcripts-set-aside-2026-11-20.db");
    t.s.set_aside(&aside).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
    );
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    fs::create_dir(t.path().join(files::BRAIN_COPIES)).unwrap();
    fs::copy(
        t.path().join(files::BRAIN),
        t.path().join(files::BRAIN_COPIES).join("1.2026-11-20.db"),
    )
    .unwrap();
    assert!(t.holds("qzvx7word") && t.holds("vhk9title"));
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert!(!gone.log_kept);
    assert!(!t.holds("qzvx7word"), "the words are still on disk");
    assert!(!t.holds("vhk9title"), "the title is still on disk");
    assert!(mirror_complete(t.dir.path()));
    assert_eq!(t.texts("unrelated").len(), 1);
}

/// The process a cut delete runs in; it does nothing unless a test starts it.
#[test]
fn the_cut_delete_child() {
    if let Ok(data) = std::env::var("BRAIN_TEST_FENCE_CRASH") {
        let mut s = Sessions::open(Path::new(&data), at(28), "1").unwrap();
        s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    }
}

/// Deletes `s1` from the store at `data` in a process that dies once `brain.db` has the fence.
fn cut_delete(data: &Path) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["sessions::the_cut_delete_child", "--exact"])
        .env("BRAIN_TEST_FENCE_CRASH", data)
        .env("BRAIN_TEST_ABORT_AT", "fence-committed")
        .status()
        .unwrap();
    assert!(!status.success(), "the child did not stop at the gate");
}

/// A fence that reached `brain.db` with no mirror written leaves the mirror marked incomplete,
/// and the next open puts it right before anything is searched.
#[test]
fn a_cut_delete_is_finished_at_the_next_open() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    assert!(mirror_complete(t.dir.path()));
    cut_delete(t.dir.path());
    let data = t.path();
    assert!(!mirror_complete(&data));
    let again = Sessions::open(&data, at(28), "1").unwrap();
    assert!(again.search("glaze", 10, None, None).unwrap().is_empty());
    assert!(mirror_complete(&data));
    assert_eq!(
        count(
            &data,
            files::CACHE,
            "SELECT count(*) FROM fence_session_tombstones WHERE kind = 'session'"
        ),
        1
    );
}

const ASIDE: &str = "transcripts-set-aside-2026-11-20.db";

/// `u1` of `s1` both set aside and held again, then deleted by a run cut short.
fn cut_delete_over_a_set_aside_store() -> Store {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    cut_delete(t.dir.path());
    t
}

fn decline(data: &Path) -> anyhow::Result<()> {
    let held = store::Store::open(data)?;
    let name = Name::new("Sam Potter").unwrap();
    note_decline(&held, &[name], Scope::Record, Source::Told, "", at(28))
}

/// A no heard after a cut delete does not mark as done the scrub that delete still owes.
#[test]
fn a_decline_after_a_cut_delete_leaves_the_scrub_owed() {
    let t = cut_delete_over_a_set_aside_store();
    decline(t.dir.path()).unwrap();
    assert!(!mirror_complete(t.dir.path()));
    Sessions::open(t.dir.path(), at(28), "1").unwrap();
    assert_eq!(
        count(&t.path(), ASIDE, "SELECT count(*) FROM session_exchanges"),
        0
    );
}

fn facts(data: &Path) -> i64 {
    count(data, files::BRAIN, "SELECT count(*) FROM person_facts")
}

#[test]
fn a_no_is_kept_while_the_cache_is_locked() {
    let t = Store::new();
    let data = t.path();
    let held = sql(&data, files::CACHE);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    decline(&data).unwrap();
    assert_eq!(facts(&data), 1);
    held.execute_batch("ROLLBACK").unwrap();
    Sessions::open(&data, at(28), "1")
        .unwrap()
        .reconcile()
        .unwrap();
    assert_eq!(
        count(
            &data,
            files::CACHE,
            "SELECT count(*) FROM fence_declined_people"
        ),
        1
    );
}

/// The recorder gives up after a second, so a no is in `brain.db` long before the copy beside
/// the words stops being waited for.
#[test]
fn a_no_does_not_wait_out_a_locked_cache() {
    let t = Store::new();
    let data = t.path();
    let held = sql(&data, files::CACHE);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|scope| {
        let running = scope.spawn(|| decline(&data).unwrap());
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert_eq!(facts(&data), 1);
        assert!(running.is_finished());
        held.execute_batch("ROLLBACK").unwrap();
        running.join().unwrap();
    });
}

#[test]
fn a_no_is_kept_over_a_cache_that_cannot_be_read() {
    let t = Store::new();
    let data = t.path();
    drop(t.s);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::CACHE)));
    }
    fs::write(
        data.join(files::CACHE),
        "not a database, but long enough to be read as one",
    )
    .unwrap();
    decline(&data).unwrap();
    assert_eq!(facts(&data), 1);
}

/// Whether `run`, started while `brain.db`'s write lock is held elsewhere, leaves the mirror's
/// mark as it finds it until the lock is let go.
fn waits_for_the_truth(data: &Path, run: impl FnOnce(&mut Sessions) + Send) {
    let mut s = Sessions::open(data, at(28), "1").unwrap();
    let before = mirror_complete(data);
    let held = sql(data, files::BRAIN);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|scope| {
        let running = scope.spawn(move || run(&mut s));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(mirror_complete(data), before);
        held.execute_batch("ROLLBACK").unwrap();
        running.join().unwrap();
    });
}

/// Unmarking before the lock is had leaves a gap in which a reconcile marks the old truth.
#[test]
fn a_fence_change_waits_before_it_unmarks() {
    let t = Store::new();
    waits_for_the_truth(t.dir.path(), |s| s.set_paused(true).unwrap());
}

#[test]
fn a_reconcile_waits_for_a_fence_change() {
    let t = Store::new();
    let data = t.path();
    // Opened before the mark goes, so the open does not mark it again.
    let mut s = Sessions::open(&data, at(28), "1").unwrap();
    let held = sql(&data, files::BRAIN);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    sql(&data, files::CACHE)
        .execute(
            "DELETE FROM fence_meta WHERE key = 'fence_mirror_complete'",
            [],
        )
        .unwrap();
    std::thread::scope(|scope| {
        let running = scope.spawn(move || s.reconcile().unwrap());
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!mirror_complete(&data));
        held.execute_batch("ROLLBACK").unwrap();
        running.join().unwrap();
    });
}

/// Waiting on `brain.db` with `cache.db` held would deadlock against a fence change, which
/// holds them the other way about.
#[test]
fn a_take_waits_for_the_truth_before_it_locks_the_words() {
    let mut t = Store::new();
    let data = t.path();
    let held = sql(&data, files::BRAIN);
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|scope| {
        let running = scope.spawn(|| t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!running.is_finished());
        let cache = sql(&data, files::CACHE);
        cache
            .busy_timeout(std::time::Duration::from_millis(200))
            .unwrap();
        cache.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
        held.execute_batch("ROLLBACK").unwrap();
        running.join().unwrap();
    });
}

/// A kept file the scrub fails on stops nothing else: the live words and their log go, and the
/// mirror stays marked until the file can be done.
#[test]
fn a_kept_file_that_cannot_be_scrubbed_does_not_stop_a_delete() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "the qzvx7word shelf")]);
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let odd = archive.join("odd.db");
    Connection::open(&odd)
        .unwrap()
        .execute_batch("CREATE TABLE exchanges(x); CREATE TABLE records(x)")
        .unwrap();
    // Another reader keeps the log from being dropped on close.
    let _open = Sessions::open(t.dir.path(), at(28), "1").unwrap();
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert_eq!(gone.exchanges, 1);
    assert!(!t.holds("qzvx7word"), "the words are still on disk");
    assert!(!mirror_complete(t.dir.path()));
    t.s.skip(Path::new("/work/shed")).unwrap();
    fs::remove_file(&odd).unwrap();
    t.s.reconcile().unwrap();
    assert!(mirror_complete(t.dir.path()));
}

/// A delete an assistant asks for has no terminal to say it on, whether or not the scrub fails
/// on another file.
#[test]
fn a_delete_that_cannot_reach_a_kept_file_leaves_a_notice() {
    for another_fails in [false, true] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![ex("u1", "s1", 20, "the qzvx7word shelf")]);
        let archive = t.path().join(files::LEGACY_ARCHIVE);
        fs::create_dir(&archive).unwrap();
        fs::write(archive.join("odd.db"), "not a database ".repeat(400)).unwrap();
        if another_fails {
            Connection::open(archive.join("stray.db"))
                .unwrap()
                .execute_batch("CREATE TABLE exchanges(x); CREATE TABLE records(x)")
                .unwrap();
        }

        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();

        let told = count(
            t.dir.path(),
            files::BRAIN,
            "SELECT count(*) FROM meta WHERE key = 'notice.unscrubbed' AND instr(value, 'odd.db')",
        );
        assert_eq!(told, 1, "another fails: {another_fails}");
    }
}

/// Every delete looks over the kept files again, and one already named is not named twice.
#[test]
fn a_second_delete_does_not_name_the_same_kept_file_twice() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "the qzvx7word shelf")]);
    t.take("b.jsonl", vec![ex("u2", "s2", 21, "the kvmk9word shelf")]);
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    fs::write(archive.join("odd.db"), "not a database ".repeat(400)).unwrap();

    for session in ["s1", "s2"] {
        t.s.delete(&Which::Session(session.into()), &Default::default(), at(28))
            .unwrap();
    }

    let named = count(
        t.dir.path(),
        files::BRAIN,
        "SELECT (length(value) - length(replace(value, 'odd.db', ''))) / length('odd.db')
         FROM meta WHERE key = 'notice.unscrubbed'",
    );
    assert_eq!(named, 1);
}

/// A copy owed after a held search database is tried again while a kept file cannot be scrubbed.
#[test]
fn a_copy_owed_stays_owed_while_a_kept_file_cannot_be_scrubbed() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "the qzvx7word shelf")]);
    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    assert!(mirror_complete(t.dir.path()));
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let odd = archive.join("odd.db");
    Connection::open(&odd)
        .unwrap()
        .execute_batch("CREATE TABLE exchanges(x); CREATE TABLE records(x)")
        .unwrap();
    let owed = t.path().join(files::MIRROR_OWED);
    fs::write(&owed, "").unwrap();

    t.s.reconcile().unwrap();
    assert!(owed.exists(), "the kept file is still to be done");

    fs::remove_file(&odd).unwrap();
    t.s.reconcile().unwrap();
    assert!(!owed.exists());
}

/// A copy of a session held only in a store set aside goes with the session it copied, and is
/// not read again.
#[test]
fn a_delete_takes_a_fork_copy_set_aside_before() {
    let mut t = Store::new();
    t.take("fork.jsonl", vec![ex("u1", "s2", 20, "glaze shelf")]);
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    assert_eq!(
        count(&t.path(), ASIDE, "SELECT count(*) FROM session_exchanges"),
        0
    );
    t.s.set_switch(Switch::On).unwrap();
    assert_eq!(
        t.take("fork.jsonl", vec![ex("u1", "s2", 20, "glaze shelf")]),
        Taken::Read {
            stored: 0,
            refused: 1
        }
    );
}

/// The days of the one day `on`, in `folders`.
fn on_day(on: i8, folders: &[&str]) -> Which {
    Which::Days {
        from: day(on),
        to: day(on),
        folders: folders.iter().map(PathBuf::from).collect(),
    }
}

/// An exchange under another id that holds the record `record`, as a fork's copy does.
fn copy_of(record: &str, uuid: &str, session: &str) -> Exchange {
    Exchange {
        records: vec![record.into()],
        ..ex(uuid, session, 21, "glaze shelf copied")
    }
}

/// A store as the reset of an earlier release left it under `ASIDE`, its tables unprefixed.
fn reset_by_an_earlier_release(data: &Path, rows: &[(&str, &str, &str)]) {
    let conn = db::open(
        &data.join(ASIDE),
        LEGACY_SESSIONS_MIGRATIONS,
        Durability::Normal,
    )
    .unwrap();
    let said = at(20).as_millisecond();
    for (uuid, session, record) in rows {
        conn.execute(
            "INSERT INTO exchanges(uuid, session, cwd, at, until, agent, text)
             VALUES (?1, ?2, '/work/kiln', ?3, ?3, 0, 'the qzvx7word shelf')",
            rusqlite::params![uuid, session, said],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO records VALUES (?1, ?2, 1)",
            rusqlite::params![id, record],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO seen VALUES (?1, ?2)",
            rusqlite::params![id, session],
        )
        .unwrap();
    }
}

#[test]
fn a_delete_counts_a_store_an_earlier_release_set_aside() {
    for which in [Which::Session("s1".into()), on_day(20, &[])] {
        let mut t = Store::new();
        reset_by_an_earlier_release(t.dir.path(), &[("u1", "s1", "u1")]);
        let seen = t.s.preview(&which, &Default::default()).unwrap();
        assert_eq!((seen.exchanges, &*seen.sessions), (1, &["s1".into()][..]));
        let gone = t.s.delete(&which, &Default::default(), at(28)).unwrap();
        assert_eq!((gone.exchanges, &*gone.sessions), (1, &["s1".into()][..]));
        assert!(!t.holds("qzvx7word"), "{which:?}");
    }
}

/// The record ids a session's file gives name a copy in such a store too.
#[test]
fn a_delete_counts_a_copy_in_a_store_an_earlier_release_set_aside() {
    let t = Store::new();
    reset_by_an_earlier_release(t.dir.path(), &[("u9", "s2", "r1")]);
    let gone = ["r1".to_string()].into();
    let seen = t.s.preview(&Which::Session("s1".into()), &gone).unwrap();
    assert_eq!((seen.exchanges, &*seen.sessions), (1, &["s2".into()][..]));
}

#[test]
fn a_preview_names_a_held_store_set_aside_and_a_delete_by_days_refuses() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "glaze kiln")]);
    let held = sql(t.dir.path(), ASIDE);
    held.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT")
        .unwrap();

    let seen = t.s.preview(&on_day(20, &[]), &Default::default()).unwrap();
    assert_eq!((seen.exchanges, &*seen.unread), (1, &[ASIDE.into()][..]));
    let done = t.s.delete(&on_day(20, &[]), &Default::default(), at(28));

    let said = format!("{:#}", done.expect_err("deleted over a held store"));
    assert!(said.contains("nothing was deleted"), "{said}");
    assert!(said.contains("what was said in those days"), "{said}");
    assert_eq!(t.find("glaze").len(), 1);
}

/// A damaged store no retry mends is named, and the rest is deleted.
#[test]
fn a_delete_names_a_damaged_store_set_aside_and_takes_the_rest() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    fs::write(t.path().join(ASIDE), "not a database ".repeat(400)).unwrap();

    let seen = t.s.preview(&on_day(20, &[]), &Default::default()).unwrap();
    assert_eq!((seen.exchanges, &*seen.unread), (1, &[ASIDE.into()][..]));
    let gone =
        t.s.delete(&on_day(20, &[]), &Default::default(), at(28))
            .unwrap();

    assert_eq!((gone.exchanges, &*gone.unread), (1, &[ASIDE.into()][..]));
    assert!(t.find("glaze").is_empty());
}

/// A fork read since its session was set aside is counted by the records held there.
#[test]
fn a_delete_counts_a_fork_by_the_records_of_a_store_set_aside() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take("fork.jsonl", vec![copy_of("u1", "u9", "s2")]);
    let which = Which::Session("s1".into());

    let seen = t.s.preview(&which, &Default::default()).unwrap();
    assert_eq!(seen.sessions, ["s1", "s2"]);
    let gone = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert_eq!((gone.exchanges, &*gone.sessions), (2, &*seen.sessions));
}

/// And one set aside is counted by the records held live.
#[test]
fn a_delete_counts_a_fork_set_aside_by_the_records_held_live() {
    let mut t = Store::new();
    t.take("fork.jsonl", vec![copy_of("u1", "u9", "s2")]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);

    let seen =
        t.s.preview(&Which::Session("s1".into()), &Default::default())
            .unwrap();

    assert_eq!(
        (seen.exchanges, &*seen.sessions),
        (2, &["s1".into(), "s2".into()][..])
    );
}

/// A delete by days and folder learns the records of words only a store set aside holds, so a
/// copy met later in another folder is not read.
#[test]
fn a_delete_by_days_refuses_a_copy_of_words_only_set_aside() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();

    t.s.delete(&on_day(20, &["/work/kiln"]), &Default::default(), at(28))
        .unwrap();

    let elsewhere = Exchange {
        cwd: Some("/work/shed".into()),
        ..ex("u1", "s2", 21, "glaze shelf")
    };
    assert_eq!(
        t.take("fork.jsonl", vec![elsewhere]),
        Taken::Read {
            stored: 0,
            refused: 1
        }
    );
}

/// Leaves each of `indexes` of the database at `path` reading an empty tree, the rows as they
/// were.
fn stale(path: &Path, indexes: &[&str]) {
    let c = Connection::open(path).unwrap();
    for (n, index) in indexes.iter().enumerate() {
        c.execute_batch(&format!(
            "CREATE TABLE bare{n}(x); INSERT INTO bare{n} VALUES ('other');
             CREATE INDEX bare{n}_x ON bare{n}(x);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET rootpage =
                 (SELECT sum(rootpage) FROM sqlite_master WHERE name IN ('{index}', 'bare{n}_x'))
                 - rootpage
             WHERE name IN ('{index}', 'bare{n}_x');
             PRAGMA writable_schema = RESET;"
        ))
        .unwrap();
    }
}

/// An index of a store set aside that is out of step with its rows hides nothing from a count,
/// which also says whose traces and hook files a delete clears.
#[test]
fn a_delete_counts_past_a_stale_index_of_a_store_set_aside() {
    let mut t = Store::new();
    t.take("fork.jsonl", vec![ex("u1", "s2", 20, "glaze shelf")]);
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    stale(
        &aside,
        &[
            "sqlite_autoindex_session_seen_1",
            "session_seen_session",
            "sqlite_autoindex_session_records_1",
        ],
    );
    // Statistics that call the index of `seen` the smaller read, so SQLite takes it unless told
    // not to.
    Connection::open(&aside)
        .unwrap()
        .execute_batch(
            "ANALYZE sqlite_master;
             INSERT INTO sqlite_stat1 VALUES
                 ('session_seen', 'sqlite_autoindex_session_seen_1', '1000 2 1 sz=2'),
                 ('session_seen', NULL, '1000 sz=200');",
        )
        .unwrap();
    let both: Vec<String> = vec!["s1".into(), "s2".into()];

    for (session, records) in [("s1", None), ("s2", None), ("s9", Some("u1"))] {
        let gone = records.map(String::from).into_iter().collect();
        let seen = t.s.preview(&Which::Session(session.into()), &gone).unwrap();
        assert_eq!(
            (seen.exchanges, &seen.sessions),
            (1, &both),
            "{session} {records:?}"
        );
    }
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert_eq!((gone.exchanges, &gone.sessions), (1, &both));
}

/// A damaged store set aside, which stops no delete, does not hide a kept one that does.
#[test]
fn a_preview_names_a_held_kept_store_beside_a_damaged_one_set_aside() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    fs::write(t.path().join(ASIDE), "not a database ".repeat(400)).unwrap();
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let kept = archive.join(format!("{}.1", files::TRANSCRIPTS));
    let held = Connection::open(&kept).unwrap();
    held.execute_batch(
        "CREATE TABLE seen(exchange INTEGER, session TEXT);
         CREATE TABLE records(exchange INTEGER, record TEXT);
         PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT",
    )
    .unwrap();
    let which = Which::Session("s1".into());

    let seen = t.s.preview(&which, &Default::default()).unwrap();

    let kept = kept.display().to_string();
    assert!(
        seen.unread.len() == 2 && seen.unread.iter().any(|u| u.contains(&kept)),
        "{:?}",
        seen.unread
    );
    assert!(t.s.delete(&which, &Default::default(), at(28)).is_err());
}

/// A delete changes no file through a link, so it neither counts one nor says it took from it.
#[cfg(unix)]
#[test]
fn a_delete_names_a_linked_store_set_aside_and_takes_nothing_from_it() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "the qzvx7word shelf")]);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("moved.db");
    fs::rename(&aside, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &aside).unwrap();
    let which = Which::Session("s1".into());

    let seen = t.s.preview(&which, &Default::default()).unwrap();
    assert_eq!((seen.exchanges, &*seen.unread), (0, &[ASIDE.into()][..]));
    let gone = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert_eq!((gone.exchanges, &*gone.unread), (0, &[ASIDE.into()][..]));
    assert!(gone.sessions.is_empty(), "{:?}", gone.sessions);
    assert!(held_under(elsewhere.path(), "qzvx7word"));
}

#[test]
fn the_cut_set_aside_child() {
    if let Ok(data) = std::env::var("BRAIN_TEST_ASIDE_CRASH") {
        let data = Path::new(&data);
        let mut s = Sessions::open(data, at(28), "1").unwrap();
        s.set_aside(&data.join(ASIDE)).unwrap();
    }
}

/// The copy is committed before the words are taken, so a cut leaves them in at least one of
/// the two, and setting aside again finishes.
#[test]
fn a_set_aside_cut_after_the_copy_finishes_when_run_again() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["sessions::the_cut_set_aside_child", "--exact"])
        .env("BRAIN_TEST_ASIDE_CRASH", t.path())
        .env("BRAIN_TEST_ABORT_AT", "set-aside-copied")
        .status()
        .unwrap();
    assert!(!status.success(), "the child did not stop at the gate");
    let held = "SELECT count(*) FROM session_exchanges";
    assert_eq!(count(&t.path(), files::CACHE, held), 1);
    assert_eq!(count(&t.path(), ASIDE, held), 1);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    assert_eq!(count(&t.path(), files::CACHE, held), 0);
    assert_eq!(count(&t.path(), ASIDE, held), 1);
}

#[test]
fn a_decline_reaches_the_mirror() {
    let t = Store::new();
    let data = t.path();
    fs::write(data.join(files::BRAIN_MADE), "").unwrap();
    let held = store::Store::open(&data).unwrap();
    note_decline(
        &held,
        &[Name::new("Sam Potter").unwrap()],
        Scope::Record,
        Source::Told,
        "",
        at(28),
    )
    .unwrap();
    for table in [
        "fence_declined_people",
        "fence_declined_person_names",
        "fence_declined_person_facts",
    ] {
        assert_eq!(
            count(
                &data,
                files::CACHE,
                &format!("SELECT count(*) FROM {table}")
            ),
            1,
            "{table}"
        );
    }
    assert!(mirror_complete(&data));
}

#[test]
fn reset_keeps_what_was_deleted() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "glaze kiln")]);
    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();
    t.s.skip(Path::new("/work/shed")).unwrap();
    let aside = t.path().join("transcripts-set-aside-2026-11-28.db");
    t.s.set_aside(&aside).unwrap();
    assert_eq!(t.s.settings().unwrap().switch, Some(Switch::Off));
    assert_eq!(t.s.counts().unwrap().exchanges, 0);
    assert_eq!(t.s.skipped().unwrap(), [PathBuf::from("/work/shed")]);
    assert_eq!(t.s.deleted_sessions().unwrap(), ["s1".to_string()].into());
    assert_eq!(
        count(
            &t.path(),
            "transcripts-set-aside-2026-11-28.db",
            "SELECT count(*) FROM session_exchanges WHERE uuid = 'u2'"
        ),
        1
    );
    assert!(mirror_complete(&t.path()));
}

#[test]
fn a_project_is_named_as_claude_code_names_it() {
    // Folder names as Claude Code writes them.
    for (folder, name) in [
        (
            "/private/tmp/kiln-probe.Ab1Cd2",
            "-private-tmp-kiln-probe-Ab1Cd2",
        ),
        (
            "/private/tmp/glaze-tests/round-4/_mark/0a1b2c3d",
            "-private-tmp-glaze-tests-round-4--mark-0a1b2c3d",
        ),
        (
            "/Users/a/Downloads/Kiln Logs Jan 5 2024/r2",
            "-Users-a-Downloads-Kiln-Logs-Jan-5-2024-r2",
        ),
        ("/Users/a/.config/glaze", "-Users-a--config-glaze"),
        // A folder typed with a trailing separator names the same project.
        ("/work/kiln/", "-work-kiln"),
        // The root keeps its separator: Claude Code names its project `-`.
        ("/", "-"),
        // Claude Code counts UTF-16 units: a character outside them all is two dashes.
        ("/w/\u{1F600}kiln", "-w---kiln"),
    ] {
        assert_eq!(project_name(Path::new(folder)), name);
    }
}

#[test]
fn a_project_belongs_to_its_folder_and_what_is_below_it() {
    let f = Path::new("/work/kiln");
    assert!(project_under("-work-kiln", f));
    assert!(project_under("-work-kiln-glazes-2026", f));
    assert!(!project_under("-work-kil", f));
    assert!(!project_under("-work-kilns", f));
    assert!(!project_under("", f));
    assert!(!project_under("-work-kiln", Path::new("")));
    // The root leaves out every session, so every memory with it.
    assert!(project_under("-work-kiln", Path::new("/")));
}

#[test]
fn a_name_claude_code_cut_short_is_still_left_out() {
    // Past 200 characters it keeps the first 200 and adds a suffix of its own.
    let folder = format!("/work/{}", "k".repeat(250));
    let cut = format!("-work-{}-1a2b3c", "k".repeat(194));
    assert!(project_under(&cut, Path::new(&folder)));
    // The name brain works out for it is cut the same way, so the two match.
    let folder = Path::new(&folder);
    assert!(project_under(&project_name(folder), folder));
    assert!(!project_under("-work-kk-1a2b3c", folder));
}

#[test]
fn a_dashed_sibling_is_left_out_too() {
    // The name cannot tell `/` from `-`, and the wide reading is the safe one.
    assert!(project_under("-work-kiln-shed", Path::new("/work/kiln")));
}

/// A delete whose fence lands while a no is being copied beside the words, and dies before its
/// own copy, is still owed: the no does not mark it done.
#[test]
fn a_no_does_not_mark_complete_over_a_later_delete() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let data = t.path();
    crate::migrations::at_gate(
        "BRAIN_TEST_FENCED_COMMITTED_GATE",
        || decline(&data).unwrap(),
        || cut_delete(&data),
    );
    assert!(!mirror_complete(&data));
    let again = Sessions::open(&data, at(28), "1").unwrap();
    assert!(again.search("glaze", 10, None, None).unwrap().is_empty());
}

/// A fork's copy goes with a session tombstone alone, whichever of the two it is held under.
#[test]
fn a_session_fence_takes_an_exchange_seen_under_it() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.take("fork.jsonl", vec![ex("u1", "s2", 20, "glaze shelf")]);
    let data = t.path();
    sql(&data, files::BRAIN)
        .execute(
            "INSERT INTO session_tombstones(kind, value, made) VALUES ('session', 's1', 1)",
            [],
        )
        .unwrap();
    sql(&data, files::CACHE)
        .execute(
            "DELETE FROM fence_meta WHERE key = 'fence_mirror_complete'",
            [],
        )
        .unwrap();
    let again = Sessions::open(&data, at(28), "1").unwrap();
    assert!(again.search("glaze", 10, None, None).unwrap().is_empty());
}

/// Judges every passage below the floor, as a cross-encoder does a question about nothing said.
struct Unconvinced;

impl brain_index::rerank::Reranker for Unconvinced {
    fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        Ok(passages.iter().map(|_| Some(-1.0)).collect())
    }

    fn fingerprint(&self) -> &str {
        "unconvinced"
    }
}

fn said_in(uuid: &str, session: &str, on: i8, cwd: &str, text: &str) -> Exchange {
    Exchange {
        cwd: Some(cwd.into()),
        ..ex(uuid, session, on, text)
    }
}

fn judged_sessions(t: &Store, query: &str) -> Vec<String> {
    t.s.search(query, 10, Some(&Unconvinced), None)
        .unwrap()
        .into_iter()
        .map(|h| h.session)
        .collect()
}

/// A question that names the work a folder is named for asks about the sessions working there,
/// whatever was said in them.
#[test]
fn a_question_naming_a_sessions_folder_finds_the_sessions_working_there() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                20,
                "/work/deck-process",
                "nudge the margins\n\ndone",
            ),
            said_in(
                "u2",
                "s2",
                21,
                "/work/deck-process",
                "recolour the title slide\n\ndone",
            ),
            said_in(
                "u3",
                "s2",
                22,
                "/work/deck-process",
                "and the footer\n\ndone",
            ),
            said_in(
                "u4",
                "s3",
                22,
                "/work/elsewhere",
                "the deck process doc is long\n\nyes",
            ),
        ],
    );
    // Newest first, each session once; what was said elsewhere is under the floor.
    assert_eq!(
        judged_sessions(&t, "who is working on deck process right now"),
        ["s2", "s1"]
    );
}

/// Folder words are matched as the index matches words.
#[test]
fn a_folder_is_named_as_the_index_reads_words() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![said_in(
            "u1",
            "s1",
            20,
            "/work/cafe_roster",
            "swap the shifts\n\ndone",
        )],
    );
    assert_eq!(
        judged_sessions(&t, "who is on cafe rosters this week"),
        ["s1"]
    );
}

/// A folder named in one word is a common word, not the name of a piece of work; a question that
/// names only part of a folder's name does not name it.
#[test]
fn one_word_of_a_folders_name_keeps_the_floor() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in("u1", "s1", 20, "/work/kiln", "swap the shifts\n\ndone"),
            said_in(
                "u2",
                "s2",
                20,
                "/work/deck-process",
                "nudge the margins\n\ndone",
            ),
        ],
    );
    for query in [
        "who is working on the kiln right now",
        "who is working on the deck today",
    ] {
        assert_eq!(judged_sessions(&t, query), Vec::<String>::new(), "{query}");
    }
}

/// A repository's main checkout holds a `.git` folder where a worktree holds a `.git` file, and
/// every session there would match the repository's name.
#[test]
fn a_main_checkout_names_no_work() {
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("deck-process");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    let worktree = dir.path().join("deck-notes");
    fs::create_dir_all(&worktree).unwrap();
    fs::write(worktree.join(".git"), "gitdir: elsewhere").unwrap();
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                20,
                checkout.to_str().unwrap(),
                "nudge the margins\n\ndone",
            ),
            said_in(
                "u2",
                "s2",
                20,
                worktree.to_str().unwrap(),
                "swap the shifts\n\ndone",
            ),
        ],
    );
    assert_eq!(
        judged_sessions(&t, "who is working on deck process right now"),
        Vec::<String>::new()
    );
    assert_eq!(
        judged_sessions(&t, "who is working on deck notes right now"),
        ["s2"]
    );
}

/// The session asking is no answer to its own question.
#[test]
fn the_session_asking_is_not_found_by_its_folder() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![said_in(
            "u1",
            "s1",
            20,
            "/work/deck-process",
            "nudge the margins\n\ndone",
        )],
    );
    let hits =
        t.s.search(
            "who is working on deck process",
            10,
            Some(&Unconvinced),
            Some("s1"),
        )
        .unwrap();
    assert!(hits.is_empty(), "{hits:?}");
}

/// Scores by what a passage says: the answer above the floor, a near miss and the rest below it.
struct ByText;

impl brain_index::rerank::Reranker for ByText {
    fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        Ok(passages
            .iter()
            .map(|p| {
                Some(if p.contains("ledger") {
                    1.0
                } else if p.contains("slightly") {
                    -0.5
                } else {
                    -1.0
                })
            })
            .collect())
    }

    fn fingerprint(&self) -> &str {
        "by-text"
    }
}

/// Nothing scored: the judging leaves the word order, and a folder adds nothing to it.
struct Silent;

impl brain_index::rerank::Reranker for Silent {
    fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        Ok(passages.iter().map(|_| None).collect())
    }

    fn fingerprint(&self) -> &str {
        "silent"
    }
}

const WORKING: &str = "who is working on deck process right now";

#[test]
fn what_a_folder_keeps_follows_what_was_judged_and_runs_newest_first_whatever_it_scored() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                20,
                "/work/deck-process",
                "slightly off the margins\n\ndone",
            ),
            said_in(
                "u2",
                "s2",
                22,
                "/work/deck-process",
                "recolour the title slide\n\ndone",
            ),
            said_in(
                "u3",
                "s3",
                21,
                "/work/elsewhere",
                "the deck process ledger\n\nyes",
            ),
            said_in(
                "u4",
                "s4",
                21,
                "/work/deck-process",
                "the deck process ledger\n\nyes",
            ),
        ],
    );
    let found = |limit| -> Vec<String> {
        t.s.search(WORKING, limit, Some(&ByText), None)
            .unwrap()
            .into_iter()
            .map(|h| h.session)
            .collect()
    };
    // The judged answers first (s4 said it in the folder and is listed once, among them), then
    // the folder's other sessions, the newer first although the older scored higher.
    assert_eq!(found(10), ["s3", "s4", "s2", "s1"]);
    assert_eq!(found(3), ["s3", "s4", "s2"]);
}

#[test]
fn a_folder_adds_at_most_ten_sessions() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        (0..12)
            .map(|i| {
                said_in(
                    &format!("u{i}"),
                    &format!("s{i}"),
                    10 + i as i8,
                    "/work/deck-process",
                    "nudge the margins\n\ndone",
                )
            })
            .collect(),
    );
    let hits = t.s.search(WORKING, 20, Some(&Unconvinced), None).unwrap();
    assert_eq!(hits.len(), 10);
    assert_eq!(hits[0].session, "s11");
}

#[test]
fn a_cross_encoder_that_scored_nothing_leaves_the_word_order_with_no_folder_hits() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                20,
                "/work/deck-process",
                "nudge the margins\n\ndone",
            ),
            said_in(
                "u2",
                "s2",
                21,
                "/work/elsewhere",
                "the deck process doc\n\nyes",
            ),
        ],
    );
    let hits = t.s.search(WORKING, 10, Some(&Silent), None).unwrap();
    let sessions: Vec<&str> = hits.iter().map(|h| h.session.as_str()).collect();
    assert_eq!(sessions, ["s2"]);
}

/// A folder's session the cross-encoder puts above the floor is judged as any answer is, ahead of
/// what the folder alone keeps.
#[test]
fn a_folders_session_that_scores_above_the_floor_is_judged_not_merely_kept() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                22,
                "/work/deck-process",
                "nudge the margins\n\ndone",
            ),
            said_in(
                "u2",
                "s2",
                19,
                "/work/deck-process",
                "the quarterly ledger\n\nyes",
            ),
        ],
    );
    let hits = t.s.search(WORKING, 10, Some(&ByText), None).unwrap();
    let sessions: Vec<&str> = hits.iter().map(|h| h.session.as_str()).collect();
    assert_eq!(sessions, ["s2", "s1"]);
}

/// A folder's session that also shares a common word with the question is found by the words, and
/// under the floor: the folder still keeps it.
#[test]
fn a_folders_session_the_words_found_below_the_floor_is_still_kept_by_its_folder() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![said_in(
            "u1",
            "s1",
            20,
            "/work/deck-process",
            "working on the margins right now\n\ndone",
        )],
    );
    assert_eq!(judged_sessions(&t, WORKING), ["s1"]);
}

/// A session that worked in two named folders is listed once, by its newest exchange.
#[test]
fn a_session_in_two_named_folders_is_kept_by_its_newest_exchange() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in("u1", "s1", 20, "/work/deck-process", "older\n\ndone"),
            said_in("u4", "s1", 19, "/old/deck_process", "oldest\n\ndone"),
            said_in("u2", "s1", 22, "/old/deck_process", "newer\n\ndone"),
            said_in("u3", "s2", 21, "/work/deck-process", "between\n\ndone"),
        ],
    );
    let hits = t.s.search(WORKING, 10, Some(&Unconvinced), None).unwrap();
    let kept: Vec<(&str, &str)> = hits
        .iter()
        .map(|h| (h.session.as_str(), h.text.as_str()))
        .collect();
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].0, "s1");
    assert!(kept[0].1.contains("newer"));
    assert_eq!(kept[1].0, "s2");
}

/// A session whose words and whose folder both answer is listed once.
#[test]
fn a_session_the_words_and_its_folder_both_answer_is_listed_once() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![
            said_in(
                "u1",
                "s1",
                20,
                "/work/elsewhere",
                "the deck process ledger\n\nyes",
            ),
            said_in(
                "u2",
                "s1",
                22,
                "/work/deck-process",
                "the ledger again\n\nyes",
            ),
        ],
    );
    let hits = t.s.search(WORKING, 10, Some(&ByText), None).unwrap();
    let sessions: Vec<&str> = hits.iter().map(|h| h.session.as_str()).collect();
    assert_eq!(sessions, ["s1"]);
}

#[test]
fn with_floors_off_a_session_folder_is_under_another_by_components_as_it_always_was() {
    use brain_index::sessions::under_with;
    use std::path::Path;
    let under = |cwd, folder| under_with(false, cwd, Path::new(folder));
    assert!(under("/work/clients/acme", "/work/clients"));
    assert!(!under("/Work/Clients/acme", "/work/clients"));
    assert!(!under("/work/clients-old", "/work/clients"));
    assert!(!under("/a/../work/clients", "/work/clients"));
    assert!(!under("", "/work/clients"));
}

#[test]
fn with_floors_on_a_session_folder_is_under_a_floor_whatever_its_case() {
    use brain_index::sessions::under_with;
    use std::path::Path;
    let under = |cwd, folder| under_with(true, cwd, Path::new(folder));
    assert!(under("/Work/Clients/acme", "/work/clients"));
    assert!(!under("/work/clients-old", "/work/clients"));
    assert!(under("/a/../work/clients", "/work/clients"));
    assert!(!under("", "/work/clients"));
}

#[test]
fn the_session_folder_match_follows_the_gate() {
    // Whatever the gate says, a session in a folder is under it.
    assert!(brain_index::sessions::under(
        "/work/clients/acme",
        std::path::Path::new("/work/clients")
    ));
    assert_eq!(
        brain_index::sessions::under("/Work/Clients/acme", std::path::Path::new("/work/clients")),
        brain_note::floor::floors_enabled()
    );
}

/// A store kept from before a rebuild is only read to find the records a session's exchanges
/// held, so one another is writing still gives them up, and an index of it out of step with
/// its rows hides none.
#[test]
fn a_kept_store_being_written_still_gives_up_its_records() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let kept = archive.join(format!("{}.before-rebuild-1", files::TRANSCRIPTS));
    let c = Connection::open(&kept).unwrap();
    c.execute_batch(
        "CREATE TABLE seen(exchange INTEGER, session TEXT);
         CREATE TABLE records(exchange INTEGER, record TEXT);
         INSERT INTO seen VALUES (7, 's1');
         INSERT INTO records VALUES (7, 'r-kept');
         CREATE INDEX seen_by_session ON seen(session);
         CREATE TABLE bare(x); INSERT INTO bare VALUES ('other');
         CREATE INDEX bare_x ON bare(x);
         PRAGMA writable_schema = ON;
         UPDATE sqlite_master SET rootpage =
             (SELECT sum(rootpage) FROM sqlite_master WHERE name IN ('seen_by_session', 'bare_x'))
             - rootpage
         WHERE name IN ('seen_by_session', 'bare_x');",
    )
    .unwrap();
    drop(c);
    let writer = Connection::open(&kept).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
        .unwrap();

    drop(writer);
    assert_eq!(
        count(
            &t.path(),
            files::BRAIN,
            "SELECT count(*) FROM session_tombstones WHERE kind = 'record' AND value = 'r-kept'"
        ),
        1
    );
}

/// What a folder that cannot be listed holds is not known, so it is not taken for nothing.
#[cfg(unix)]
#[test]
fn a_delete_that_cannot_list_a_kept_folder_deletes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let shut = t.path().join(files::LEGACY_ARCHIVE).join("older");
    fs::create_dir_all(&shut).unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();

    let done =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28));
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();

    let said = format!(
        "{:#}",
        done.expect_err("deleted past a folder it could not list")
    );
    assert!(said.contains("nothing was deleted"), "{said}");
    assert!(said.contains(&shut.display().to_string()), "{said}");
    assert_eq!(t.find("glaze").len(), 1);
}

/// A delete learns a session's records from the kept stores too. One it cannot read may hold a
/// copy under another id, so nothing is deleted and nothing says it was.
#[test]
fn a_delete_that_cannot_read_a_kept_store_deletes_nothing() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let kept = archive.join(format!("{}.1", files::TRANSCRIPTS));
    let held = Connection::open(&kept).unwrap();
    held.execute_batch(
        "CREATE TABLE seen(exchange INTEGER, session TEXT);
         CREATE TABLE records(exchange INTEGER, record TEXT);
         PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT",
    )
    .unwrap();
    let which = Which::Session("s1".into());

    let seen = t.s.preview(&which, &Default::default()).unwrap();
    assert!(
        seen.unread.len() == 1 && seen.unread[0].contains(&kept.display().to_string()),
        "{:?}",
        seen.unread
    );
    let done = t.s.delete(&which, &Default::default(), at(28));

    let said = format!(
        "{:#}",
        done.expect_err("deleted over a store it could not read")
    );
    assert!(said.contains("nothing was deleted"), "{said}");
    // What to do about it, and about which file.
    let advice = "move it and any -wal, -shm or -journal beside it out of brain's data folder \
                  and keep them";
    assert!(said.contains(advice), "{said}");
    assert!(
        said.contains("may still hold what was said in this session"),
        "{said}"
    );
    assert!(said.contains("so may a copy only they tell of"), "{said}");
    assert!(!said.contains("remove it"), "{said}");
    assert!(said.contains(&kept.display().to_string()), "{said}");
    assert_eq!(t.find("glaze").len(), 1);
    drop(held);
    t.s.delete(&which, &Default::default(), at(28)).unwrap();
    assert!(t.find("glaze").is_empty());
}

/// A reader of an earlier state keeps the log, and with it the words just deleted. The log is
/// owed, and a later pass with nothing past the window empties it.
#[test]
fn a_log_a_reader_keeps_after_a_delete_is_emptied_by_a_later_prune() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
    );
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    let reader = sql(t.dir.path(), files::CACHE);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM session_exchanges")
        .unwrap();
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert!(gone.log_kept);
    assert!(t.holds("qzvx7word"));
    drop(reader);

    assert_eq!(t.s.prune(at(28)).unwrap(), 0);

    assert!(!t.holds("qzvx7word"));
}

/// Saying the log is owed needs the database's write lock, which another may hold.
#[test]
fn a_log_owed_that_cannot_be_said_in_the_database_is_still_owed() {
    let mut t = Store::new();
    t.take(
        "a.jsonl",
        vec![ex("u1", "s1", 20, "the qzvx7word is kept here")],
    );
    t.take("b.jsonl", vec![ex("u2", "s2", 20, "an unrelated line")]);
    sql(t.dir.path(), files::CACHE)
        .execute_batch(
            "CREATE TRIGGER no_owed BEFORE INSERT ON meta WHEN new.key = 'log_owed'
             BEGIN SELECT RAISE(ABORT, 'held'); END",
        )
        .unwrap();
    let reader = sql(t.dir.path(), files::CACHE);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM session_exchanges")
        .unwrap();
    let gone =
        t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28))
            .unwrap();
    assert!(gone.log_kept);
    drop(reader);

    t.s.prune(at(28)).unwrap();

    assert!(!t.holds("qzvx7word"));
}

/// What another call comes to owe while this one empties the log is still owed afterwards.
#[test]
fn a_log_owed_said_while_another_empties_it_stays_owed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owed.db");
    let c = Connection::open(&path).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = WAL; CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE t(x); INSERT INTO t VALUES (1)",
    )
    .unwrap();
    let gate = dir.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            let _gate = brain_platform::fs::gate_this_thread("BRAIN_TEST_EMPTIED_GATE", &gate);
            db::forget_wal(&Connection::open(&path).unwrap(), "main").unwrap()
        });
        while !waiting.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        // A reader keeps the log of what is removed now.
        let reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM t")
            .unwrap();
        c.execute("DELETE FROM t", []).unwrap();
        c.busy_timeout(Duration::from_millis(50)).unwrap();
        assert!(!db::forget_wal(&c, "main").unwrap());
        fs::remove_file(&waiting).unwrap();
        assert!(first.join().unwrap());
    });

    let owed: i64 = c
        .query_row(
            "SELECT count(*) FROM meta WHERE key = 'log_owed'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(owed, 1);
}

/// A connection that may not wait long for a lock does not wait long to empty a log either.
#[test]
fn emptying_a_log_waits_no_longer_than_its_connection_does() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owed.db");
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1)")
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM t")
        .unwrap();
    c.execute("DELETE FROM t", []).unwrap();
    c.busy_timeout(Duration::from_millis(50)).unwrap();

    let asked = std::time::Instant::now();
    assert!(!db::clear_log(&c).unwrap());

    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
}
