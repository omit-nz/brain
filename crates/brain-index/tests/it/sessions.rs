use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::people::{Name, Scope, Source, note_decline};
use brain_index::sessions::{
    BRAIN_SESSIONS_MIGRATIONS, CACHE_SESSIONS_MIGRATIONS, Exchange, Hit,
    LEGACY_SESSIONS_MIGRATIONS, Parsed, Sessions, Switch, Taken, Which, chats_given, project_name,
    project_under,
};
use brain_index::store;
use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use rusqlite::config::DbConfig;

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
    drop(
        db::open(
            &dir.path().join(files::CACHE),
            CACHE_SESSIONS_MIGRATIONS,
            Durability::Normal,
        )
        .unwrap(),
    );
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
            ..Parsed::default()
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
        ..Parsed::default()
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
    assert_eq!(t.s.drop_agents().unwrap().exchanges, 1);
    let left = t.find("glaze");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].title.as_deref(), Some("Glazes"));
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

/// `u1` of `s1` held only in a store set aside, beside `u3` of `s3` and `u4` of `s4` said in
/// another folder, and `u2` of `s1` in the live one.
fn split_between_stores() -> Store {
    let mut t = Store::new();
    let mut shed = ex("u4", "s4", 20, "shed shelf");
    shed.cwd = Some("/work/shed".into());
    let kept = vec![
        ex("u1", "s1", 20, "glaze shelf"),
        ex("u3", "s3", 22, "slip bucket"),
        shed,
    ];
    t.take("a.jsonl", kept);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
    t
}

fn delete_s1(s: &mut Sessions) -> anyhow::Result<()> {
    let which = Which::Session("s1".into());
    s.delete(&which, &Default::default(), at(28)).map(drop)
}

/// Every file under `dir` with its bytes, but for what SQLite makes to read one: a shared memory
/// file, and a log with nothing in it.
fn files_under(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_under(&path));
            continue;
        }
        let name = path.to_string_lossy().into_owned();
        // Windows refuses to read a shared memory file while SQLite holds it.
        if name.ends_with("-shm") {
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        if !(name.ends_with("-wal") && bytes.is_empty()) {
            found.insert(path, bytes);
        }
    }
    found
}

/// Records a delete did not name are read again.
fn assert_read_again(t: &mut Store, records: &[(&str, &str)]) {
    for (record, session) in records {
        let again = t.take("d.jsonl", vec![ex(record, session, 22, "slip bucket")]);
        let stored = Taken::Read {
            stored: 1,
            refused: 0,
        };
        assert_eq!(again, stored, "{record}");
    }
}

/// `record` read again under another session id is refused.
fn assert_refused_elsewhere(t: &mut Store, record: &str) {
    let again = t.take("b.jsonl", vec![ex(record, "s2", 20, "glaze shelf")]);
    let refused = Taken::Read {
        stored: 0,
        refused: 1,
    };
    assert_eq!(again, refused);
}

/// What a kept store holds of a session is not known while it cannot be read, so nothing is
/// taken and no file is touched, the copies a scrub would remove among them.
#[test]
fn a_delete_is_refused_while_a_kept_store_is_damaged() {
    // Each takes the store's bytes and where the page of its titles begins, which reading
    // records never reaches.
    type Damage = fn(&mut Vec<u8>, usize);
    let damages: [(&str, Damage); 4] = [
        ("not a database", |b, _| b.fill(b'x')),
        ("cut short", |b, _| b.truncate(b.len() / 2)),
        ("every page torn", |b, _| b[4096..].fill(0xff)),
        ("a page of titles torn", |b, at| b[at..at + 4096].fill(0xff)),
    ];
    for (damage, apply) in damages {
        let mut t = split_between_stores();
        let copies = t.path().join(files::BRAIN_COPIES);
        fs::create_dir_all(&copies).unwrap();
        fs::write(copies.join("brain.1.2026-11-20.db"), "junk").unwrap();
        fs::write(t.path().join("brain.db.v1"), "junk").unwrap();
        let aside = t.path().join(ASIDE);
        let page = "SELECT rootpage FROM sqlite_master WHERE name = 'session_titles'";
        let titles = (count(&t.path(), ASIDE, page) - 1) * 4096;
        let whole = fs::read(&aside).unwrap();
        let mut damaged = whole.clone();
        apply(&mut damaged, titles.try_into().unwrap());
        fs::write(&aside, damaged).unwrap();
        let before = files_under(&t.path());

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(damage));

        assert!(
            refused.contains("nothing was deleted"),
            "{damage}: {refused}"
        );
        assert!(refused.contains(ASIDE), "{damage}: {refused}");
        assert!(!refused.contains("scrubbing"), "{damage}: {refused}");
        assert!(files_under(&t.path()) == before, "{damage}: a file changed");
        assert!(t.s.deleted_sessions().unwrap().is_empty(), "{damage}");
        assert_eq!(t.texts("firing"), ["firing log"], "{damage}");

        fs::write(&aside, whole).unwrap();
        delete_s1(&mut t.s).expect(damage);
        assert!(t.find("firing").is_empty(), "{damage}");
        assert_refused_elsewhere(&mut t, "u1");
        assert_read_again(&mut t, &[("u3", "s3"), ("u4", "s4")]);
    }
}

/// A store as a release before `brain.db` wrote it, holding `u9` of `s1`.
fn old_store(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = db::open(path, LEGACY_SESSIONS_MIGRATIONS, Durability::Normal).unwrap();
    let said = at(20).as_millisecond();
    old.execute_batch(&format!(
        "INSERT INTO exchanges(id, uuid, session, cwd, at, until, agent, text)
         VALUES (1, 'u9', 's1', '/work/kiln', {said}, {said}, 0, 'ash glaze');
         INSERT INTO records(exchange, record, held) VALUES (1, 'u9', 1);
         INSERT INTO seen(exchange, session) VALUES (1, 's1');"
    ))
    .unwrap();
    drop(old);
    // The brain that wrote one removed its logs at the last close.
    for end in ["-wal", "-shm"] {
        let mut log = path.as_os_str().to_owned();
        log.push(end);
        fs::remove_file(log).unwrap();
    }
}

#[test]
fn a_delete_reads_every_kept_store_of_past_sessions() {
    for place in [
        "transcripts.db.unreadable-1795000000",
        "transcripts.db.upgrading",
        "legacy-pre-brain-db/transcripts.db.1",
        "legacy-pre-brain-db/older/transcripts.db.2",
    ] {
        let mut t = Store::new();
        t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
        let kept = t.path().join(place);
        old_store(&kept);
        let whole = fs::read(&kept).unwrap();
        fs::write(&kept, "junk").unwrap();

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(place));
        let name = kept.file_name().unwrap().to_str().unwrap();
        assert!(refused.contains(name), "{place}: {refused}");
        assert_eq!(t.texts("firing"), ["firing log"], "{place}");

        fs::write(&kept, whole).unwrap();
        delete_s1(&mut t.s).expect(place);
        assert_refused_elsewhere(&mut t, "u9");
    }
}

