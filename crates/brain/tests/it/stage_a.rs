//! What a release before `brain.db` kept of hours and verdicts, taken up by `brain init`, which
//! runs a writer's start with every namespace.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::{db, files};
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::Connection;

use crate::Home;
use crate::setup::setup;

pub(crate) fn data(h: &Home) -> PathBuf {
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    data
}

/// A file at `path` as a release before `brain.db` left it, its count of steps in `meta`.
fn released(path: &Path, steps: &db::Migrations, sql: &str) {
    let c = Connection::open(path).unwrap();
    for (_, step) in steps.steps {
        c.execute_batch(step).unwrap();
    }
    c.execute_batch(&format!(
        "INSERT INTO meta(key, value) VALUES ('schema_version', '1'); {sql}"
    ))
    .unwrap();
}

pub(crate) fn hours(path: &Path) {
    released(
        path,
        brain_hours::LEGACY.steps,
        "INSERT INTO clients(id, name) VALUES ('acme', 'Acme Ltd');
         INSERT INTO hour_spans(key, start_ms, end_ms, client_id, app_type, source, written_at_ms)
         VALUES ('k1', 1, 2, 'acme', 'editor', 'person', 3);
         INSERT INTO settings VALUES ('hours', 'off');",
    );
}

pub(crate) fn column(path: &Path, sql: &str) -> Vec<String> {
    let c = Connection::open(path).unwrap();
    let mut st = c.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The daemon's start names both files to the fold, so their rows are in the new ones, hours are
/// still off, and a verdict's number that was purged is not given out again.
#[test]
fn old_hours_and_verdicts_come_through_a_writers_start() {
    let h = Home::new();
    let data = data(&h);
    hours(&data.join(files::HOURS));
    released(
        &data.join(files::VERDICTS),
        brain_reflex::LEGACY.steps,
        "INSERT INTO verdicts(id, reflex, version, backend, point, at, input_text, fired,
                              confidence, reason, acted, latency_ms, label)
         VALUES (1, 'nudge', 1, 'rule', 'prompt', 1, 'hook words', 1, 0.5, 'why', 1, 2, 'right'),
                (2, 'nudge', 1, 'rule', 'prompt', 2, 'purged later', 0, 0.5, 'why', 0, 2, NULL);
         DELETE FROM verdicts WHERE id = 2;",
    );

    h.init_without_setup();

    let brain = data.join(files::BRAIN);
    assert_eq!(column(&brain, "SELECT name FROM clients"), ["Acme Ltd"]);
    assert_eq!(column(&brain, "SELECT key FROM hour_spans"), ["k1"]);
    assert_eq!(
        column(&brain, "SELECT value FROM settings WHERE key = 'hours'"),
        ["off"]
    );
    let cache = data.join(files::CACHE);
    assert_eq!(
        column(&cache, "SELECT label FROM reflex_verdicts"),
        ["right"]
    );
    assert_eq!(
        column(
            &cache,
            "INSERT INTO reflex_verdicts(reflex, version, backend, point, at, input_text, fired,
                                         confidence, reason, acted, latency_ms)
             VALUES ('nudge', 1, 'rule', 'prompt', 3, 'new', 0, 0.5, 'why', 0, 2)
             RETURNING CAST(id AS TEXT)"
        ),
        ["3"]
    );
}

/// An hours record that its marker or copies show was made, and that is gone, is brought back from
/// a copy; with none, the start says what was lost.
#[test]
fn a_lost_hours_record_is_brought_back_by_a_writers_start() {
    for copied in [true, false] {
        let h = Home::new();
        let data = data(&h);
        if copied {
            let copies = data.join(files::HOURS_COPIES);
            fs::create_dir(&copies).unwrap();
            hours(&copies.join("1.2026-12-01.db"));
        } else {
            fs::write(data.join(files::HOURS_MADE), "").unwrap();
        }

        h.init_without_setup();

        let brain = data.join(files::BRAIN);
        let clients = column(&brain, "SELECT name FROM clients");
        assert_eq!(clients.len(), usize::from(copied), "{copied}");
        assert_eq!(
            column(
                &brain,
                "SELECT value FROM session_meta WHERE key = 'paused'"
            ),
            ["1"],
            "{copied}"
        );
    }
}

