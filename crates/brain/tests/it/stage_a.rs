//! What a release before `brain.db` kept of hours and verdicts, taken up by `brain init`, which
//! runs a writer's start with every namespace.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::{db, files};
use rusqlite::Connection;

use crate::Home;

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