/// A store whose writer was stopped holds its last words in its log: they are read from there,
/// and a refusal leaves both files as they were.
#[test]
fn a_delete_reads_a_kept_stores_log_and_leaves_it() {
    let mut t = Store::new();
    let kept = t.path().join(ASIDE);
    drop(db::open(&kept, CACHE_SESSIONS_MIGRATIONS, Durability::Full).unwrap());
    let writer = Connection::open(&kept).unwrap();
    writer
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    let said = at(20).as_millisecond();
    writer
        .execute_batch(&format!(
            "INSERT INTO session_exchanges
                 (id, uuid, session, at, until, agent, typed, text)
             VALUES (1, 'u9', 's1', {said}, {said}, 0, 0, 'ash glaze');
             INSERT INTO session_records(exchange, record, held) VALUES (1, 'u9', 1);
             INSERT INTO session_seen(exchange, session) VALUES (1, 's1');"
        ))
        .unwrap();
    drop(writer);
    let torn = t
        .path()
        .join(files::LEGACY_ARCHIVE)
        .join("transcripts.db.1");
    fs::create_dir_all(torn.parent().unwrap()).unwrap();
    fs::write(&torn, "junk").unwrap();
    let before = files_under(&t.path());
    let log = t.path().join(format!("{ASIDE}-wal"));
    assert!(before.contains_key(&log), "the log holds nothing");

    delete_s1(&mut t.s).unwrap_err();

    assert!(files_under(&t.path()) == before, "a file changed");
    fs::remove_file(&torn).unwrap();
    delete_s1(&mut t.s).unwrap();
    assert_refused_elsewhere(&mut t, "u9");
}

/// A store that goes between the look at it and its open has nothing left to take.
#[test]
fn a_kept_store_gone_before_it_is_opened_does_not_hold_up_a_delete() {
    let mut t = split_between_stores();
    let aside = t.path().join(ASIDE);
    let gate = t.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    std::thread::scope(|scope| {
        let deleting = scope.spawn(|| {
            let var = "BRAIN_TEST_OPEN_EXISTING_GATE";
            let _gated = brain_platform::fs::gate_this_thread(var, &gate);
            delete_s1(&mut t.s)
        });
        while !waiting.exists() {
            assert!(!deleting.is_finished(), "the delete never reached its gate");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        fs::remove_file(&aside).unwrap();
        fs::remove_file(&waiting).unwrap();
        deleting.join().unwrap().unwrap();
    });
}

/// A delete of a folder's days refuses the records it names, wherever they are read from later.
#[test]
fn a_delete_of_a_folders_days_refuses_the_records_a_kept_store_holds() {
    let mut t = split_between_stores();
    let which = Which::Days {
        from: day(20),
        to: day(20),
        folders: vec![PathBuf::from("/work/kiln")],
    };
    let aside = t.path().join(ASIDE);
    let whole = fs::read(&aside).unwrap();
    fs::write(&aside, "junk").unwrap();
    let refused = t.s.delete(&which, &Default::default(), at(28)).unwrap_err();
    assert!(format!("{refused:#}").contains(ASIDE), "{refused:#}");

    fs::write(&aside, whole).unwrap();
    t.s.delete(&which, &Default::default(), at(28)).unwrap();
    let mut moved = ex("u1", "s2", 20, "glaze shelf");
    moved.cwd = Some("/work/shed".into());
    let refused = Taken::Read {
        stored: 0,
        refused: 1,
    };
    assert_eq!(t.take("b.jsonl", vec![moved]), refused);
    // Said on another day, and said in another folder.
    assert_read_again(&mut t, &[("u3", "s3"), ("u4", "s4")]);
}

#[test]
fn a_store_that_holds_no_session_record_does_not_hold_up_a_delete() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let data = t.path();
    let archive = data.join(files::LEGACY_ARCHIVE);
    let copies = data.join(files::BRAIN_COPIES);
    for folder in [&archive, &copies] {
        fs::create_dir_all(folder).unwrap();
    }
    let unreadable = [
        copies.join("brain.1.2026-11-20.db"),
        data.join("brain.db.v1"),
        data.join("brain.db.building"),
        data.join("brain.db.unreadable-1795000000"),
        data.join("verdicts.db.unreadable-1795000000"),
        data.join("hours.db.unreadable-1795000000"),
        data.join("activity.db.unreadable-1795000000"),
        data.join("store.db.unreadable-1795000000"),
        archive.join("store.db.1"),
        archive.join("hours.db.1"),
        archive.join("activity.db.1"),
        archive.join("verdicts.db.1"),
        archive.join("index-2.db.1"),
        archive.join(".DS_Store"),
    ];
    for path in unreadable {
        fs::write(path, "junk").unwrap();
    }
    // A store with no table of words holds none.
    let wordless = Connection::open(data.join("transcripts-set-aside-17.db")).unwrap();
    wordless
        .execute_batch("CREATE TABLE session_records(x); CREATE TABLE session_seen(x);")
        .unwrap();
    drop(wordless);

    delete_s1(&mut t.s).unwrap();

    assert!(t.find("glaze").is_empty());
}

#[test]
fn a_delete_is_refused_while_a_kept_store_holds_words_and_not_what_names_them() {
    for lost in ["session_records", "session_seen", "session_titles"] {
        let mut t = split_between_stores();
        let aside = Connection::open(t.path().join(ASIDE)).unwrap();
        aside.execute_batch(&format!("DROP TABLE {lost};")).unwrap();
        drop(aside);

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(lost));

        assert!(refused.contains(ASIDE), "{lost}: {refused}");
        assert_eq!(t.texts("firing"), ["firing log"], "{lost}");
    }
}

/// A store that can be read and not written would keep the words a delete says it took, and the
/// check leaves no file behind that would stop a later scrub.
#[test]
fn a_delete_is_refused_while_a_kept_store_is_write_protected() {
    let mut t = split_between_stores();
    let aside = t.path().join(ASIDE);
    let allow = |readonly| {
        let mut permissions = fs::metadata(&aside).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(&aside, permissions).unwrap();
    };
    // A writer leaves its logs, the log emptied. Without them, one SQLite makes is seen.
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(t.path().join(format!("{ASIDE}{end}")));
    }
    allow(true);
    if fs::OpenOptions::new().write(true).open(&aside).is_ok() {
        println!("skipped: run as root, so no file is write protected");
        allow(false);
        return;
    }
    let before = files_under(&t.path());

    let refused = delete_s1(&mut t.s);
    let unchanged = files_under(&t.path()) == before;
    let made = t.path().join(format!("{ASIDE}-shm")).exists();
    allow(false);
    let refused = format!("{:#}", refused.unwrap_err());

    assert!(refused.contains("cannot be written"), "{refused}");
    assert!(
        refused.contains("Make it readable and writable"),
        "{refused}"
    );
    assert!(unchanged && !made, "a file changed");
    delete_s1(&mut t.s).unwrap();
    let held = "SELECT count(*) FROM session_exchanges WHERE uuid = 'u1'";
    assert_eq!(count(&t.path(), ASIDE, held), 0);
    assert_refused_elsewhere(&mut t, "u1");
}