/// The steps back know a stub by bytes no record that quotes its words holds. A release after the
/// first with `brain.db` walks no way back, so what a stub is made of is held here.
#[test]
fn the_way_back_knows_a_stub_by_sight() {
    let steps = include_str!("../../../../docs/going-back.md");
    let pattern = "triggermeta_insertedmeta[C]REATE TRIGGER meta_inserted";
    let sight = pattern.replace("[C]", "C");
    assert_eq!(steps.matches(&format!("grep -qs '{pattern}'")).count(), 2);
    assert!(
        !steps.contains(&sight),
        "a record that quotes the page must not be taken for a stub"
    );
    let h = Home::new();
    h.init();
    fs::remove_dir_all(h.home.path().join("data")).unwrap();
    hours(&data(&h).join(files::HOURS));
    h.run(&["index"]);
    for name in [
        files::STORE,
        files::HOURS,
        files::TRANSCRIPTS,
        files::ACTIVITY,
        files::VERDICTS,
        files::INDEX_2,
    ] {
        let stub = fs::read(data(&h).join(name)).unwrap();
        assert!(
            stub.windows(sight.len()).any(|w| w == sight.as_bytes()),
            "{name}"
        );
    }
}

/// The sh block under `heading` of `docs/going-back.md`, which is what a person runs.
#[cfg(unix)]
fn steps_under(heading: &str) -> &'static str {
    let doc = include_str!("../../../../docs/going-back.md");
    let under = doc.split_once(&format!("\n## {heading}\n")).unwrap().1;
    let code = under.split_once("\n```sh\n").unwrap().1;
    code.split_once("\n```\n").unwrap().0
}

/// The steps for coming forward, cut once the log was moved and before its database, keep the two
/// together when run again; and they take no name a record or a log already has.
#[cfg(unix)]
#[test]
fn coming_forward_again_keeps_a_record_with_its_log() {
    let second = 1_700_000_000;
    let aside = |second: u64, end: &str| format!("{}.unreadable-{second}{end}", files::BRAIN);
    let steps = steps_under("Coming forward again");
    // A run cut as it comes to the database, its logs moved.
    let cut = format!("mv() {{ [ \"$1\" != brain.db ] || exit 7; command mv \"$@\"; }}\n{steps}");
    let run = |data: &Path, steps: &str| {
        std::process::Command::new("sh")
            .args(["-c", steps, "sh"])
            .arg(data)
            .status()
            .unwrap()
    };
    let folder = || {
        let data = tempfile::tempdir().unwrap();
        fs::create_dir(data.path().join(files::LEGACY_ARCHIVE)).unwrap();
        let brain = fs::File::create(data.path().join(files::BRAIN)).unwrap();
        brain
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(second))
            .unwrap();
        fs::write(data.path().join("brain.db-wal"), "current log").unwrap();
        data
    };

    let data = folder();
    let data = data.path();
    // The archive holds a record set aside under this database's own second.
    fs::write(
        data.join(files::LEGACY_ARCHIVE).join(aside(second, "")),
        "held",
    )
    .unwrap();
    assert_eq!(run(data, &cut).code(), Some(7));
    assert!(run(data, steps).success());
    assert!(data.join(aside(second + 1, "")).exists());
    let log = fs::read_to_string(data.join(aside(second + 1, "-wal"))).unwrap();
    assert_eq!(log, "current log");

    // A log with no database, as a set aside of brain's own cut short leaves one: the current
    // record is never put beside it, and it is not written over.
    for orphan in [100, second] {
        let data = folder();
        let data = data.path();
        fs::write(data.join(aside(orphan, "-wal")), "an older log").unwrap();
        assert!(run(data, steps).success());
        let left = fs::read_to_string(data.join(aside(orphan, "-wal"))).unwrap();
        assert_eq!(left, "an older log", "{orphan}");
        assert!(!data.join(aside(orphan, "")).exists(), "{orphan}");
    }
}