/// An index that no longer matches its table passes a quick check and gives short answers.
#[test]
fn a_delete_is_refused_while_a_kept_stores_index_does_not_match() {
    let mut t = split_between_stores();
    let aside = Connection::open(t.path().join(ASIDE)).unwrap();
    aside
        .execute_batch(
            "CREATE INDEX skew ON session_records(record);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = 'CREATE INDEX skew ON session_records(exchange)'
             WHERE name = 'skew';",
        )
        .unwrap();
    drop(aside);

    let refused = format!("{:#}", delete_s1(&mut t.s).unwrap_err());

    assert!(refused.contains("it is damaged"), "{refused}");
    assert!(refused.contains("Remove that file"), "{refused}");
    assert_eq!(t.texts("firing"), ["firing log"]);
}

#[cfg(unix)]
#[test]
fn an_unlistable_folder_of_record_copies_does_not_hold_up_a_delete() {
    use std::os::unix::fs::PermissionsExt;
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    let copies = t.path().join(files::BRAIN_COPIES);
    fs::create_dir_all(&copies).unwrap();
    fs::set_permissions(&copies, fs::Permissions::from_mode(0o000)).unwrap();

    let deleted = delete_s1(&mut t.s);

    fs::set_permissions(&copies, fs::Permissions::from_mode(0o700)).unwrap();
    deleted.unwrap();
    assert!(t.find("glaze").is_empty());
}

#[cfg(unix)]
#[test]
fn a_delete_is_refused_while_a_folder_of_kept_stores_cannot_be_listed() {
    use std::os::unix::fs::PermissionsExt;
    let chmod = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let older = "legacy-pre-brain-db/older";
    // The folder shut, the mode it is given and what is said of it.
    for (folder, mode, named) in [
        (files::LEGACY_ARCHIVE, 0o000, files::LEGACY_ARCHIVE),
        (older, 0o000, older),
        // Its names can be listed, and nothing under them looked at.
        (files::LEGACY_ARCHIVE, 0o600, older),
        ("", 0o300, "listing"),
    ] {
        let mut t = Store::new();
        t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
        old_store(&t.path().join(older).join("transcripts.db.1"));
        let shut = t.path().join(folder);
        chmod(&shut, mode);
        if fs::read_dir(&shut).is_ok() && fs::metadata(shut.join(".")).is_ok() {
            println!("skipped: run as root, so no folder is unlistable");
            chmod(&shut, 0o700);
            return;
        }

        let refused = delete_s1(&mut t.s);
        chmod(&shut, 0o700);
        let refused = format!("{:#}", refused.expect_err(named));

        assert!(refused.contains("nothing was deleted"), "{refused}");
        assert!(refused.contains(named), "{named} {mode:o}: {refused}");
        assert!(t.s.deleted_sessions().unwrap().is_empty());
        delete_s1(&mut t.s).unwrap();
        assert_refused_elsewhere(&mut t, "u9");
    }
}

/// A kept store in a folder that takes no new file passes every read, and the scrub cannot make
/// its journal there.
#[cfg(unix)]
#[test]
fn a_delete_is_not_reported_done_while_a_kept_store_cannot_be_scrubbed() {
    use std::os::unix::fs::PermissionsExt;
    let chmod = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let mut t = Store::new();
    t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
    let place = "legacy-pre-brain-db/transcripts.db.1";
    let kept = t.path().join(place);
    old_store(&kept);
    // As `VACUUM INTO` leaves a copy.
    Connection::open(&kept)
        .unwrap()
        .query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))
        .unwrap();
    let folder = kept.parent().unwrap();
    chmod(folder, 0o500);
    if fs::write(folder.join("probe"), "").is_ok() {
        println!("skipped: run as root, so every folder takes a new file");
        chmod(folder, 0o700);
        return;
    }

    let which = Which::Session("s1".into());
    let deleted = t.s.delete(&which, &Default::default(), at(28));
    chmod(folder, 0o700);

    let why = deleted.unwrap().unscrubbed.expect("reported as done");
    assert!(why.contains(place), "{why}");
    let held = "SELECT count(*) FROM exchanges";
    assert_eq!(count(&t.path(), place, held), 1);
    // The next pass.
    t.s.reconcile().unwrap();
    assert_eq!(count(&t.path(), place, held), 0);
}

/// A folder the scrub cannot list may hold a store, so the pass is not complete and is tried again.
#[cfg(unix)]
#[test]
fn a_scrub_that_cannot_list_a_folder_is_not_complete() {
    let mut t = Store::new();
    let place = "legacy-pre-brain-db/older/transcripts.db.1";
    old_store(&t.path().join(place));
    let older = t.path().join("legacy-pre-brain-db/older");
    let _shut = Shut::new(&older, 0o000);
    if fs::read_dir(&older).is_ok() {
        println!("skipped: run as root, so no folder is unlistable");
        return;
    }

    let removed = t.s.skip(Path::new("/work/kiln")).unwrap();

    let why = removed.unscrubbed.expect("reported as done");
    assert!(why.contains("older"), "{why}");
    assert!(why.contains("make it readable"), "{why}");
    assert!(!mirror_complete(&t.path()), "marked complete");
    drop(_shut);
    t.s.reconcile().unwrap();
    assert_eq!(count(&t.path(), place, "SELECT count(*) FROM exchanges"), 0);
    assert!(mirror_complete(&t.path()));
}

/// The copies of `brain.db` hold other records, whose scrub cannot be done without them.
#[cfg(unix)]
#[test]
fn a_scrub_of_every_copy_says_it_could_not_list_the_copies() {
    let t = Store::new();
    let copies = t.path().join(files::BRAIN_COPIES);
    fs::create_dir_all(&copies).unwrap();
    let _shut = Shut::new(&copies, 0o000);
    if fs::read_dir(&copies).is_ok() {
        println!("skipped: run as root, so no folder is unlistable");
        return;
    }

    let why = brain_index::scrub::in_every_target(&t.path(), &[], |_| Ok(0))
        .expect_err("reported as done");

    assert!(why.to_string().contains(files::BRAIN_COPIES), "{why}");
}

/// No link is followed, so a kept store behind one is neither read nor scrubbed.
#[cfg(unix)]
#[test]
fn a_delete_is_refused_while_a_kept_store_is_behind_a_link() {
    for linked in [
        ASIDE,
        "legacy-pre-brain-db/transcripts.db.1",
        "legacy-pre-brain-db/older",
        "legacy-pre-brain-db",
    ] {
        let mut t = Store::new();
        t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
        let path = t.path().join(linked);
        let outside = tempfile::tempdir().unwrap();
        let moved = outside.path().join("moved");
        if linked.ends_with(".db") || linked.ends_with(".1") {
            old_store(&moved);
        } else {
            old_store(&moved.join("transcripts.db.2"));
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&moved, &path).unwrap();

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(linked));

        assert!(refused.contains("nothing was deleted"), "{refused}");
        assert!(
            refused.contains(&format!("{linked} is a link")),
            "{refused}"
        );
        assert!(t.s.deleted_sessions().unwrap().is_empty(), "{linked}");
        // The scrub after another change passes it over too, and says so.
        let removed = t.s.skip(Path::new("/work/shed")).unwrap();
        let why = removed.unscrubbed.expect(linked);
        assert!(why.contains(&format!("{linked} is a link")), "{why}");

        fs::remove_file(&path).unwrap();
        fs::rename(&moved, &path).unwrap();
        delete_s1(&mut t.s).expect(linked);
        assert_refused_elsewhere(&mut t, "u9");
    }
}

/// A record any copy of a deleted exchange holds is refused, however far the copies reach.
#[test]
fn a_delete_refuses_every_record_a_kept_copy_shares() {
    let copy = |uuid: &str, session: &str, records: [&str; 2]| {
        let mut e = ex(uuid, session, 20, "glaze shelf");
        e.records = records.map(String::from).to_vec();
        e
    };
    // Named by the session's file, or by a match in the live store.
    for live in [false, true] {
        let mut t = Store::new();
        t.take("fork.jsonl", vec![copy("u1", "s2", ["u1", "a2"])]);
        t.s.set_aside(&t.path().join(ASIDE)).unwrap();
        t.s.set_switch(Switch::On).unwrap();
        // The live store, read first, holds a copy of the copy.
        t.take("other.jsonl", vec![copy("a2", "s3", ["a2", "a3"])]);
        let mut gone = BTreeSet::new();
        if live {
            t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
        } else {
            gone.insert("u1".to_string());
        }

        let which = Which::Session("s1".into());
        t.s.delete(&which, &gone, at(28)).unwrap();

        for record in ["a2", "a3"] {
            let again = t.take("b.jsonl", vec![ex(record, "s4", 20, "glaze shelf")]);
            let refused = Taken::Read {
                stored: 0,
                refused: 1,
            };
            assert_eq!(again, refused, "{record}, live {live}");
        }
    }
}

/// What only a kept store holds is counted, by the preview as by the delete, and an exchange
/// held twice once.
#[test]
fn a_preview_and_a_delete_count_what_kept_stores_hold() {
    let mut t = Store::new();
    let both = ex("u1", "s1", 20, "glaze shelf");
    let kept = ex("u5", "s1", 20, "slip bucket");
    t.take("a.jsonl", vec![both.clone(), kept]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    // `u1` in both, as a set aside cut short leaves it.
    t.take("c.jsonl", vec![both, ex("u2", "s1", 21, "firing log")]);
    let which = Which::Session("s1".into());

    let preview = t.s.preview(&which, &Default::default()).unwrap();

    assert_eq!(preview.exchanges, 3);
    assert_eq!(preview.sessions, ["s1"]);
    assert_eq!(preview.by_folder, [("/work/kiln".to_string(), 3)].into());
    let deleted = t.s.delete(&which, &Default::default(), at(28)).unwrap();
    assert_eq!(deleted.exchanges, 3);
    assert_eq!(deleted.sessions, ["s1"]);
    // Gone from both, so nothing is left to count.
    let after = t.s.preview(&which, &Default::default()).unwrap();
    assert_eq!(after.exchanges, 0);
    // A preview says what the delete would do, which is refuse.
    fs::write(t.path().join(ASIDE), "junk").unwrap();
    let refused = t.s.preview(&which, &Default::default()).unwrap_err();
    assert!(format!("{refused:#}").contains(ASIDE), "{refused:#}");
}

/// Holds a read of the store the variable names open, as another program would, until killed.
#[test]
fn the_held_reader_child() {
    if let Ok(store) = std::env::var("BRAIN_TEST_HELD_READER") {
        let reader = Connection::open(&store).unwrap();
        reader.execute_batch("BEGIN").unwrap();
        let held = "SELECT count(*) FROM session_exchanges";
        let _: i64 = reader.query_row(held, [], |r| r.get(0)).unwrap();
        fs::write(format!("{store}.held"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(300));
    }
}

/// Another process reading a store, since this one closing the file would drop its own locks.
struct Reader(std::process::Child);

impl Reader {
    fn holding(store: &Path) -> Reader {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["sessions::the_held_reader_child", "--exact"])
            .env("BRAIN_TEST_HELD_READER", store)
            .spawn()
            .unwrap();
        let mut reader = Reader(child);
        let held = format!("{}.held", store.display());
        while !Path::new(&held).exists() {
            assert_eq!(reader.0.try_wait().unwrap(), None, "the reader stopped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        reader
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A reader holding an older view of a store keeps its log from being written back, and the
/// words stay in the file.
#[test]
fn a_delete_is_not_reported_done_while_a_reader_keeps_a_kept_stores_log() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "celadon shelf")]);
    let aside = t.path().join(ASIDE);
    t.s.set_aside(&aside).unwrap();
    let reader = Reader::holding(&aside);

    let which = Which::Session("s1".into());
    let deleted = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert!(t.holds("celadon"), "the reader held nothing");
    let why = deleted.unscrubbed.expect("reported as done");
    assert!(why.contains(ASIDE), "{why}");
    assert!(why.contains("another program is reading it"), "{why}");
    // The rows are gone, so the next pass changes none, and the log is still to be written back.
    let again = t.s.reconcile().unwrap();
    assert!(again.unscrubbed.is_some(), "the retry reported done");

    drop(reader);
    assert_eq!(t.s.reconcile().unwrap().unscrubbed, None);
    assert!(!t.holds("celadon"));
}

/// A record brain keeps for something else never holds a session's words, so a delete does not
/// wait on it. Any other file that cannot be opened may hold them.
#[cfg(unix)]
#[test]
fn a_delete_waits_only_on_files_that_may_hold_sessions() {
    for (place, may_hold) in [
        ("legacy-pre-brain-db/hours.db.1", false),
        ("legacy-pre-brain-db/store-copies/1.2026-11-20.db", false),
        ("brain-copies/brain.1.2026-11-20.db", false),
        ("store.db.upgrading", false),
        ("legacy-pre-brain-db/notes.txt", true),
        ("legacy-pre-brain-db/old-sessions.db", true),
    ] {
        let mut t = Store::new();
        t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
        let path = t.path().join(place);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x").unwrap();
        let spoiled = t.path().join("brain.db.v1");
        fs::write(&spoiled, "junk").unwrap();
        let _shut = Shut::new(&path, 0o000);
        if fs::read(&path).is_ok() {
            println!("skipped: run as root, so every file opens");
            return;
        }

        let deleted =
            t.s.delete(&Which::Session("s1".into()), &Default::default(), at(28));

        assert!(
            spoiled.exists(),
            "a delete of a session cleared a copy of another record"
        );
        assert_eq!(deleted.is_err(), may_hold, "{place}: {deleted:?}");
        match deleted {
            Ok(deleted) => assert_eq!(deleted.unscrubbed, None, "{place}"),
            Err(why) => {
                let why = format!("{why:#}");
                assert!(why.contains("nothing was deleted"), "{why}");
                assert!(why.contains(place), "{why}");
                assert!(why.contains("readable and writable"), "{why}");
                assert!(t.s.deleted_sessions().unwrap().is_empty(), "{place}");
            }
        }
    }
}

/// A kept store SQLite cannot read keeps its words, so the pass is not complete. A file that is
/// no database and is not named for past sessions is no store.
#[test]
fn a_scrub_is_not_complete_while_a_kept_store_is_damaged() {
    for (place, torn_after_header, store) in [
        ("legacy-pre-brain-db/old-sessions.db", true, true),
        ("legacy-pre-brain-db/transcripts.db.1", false, true),
        ("legacy-pre-brain-db/.DS_Store", false, false),
    ] {
        let mut t = Store::new();
        let path = t.path().join(place);
        old_store(&path);
        let mut bytes = fs::read(&path).unwrap();
        match torn_after_header {
            true => bytes[100..].fill(0xff),
            false => bytes.fill(b'x'),
        }
        fs::write(&path, bytes).unwrap();

        let removed = t.s.skip(Path::new("/work/kiln")).unwrap();

        let why = removed.unscrubbed;
        assert_eq!(why.is_some(), store, "{place}: {why:?}");
        if let Some(why) = why {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(why.contains(name), "{why}");
            assert!(why.contains("Remove that file"), "{why}");
            assert!(!mirror_complete(&t.path()), "{place}: marked complete");
            fs::remove_file(&path).unwrap();
            assert_eq!(t.s.reconcile().unwrap().unscrubbed, None, "{place}");
        }
        assert!(mirror_complete(&t.path()), "{place}");
    }
}

/// The scrub takes a row out of the word index too: a store whose index cannot take that is
/// refused before anything is taken.
#[test]
fn a_delete_is_refused_while_a_kept_stores_word_index_cannot_take_a_delete() {
    for (damage, sql_of) in [
        ("missing", "DROP TABLE session_exchanges_fts"),
        (
            "torn",
            "UPDATE session_exchanges_fts_data SET block = zeroblob(length(block)) WHERE id > 10",
        ),
    ] {
        let mut t = split_between_stores();
        sql(&t.path(), ASIDE).execute_batch(sql_of).unwrap();

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(damage));

        assert!(refused.contains("nothing was deleted"), "{refused}");
        assert!(refused.contains("Remove that file"), "{damage}: {refused}");
        assert!(t.s.deleted_sessions().unwrap().is_empty(), "{damage}");
        assert_eq!(t.texts("firing"), ["firing log"], "{damage}");
    }
}