/// `brain setup` answering no to what agents said.
fn setup_says_no(h: &Home) {
    let out = setup(h, &["--me", "Ann Example", "--agent-sessions", "off"], "");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
}

/// An empty words store as an earlier release makes it at `path`.
pub(crate) fn words_store(path: &Path) {
    let steps = brain_index::sessions::LEGACY_SESSIONS_MIGRATIONS;
    released(
        path,
        steps,
        "UPDATE meta SET value = '2' WHERE key = 'schema_version';",
    );
}

/// A words store as an earlier release left it at `path`, holding one thing an agent said.
fn agent_words(path: &Path, meta: &str) {
    let at = SystemClock.now().as_millisecond();
    released(
        path,
        brain_index::sessions::LEGACY_SESSIONS_MIGRATIONS,
        &format!(
            "INSERT INTO exchanges(uuid, session, at, until, agent, text)
             VALUES ('u1', 's1', {at}, {at}, 1, 'what an agent said');
             UPDATE meta SET value = '2' WHERE key = 'schema_version'; {meta}"
        ),
    );
}

/// The stores under `data` that hold something an agent said.
fn holding_agent_words(data: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![data.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let Ok(c) = Connection::open(&path) else {
                continue;
            };
            let held = ["session_exchanges", "exchanges"].iter().any(|table| {
                let sql = format!("SELECT count(*) FROM {table} WHERE agent = 1");
                c.query_row(&sql, [], |r| r.get::<_, i64>(0))
                    .is_ok_and(|n| n > 0)
            });
            if held {
                found.push(path);
            }
        }
    }
    found
}

/// Where what agents said was never on, a no has nothing to drop: no kept file is worked on at
/// the next start, so one that cannot be read is not named.
#[test]
fn a_no_where_agents_were_never_on_starts_no_scrub() {
    let h = Home::new();
    let data = data(&h);
    setup_says_no(&h);
    let archive = data.join(files::LEGACY_ARCHIVE);
    brain_platform::fs::create_dir_private(&archive).unwrap();
    fs::write(archive.join("kept.db"), "no database at all").unwrap();

    h.run(&["index"]);

    let brain = data.join(files::BRAIN);
    assert_eq!(
        column(&brain, "SELECT key FROM meta WHERE key LIKE 'notice.%'"),
        Vec::<String>::new()
    );
    assert_eq!(
        column(
            &brain,
            "SELECT value FROM session_meta WHERE key = 'agents'"
        ),
        Vec::<String>::new()
    );
}

/// An earlier release read what agents said: a no after the upgrade takes it out of every store.
#[test]
fn a_no_takes_out_what_agents_said_to_an_earlier_release() {
    let h = Home::new();
    let data = data(&h);
    agent_words(
        &data.join("transcripts.db"),
        "INSERT INTO meta VALUES ('agents', '1');",
    );

    setup_says_no(&h);

    assert_eq!(holding_agent_words(&data), Vec::<PathBuf>::new());
}

/// A reset leaves no word of whether agents were on, and the store it set aside still holds what
/// they said: that is not never on, so the no is recorded and the words go.
#[test]
fn a_no_takes_out_what_agents_said_to_a_store_set_aside() {
    let h = Home::new();
    let data = data(&h);
    let aside = data.join("transcripts-set-aside-2026-01-01.db");
    agent_words(&aside, "");

    setup_says_no(&h);

    assert_eq!(holding_agent_words(&data), Vec::<PathBuf>::new());
}

/// Ticked and then unticked is a switch off: what a kept store holds of an agent's words goes.
#[test]
fn a_switch_off_after_on_takes_out_what_agents_said() {
    let h = Home::new();
    let data = data(&h);
    let out = setup(&h, &["--me", "Ann Example", "--agent-sessions", "on"], "");
    assert!(out.status.success());
    let archive = data.join(files::LEGACY_ARCHIVE);
    brain_platform::fs::create_dir_private(&archive).unwrap();
    agent_words(&archive.join("transcripts.db"), "");

    setup_says_no(&h);

    assert_eq!(holding_agent_words(&data), Vec::<PathBuf>::new());
}