/// A journal a cut write left is played back before the store is read, which a connection that
/// may not write cannot do.
#[test]
fn a_delete_reads_a_kept_store_a_cut_write_left_a_journal_beside() {
    let mut t = Store::new();
    let place = "legacy-pre-brain-db/transcripts.db.1";
    let kept = t.path().join(place);
    let journal = t.path().join(format!("{place}-journal"));
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let source = outside.path().join("store.db");
    old_store(&source);
    let writer = Connection::open(&source).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 1; BEGIN;
             WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO exchanges(id, uuid, session, at, until, agent, text)
             SELECT i, 'w' || i, 's9', 0, 0, 0, hex(zeroblob(200)) FROM n;",
        )
        .unwrap();
    // Copied mid write: what a stopped process leaves, and no lock on it.
    fs::copy(&source, &kept).unwrap();
    fs::copy(outside.path().join("store.db-journal"), &journal).unwrap();
    writer.execute_batch("ROLLBACK").unwrap();

    delete_s1(&mut t.s).unwrap();

    assert_eq!(count(&t.path(), place, "SELECT count(*) FROM exchanges"), 0);
    assert_refused_elsewhere(&mut t, "u9");
}

/// The scrub writes a journal: one left beside a store that cannot be written stops it.
#[test]
fn a_delete_is_refused_while_a_kept_stores_journal_is_write_protected() {
    let mut t = Store::new();
    t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
    let place = "legacy-pre-brain-db/transcripts.db.1";
    old_store(&t.path().join(place));
    let journal = t.path().join(format!("{place}-journal"));
    fs::write(&journal, "").unwrap();
    let allow = |readonly| {
        let mut permissions = fs::metadata(&journal).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(&journal, permissions).unwrap();
    };
    allow(true);
    if fs::OpenOptions::new().write(true).open(&journal).is_ok() {
        println!("skipped: run as root, so no file is write protected");
        allow(false);
        return;
    }

    let refused = delete_s1(&mut t.s);
    allow(false);
    let refused = format!("{:#}", refused.expect_err("deleted past the journal"));

    assert!(refused.contains("cannot be written"), "{refused}");
    assert_eq!(t.texts("firing"), ["firing log"]);
}

/// SQLite follows a link at a log's name as at the store's, and brain follows none.
#[cfg(unix)]
#[test]
fn a_delete_is_refused_while_a_kept_stores_log_is_a_link() {
    for end in ["-wal", "-shm", "-journal"] {
        let mut t = Store::new();
        t.take("c.jsonl", vec![ex("u2", "s1", 21, "firing log")]);
        let place = "legacy-pre-brain-db/transcripts.db.1";
        old_store(&t.path().join(place));
        let outside = tempfile::tempdir().unwrap();
        let elsewhere = outside.path().join("log");
        fs::write(&elsewhere, "").unwrap();
        let link = t.path().join(format!("{place}{end}"));
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(end));

        assert!(refused.contains(&format!("{end} is a link")), "{refused}");
        assert!(t.s.deleted_sessions().unwrap().is_empty(), "{end}");
        let removed = t.s.skip(Path::new("/work/shed")).unwrap();
        assert!(removed.unscrubbed.is_some(), "{end}: the scrub followed it");
        assert_eq!(fs::read(&elsewhere).unwrap(), b"", "{end}");
    }
}

/// A live copy of what only a kept store holds goes with it, so it is counted and named.
#[test]
fn a_delete_counts_a_live_fork_of_what_only_a_kept_store_holds() {
    let mut t = Store::new();
    t.take("a.jsonl", vec![ex("u1", "s1", 20, "glaze shelf")]);
    t.s.set_aside(&t.path().join(ASIDE)).unwrap();
    t.s.set_switch(Switch::On).unwrap();
    let mut fork = ex("f1", "s2", 21, "glaze shelf again");
    fork.records = vec!["f1".into(), "u1".into()];
    t.take("fork.jsonl", vec![fork]);
    let which = Which::Session("s1".into());

    let deleted = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert_eq!(deleted.exchanges, 2);
    assert_eq!(deleted.sessions, ["s1", "s2"]);
}

/// The scrub goes by an exchange's own session too, so the delete names it by that.
#[test]
fn a_delete_names_a_kept_exchange_by_its_own_session() {
    let mut t = split_between_stores();
    sql(&t.path(), ASIDE)
        .execute_batch("DELETE FROM session_seen")
        .unwrap();
    let which = Which::Session("s1".into());

    let deleted = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert_eq!(deleted.exchanges, 2);
    assert_refused_elsewhere(&mut t, "u1");
}

/// A full disk is no matter of who may change the file.
#[test]
fn a_scrub_stopped_by_the_machine_does_not_ask_for_permissions() {
    let t = Store::new();
    old_store(&t.path().join("legacy-pre-brain-db/old-sessions.db"));
    let full = |_: &Connection| {
        let full = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL);
        Err(rusqlite::Error::SqliteFailure(full, None))
    };

    let failed = brain_index::scrub::in_every_target(&t.path(), &["exchanges"], full);

    let why = format!("{:#}", failed.expect_err("a failed scrub passed"));
    assert!(why.contains("clear what stopped it"), "{why}");
    assert!(!why.contains("writable"), "{why}");
}

/// The read before a delete opens what the scrub after it changes, by whatever name.
#[test]
fn a_delete_counts_a_store_kept_under_another_name() {
    let mut t = Store::new();
    let mut fork = ex("f1", "s2", 21, "ash glaze again");
    fork.records = vec!["f1".into(), "u9".into()];
    t.take("fork.jsonl", vec![fork]);
    old_store(&t.path().join("legacy-pre-brain-db/old-sessions.db"));
    let which = Which::Session("s1".into());

    let preview = t.s.preview(&which, &Default::default()).unwrap();
    let deleted = t.s.delete(&which, &Default::default(), at(28)).unwrap();

    assert_eq!(preview.exchanges, 2);
    assert_eq!(deleted.exchanges, 2);
    assert_eq!(deleted.sessions, ["s1", "s2"]);
}

#[test]
fn a_delete_is_refused_while_a_store_under_another_name_is_damaged() {
    let mut t = split_between_stores();
    let path = t.path().join("legacy-pre-brain-db/old-sessions.db");
    old_store(&path);
    let mut bytes = fs::read(&path).unwrap();
    bytes[100..].fill(0xff);
    fs::write(&path, bytes).unwrap();

    let refused = format!("{:#}", delete_s1(&mut t.s).expect_err("deleted past it"));

    assert!(refused.contains("nothing was deleted"), "{refused}");
    assert!(refused.contains("Remove that file"), "{refused}");
    assert_eq!(t.texts("firing"), ["firing log"]);
}

/// The refusal comes before SQLite opens the store: what it makes beside one takes the store's
/// own mode, and would stop the next run too.
#[test]
fn a_delete_is_refused_while_a_store_under_another_name_is_write_protected() {
    let mut t = split_between_stores();
    let path = t.path().join("legacy-pre-brain-db/old-sessions.db");
    old_store(&path);
    let logs = || {
        ["-wal", "-shm"]
            .iter()
            .any(|end| PathBuf::from(format!("{}{end}", path.display())).exists())
    };
    assert!(!logs(), "the store was left open");
    let allow = |readonly| {
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(&path, permissions).unwrap();
    };
    allow(true);
    if fs::OpenOptions::new().write(true).open(&path).is_ok() {
        println!("skipped: run as root, so no file is write protected");
        allow(false);
        return;
    }

    let refused = delete_s1(&mut t.s);
    let made = logs();
    allow(false);
    let refused = format!("{:#}", refused.expect_err("deleted past it"));

    assert!(refused.contains("cannot be written"), "{refused}");
    assert!(!made, "a log was made beside it");
    delete_s1(&mut t.s).unwrap();
}

#[test]
fn a_delete_is_not_refused_for_another_database_that_another_program_holds() {
    // Either way the holder keeps a log beside it, and the table is in the file itself.
    for mode in ["DELETE", "WAL"] {
        let mut t = split_between_stores();
        let other = t.path().join("legacy-pre-brain-db/other.db");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        let held = Connection::open(&other).unwrap();
        held.execute_batch(&format!(
            "CREATE TABLE shelf(name TEXT);
             PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = {mode};
             INSERT INTO shelf VALUES ('ash');"
        ))
        .unwrap();

        delete_s1(&mut t.s).expect(mode);

        assert!(t.find("firing").is_empty(), "{mode}");
    }
}

#[cfg(unix)]
#[test]
fn a_delete_is_not_refused_for_another_database_where_no_log_can_be_made() {
    use std::os::unix::fs::PermissionsExt;
    let mut t = split_between_stores();
    let shut = t.path().join("legacy-pre-brain-db/shut");
    fs::create_dir_all(&shut).unwrap();
    Connection::open(shut.join("other.db"))
        .unwrap()
        .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE shelf(name TEXT);")
        .unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o500)).unwrap();

    let deleted = delete_s1(&mut t.s);

    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
    deleted.unwrap();
    assert!(t.find("firing").is_empty());
}

/// Puts at `kept` a store whose tables are still only in its log, holding `u9` of `s1`.
fn store_all_in_its_log(kept: &Path) {
    let outside = tempfile::tempdir().unwrap();
    let source = outside.path().join("store.db");
    let writer = Connection::open(&source).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    let said = at(20).as_millisecond();
    writer
        .execute_batch(&format!(
            "CREATE TABLE exchanges(id INTEGER PRIMARY KEY, uuid, session, cwd, at, until);
             CREATE TABLE titles(session);
             CREATE TABLE seen(exchange, session);
             CREATE TABLE records(exchange, record);
             INSERT INTO exchanges VALUES (1, 'u9', 's1', NULL, {said}, {said});
             INSERT INTO records VALUES (1, 'u9');"
        ))
        .unwrap();
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::copy(&source, kept).unwrap();
    fs::copy(
        outside.path().join("store.db-wal"),
        format!("{}-wal", kept.display()),
    )
    .unwrap();
}

/// A store whose tables are still only in its log is one all the same.
#[test]
fn a_delete_reads_a_store_under_another_name_that_is_still_all_in_its_log() {
    let t = split_between_stores();
    store_all_in_its_log(&t.path().join("legacy-pre-brain-db/old-sessions.db"));

    let which = Which::Session("s1".into());
    let preview = t.s.preview(&which, &Default::default()).unwrap();

    // `u1` set aside, `u2` held and the one in the log.
    assert_eq!(preview.exchanges, 3);
}

/// Its open is a writer's, for a journal it may have to play back, so a store read only for a
/// moment is waited for.
#[cfg(unix)]
#[test]
fn a_preview_waits_for_a_kept_store_that_turns_writable() {
    use std::os::unix::fs::PermissionsExt;
    let mut t = split_between_stores();
    let kept = t.path().join("legacy-pre-brain-db/old-sessions.db");
    store_all_in_its_log(&kept);
    let mode = |m| fs::set_permissions(&kept, fs::Permissions::from_mode(m)).unwrap();
    mode(0o400);
    if fs::OpenOptions::new().write(true).open(&kept).is_ok() {
        println!("skipped: run as root, so no file is write protected");
        return;
    }
    let s = &mut t.s;

    let preview = crate::migrations::at_gate(
        "BRAIN_TEST_READ_ONLY_OPEN_GATE",
        move || s.preview(&Which::Session("s1".into()), &Default::default()),
        || mode(0o600),
    );

    assert_eq!(preview.unwrap().exchanges, 3);
}

/// A file with no table of its own says nothing of what a held log has, so it is not passed over.
#[test]
fn a_delete_is_refused_while_another_program_holds_a_store_that_is_still_all_in_its_log() {
    let mut t = split_between_stores();
    let kept = t.path().join("legacy-pre-brain-db/old-sessions.db");
    store_all_in_its_log(&kept);
    let held = Connection::open(&kept).unwrap();
    held.execute_batch(
        "PRAGMA locking_mode = EXCLUSIVE; PRAGMA wal_autocheckpoint = 0;
         SELECT count(*) FROM exchanges;",
    )
    .unwrap();

    let refused = delete_s1(&mut t.s);

    drop(held);
    let refused = format!("{:#}", refused.expect_err("deleted past the held store"));
    assert!(refused.contains("nothing was deleted"), "{refused}");
    assert!(t.s.deleted_sessions().unwrap().is_empty());
    delete_s1(&mut t.s).unwrap();
    assert_refused_elsewhere(&mut t, "u9");
}

/// Its file alone shows no store, so a log that cannot be read through leaves it unknown.
#[cfg(unix)]
#[test]
fn a_delete_is_refused_while_a_log_under_another_name_cannot_be_read_through() {
    let mut t = split_between_stores();
    let shut = t.path().join("legacy-pre-brain-db/shut");
    store_all_in_its_log(&shut.join("old-sessions.db"));
    let _shut = Shut::new(&shut, 0o500);
    if fs::write(shut.join("probe"), "").is_ok() {
        println!("skipped: run as root, so every folder takes a new file");
        return;
    }

    let refused = delete_s1(&mut t.s);

    drop(_shut);
    let refused = format!("{:#}", refused.expect_err("deleted past the log"));
    assert!(refused.contains("nothing was deleted"), "{refused}");
    assert!(t.s.deleted_sessions().unwrap().is_empty());
    delete_s1(&mut t.s).unwrap();
    assert_refused_elsewhere(&mut t, "u9");
}

/// A damaged or emptied file says nothing of what its log holds.
#[test]
fn a_delete_is_refused_while_a_log_lies_beside_no_database_under_another_name() {
    for main in ["not a database, whatever it was", ""] {
        let mut t = split_between_stores();
        let archive = t.path().join(files::LEGACY_ARCHIVE);
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("old-sessions.db"), main).unwrap();
        fs::write(archive.join("old-sessions.db-wal"), "ash glaze").unwrap();

        let refused = delete_s1(&mut t.s).expect_err(main);

        let refused = format!("{refused:#}");
        assert!(refused.contains("nothing was deleted"), "{refused}");
        assert!(refused.contains("Remove that file"), "{refused}");
        assert_eq!(t.texts("firing"), ["firing log"], "{main}");
    }
}

/// Either of the two tells a store of past sessions from another database with exchanges, so one
/// that lost the other is refused before anything goes.
#[test]
fn a_delete_is_refused_while_a_store_under_another_name_has_lost_a_table() {
    for lost in ["titles", "seen"] {
        let mut t = split_between_stores();
        let place = "legacy-pre-brain-db/old-sessions.db";
        old_store(&t.path().join(place));
        sql(&t.path(), place)
            .execute_batch(&format!("DROP TABLE {lost}"))
            .unwrap();

        let refused = format!("{:#}", delete_s1(&mut t.s).expect_err(lost));

        assert!(refused.contains("nothing was deleted"), "{refused}");
        assert!(refused.contains("Remove that file"), "{refused}");
        assert_eq!(t.texts("firing"), ["firing log"], "{lost}");
    }
}

/// With no log beside it a file is all there is of it, so another database is not opened to
/// write, which would make files beside it.
#[test]
fn a_preview_makes_nothing_beside_another_database_with_no_log() {
    let t = split_between_stores();
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    Connection::open(archive.join("other.db"))
        .unwrap()
        .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE shelf(name TEXT)")
        .unwrap();
    let beside = || ["other.db-wal", "other.db-shm"].map(|name| archive.join(name).exists());
    assert_eq!(beside(), [false, false], "it was left open");

    t.s.preview(&Which::Session("s1".into()), &Default::default())
        .unwrap();

    assert_eq!(beside(), [false, false]);
}

/// The warning goes to a terminal, and a folder's name is whatever someone called it.
#[cfg(unix)]
#[test]
fn a_damaged_copy_is_warned_of_with_no_control_character_of_its_path() {
    let t = Store::new();
    let odd = t.path().join(files::LEGACY_ARCHIVE).join("a\u{1b}[31mb");
    fs::create_dir_all(&odd).unwrap();
    fs::write(odd.join("store.db.1"), "junk").unwrap();

    let done = brain_index::scrub::in_every_target(&t.path(), &["clients"], |_| Ok(0)).unwrap();

    let [warning] = &done.warnings[..] else {
        panic!("{:?}", done.warnings)
    };
    assert!(!warning.contains(char::is_control), "{warning:?}");
}

/// The scrub of any record meets a link, so it says nothing of which record lies behind it.
#[cfg(unix)]
#[test]
fn a_link_met_by_another_records_scrub_is_not_said_to_be_about_sessions() {
    let t = Store::new();
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    std::os::unix::fs::symlink(t.path(), archive.join("hours.db.1")).unwrap();

    let why = brain_index::scrub::in_every_target(&t.path(), &["clients"], |_| Ok(0)).unwrap_err();

    let why = why.to_string();
    assert!(why.contains("hours.db.1 is a link"), "{why}");
    assert!(!why.contains("session"), "{why}");
}

/// A cut write that was dropping a store's tables leaves a file that does not show them, and a
/// journal that does.
#[test]
fn a_delete_reads_a_store_under_another_name_that_a_cut_write_left_torn() {
    let t = split_between_stores();
    let outside = tempfile::tempdir().unwrap();
    let source = outside.path().join("store.db");
    old_store(&source);
    let writer = Connection::open(&source).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 1; BEGIN;
             DROP TABLE titles;
             CREATE TABLE filler(body);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO filler SELECT hex(zeroblob(200)) FROM n;",
        )
        .unwrap();
    let kept = t.path().join("legacy-pre-brain-db/old-sessions.db");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::copy(&source, &kept).unwrap();
    fs::copy(
        outside.path().join("store.db-journal"),
        format!("{}-journal", kept.display()),
    )
    .unwrap();
    writer.execute_batch("ROLLBACK").unwrap();

    let which = Which::Session("s1".into());
    let preview = t.s.preview(&which, &Default::default()).unwrap();

    assert_eq!(preview.exchanges, 3);
}

/// What is no store of past sessions is not asked to be one, however it stands.
#[test]
fn a_delete_is_not_refused_for_a_file_that_is_no_store_of_past_sessions() {
    let mut t = split_between_stores();
    let archive = t.path().join("legacy-pre-brain-db");
    fs::create_dir_all(&archive).unwrap();
    fs::write(archive.join(".DS_Store"), "x").unwrap();
    let other = archive.join("other.db");
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE shelf(name TEXT)")
        .unwrap();
    let allow = |readonly| {
        for name in [".DS_Store", "other.db"] {
            let path = archive.join(name);
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_readonly(readonly);
            fs::set_permissions(&path, permissions).unwrap();
        }
    };
    allow(true);

    let deleted = delete_s1(&mut t.s);
    allow(false);

    deleted.unwrap();
    assert!(mirror_complete(&t.path()));
}

/// An empty file with nothing in a log beside it holds no word.
#[test]
fn a_delete_does_not_wait_on_an_empty_file() {
    for (log, holds) in [
        (None, false),
        (Some("-wal"), true),
        (Some("-journal"), true),
    ] {
        let mut t = split_between_stores();
        let path = t.path().join("transcripts-set-aside-2026-11-21.db");
        fs::write(&path, "").unwrap();
        if let Some(end) = log {
            let mut name = path.clone().into_os_string();
            name.push(end);
            fs::write(name, "words").unwrap();
        }

        let deleted = delete_s1(&mut t.s);

        assert_eq!(deleted.is_err(), holds, "{log:?}: {deleted:?}");
        let removed = t.s.skip(Path::new("/work/shed")).unwrap();
        assert_eq!(removed.unscrubbed.is_some(), holds, "{log:?}");
    }
}

/// A journal left beside a copy holds its old pages, and goes with it.
#[test]
fn a_damaged_copy_is_deleted_with_its_journal() {
    let t = Store::new();
    let copy = t.path().join("brain.db.v1");
    let journal = t.path().join("brain.db.v1-journal");
    fs::write(&copy, "junk").unwrap();
    fs::write(&journal, "old pages").unwrap();

    brain_index::scrub::confirmed_words(&t.path(), &[Default::default()]).unwrap();

    assert!(!copy.exists());
    assert!(!journal.exists());
}

/// Confirmed words are in no store of past sessions, so none keeps them from being taken back.
#[cfg(unix)]
#[test]
fn a_scrub_of_confirmed_words_waits_on_no_store_of_past_sessions() {
    let t = Store::new();
    let archive = t.path().join("legacy-pre-brain-db");
    fs::create_dir_all(&archive).unwrap();
    let outside = tempfile::tempdir().unwrap();
    old_store(&outside.path().join("store.db"));
    for name in ["transcripts.db", "verdicts.db"] {
        std::os::unix::fs::symlink(outside.path().join("store.db"), archive.join(name)).unwrap();
    }
    let unopened = archive.join("transcripts.db.1");
    fs::write(&unopened, "x").unwrap();
    let _shut = Shut::new(&unopened, 0o000);

    brain_index::scrub::confirmed_words(&t.path(), &[Default::default()]).unwrap();
}

/// A verdict purge leaves past sessions' stores alone, however they stand.
#[cfg(unix)]
#[test]
fn a_scrub_of_one_record_waits_on_no_store_of_another() {
    let t = Store::new();
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let places = [
        t.path().join(ASIDE),
        archive.join("transcripts.db.1"),
        archive.join("verdicts.db.1"),
    ];
    let shut = places.map(|path| {
        fs::write(&path, "x").unwrap();
        Shut::new(&path, 0o000)
    });
    if fs::read(archive.join("verdicts.db.1")).is_ok() {
        println!("skipped: run as root, so every file opens");
        return;
    }

    let why =
        brain_index::scrub::in_targets_of(&t.path(), files::VERDICTS, &[], |_| Ok(0)).unwrap_err();

    drop(shut);
    let why = why.to_string();
    assert!(why.contains("verdicts.db.1"), "{why}");
    assert!(!why.contains("transcripts"), "{why}");
}

/// One file that cannot be scrubbed never hides another that holds the words.
#[cfg(unix)]
#[test]
fn a_scrub_names_every_file_it_could_not_change() {
    let t = Store::new();
    let archive = t.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let shut = ["first.db", "second.db"].map(|name| {
        fs::write(archive.join(name), "x").unwrap();
        Shut::new(&archive.join(name), 0o000)
    });
    if fs::read(archive.join("first.db")).is_ok() {
        println!("skipped: run as root, so every file opens");
        return;
    }

    let why = brain_index::scrub::in_every_target(&t.path(), &[], |_| Ok(0)).unwrap_err();

    drop(shut);
    for name in ["first.db", "second.db"] {
        assert!(why.to_string().contains(name), "{why}");
    }
}

/// `path` given `mode` until this is dropped.
#[cfg(unix)]
struct Shut(PathBuf, fs::Permissions);

#[cfg(unix)]
impl Shut {
    fn new(path: &Path, mode: u32) -> Shut {
        use std::os::unix::fs::PermissionsExt;
        let was = fs::metadata(path).unwrap().permissions();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        Shut(path.to_path_buf(), was)
    }
}

#[cfg(unix)]
impl Drop for Shut {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, self.1.clone());
    }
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

fn chat_time(data: &Path) -> i64 {
    count(
        data,
        files::BRAIN,
        "SELECT CAST(value AS INTEGER) FROM session_meta WHERE key = 'chats_given'",
    )
}

#[test]
fn the_earliest_chat_search_is_the_one_kept() {
    let t = Store::new();
    let data = t.path();
    chats_given(&data, at(28)).unwrap();
    chats_given(&data, at(27)).unwrap();
    chats_given(&data, at(29)).unwrap();
    assert_eq!(chat_time(&data), at(27).as_millisecond());
}

#[test]
fn a_brain_db_back_from_an_older_copy_keeps_when_chats_were_first_given() {
    let t = Store::new();
    let data = t.path();
    drop(t.s);
    let day = |n| at(n).to_zoned(TimeZone::UTC).date();
    assert!(store::copy_today(&data, day(26)).unwrap());
    chats_given(&data, at(27)).unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::BRAIN)));
    }
    store::restore(&data, day(28)).unwrap();
    assert_eq!(chat_time(&data), at(27).as_millisecond());
}

#[test]
fn when_a_session_last_spoke_goes_with_its_words() {
    let mut t = Store::new();
    let data = t.path();
    let read = Parsed {
        exchanges: vec![
            ex("u1", "gone", 20, "glaze"),
            ex("u2", "kept", 20, "shelf"),
            ex("u3", "kept", 21, "kiln"),
        ],
        heard: BTreeMap::from([("gone".into(), at(20)), ("kept".into(), at(21))]),
        ..Parsed::default()
    };
    t.s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
    // Takes all of one session and one of the other's two.
    let first_day = Which::Days {
        from: date(2026, 11, 20),
        to: date(2026, 11, 20),
        folders: Vec::new(),
    };
    t.s.delete(&first_day, &BTreeSet::new(), at(28)).unwrap();
    let held = "SELECT count(*) FROM session_exchanges";
    assert_eq!(count(&data, files::CACHE, held), 1);
    let left = "SELECT group_concat(session) = 'kept' FROM session_heard";
    assert_eq!(count(&data, files::CACHE, left), 1);
}

#[test]
fn a_later_chat_search_writes_nothing() {
    let t = Store::new();
    let data = t.path();
    chats_given(&data, at(27)).unwrap();
    let copy = "SELECT count(*) FROM fence_meta WHERE key = 'chats_given'";
    assert_eq!(count(&data, files::CACHE, copy), 1);
    sql(&data, files::CACHE)
        .execute("DELETE FROM fence_meta WHERE key = 'chats_given'", [])
        .unwrap();
    chats_given(&data, at(28)).unwrap();
    assert_eq!(count(&data, files::CACHE, copy), 0);
}

/// A deleted session read again leaves a time and no exchange, which no trigger sees go.
#[test]
fn a_last_time_with_no_exchange_ages_out() {
    let mut t = Store::new();
    let data = t.path();
    let read = Parsed {
        heard: BTreeMap::from([("old".into(), at(1)), ("new".into(), at(28))]),
        ..Parsed::default()
    };
    t.s.take_file(Path::new("a.jsonl"), (1, 1), &read).unwrap();
    t.s.prune(at(28) + jiff::SignedDuration::from_hours(24 * 80))
        .unwrap();
    let left = "SELECT group_concat(session) = 'new' FROM session_heard";
    assert_eq!(count(&data, files::CACHE, left), 1);
}
