//! What a release before `brain.db` kept of hours and verdicts, taken up by `brain init`, which
//! runs a writer's start with every namespace.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::{copies, db, files, fold};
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

fn column(path: &Path, sql: &str) -> Vec<String> {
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

/// Every file and folder under `dir` with what it holds, less the logs, the locks and
/// sockets a run makes and an install, which is no record and a big file.
pub(crate) fn held(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name == "bin" || [".lock", "-wal", "-shm"].iter().any(|e| name.ends_with(e)) {
            continue;
        }
        if path.is_dir() {
            out.extend(held(&path));
            out.push((path, Vec::new()));
        } else if path.is_file() {
            let bytes = fs::read(&path).unwrap();
            out.push((path, bytes));
        }
    }
    out.sort();
    out
}

type Plant = fn(&Path);

/// What an earlier release may have left that no upgrade takes.
const REFUSED: [(&str, Plant); 6] = [
    ("a damaged store", |data| junk(data, files::STORE)),
    ("damaged hours beside a store", |data| {
        released(&data.join(files::STORE), fold::STORE.steps, "");
        junk(data, files::HOURS);
    }),
    ("damaged hours alone", |data| junk(data, files::HOURS)),
    ("damaged activity alone", |data| junk(data, files::ACTIVITY)),
    ("a store that is gone", |data| {
        fs::write(data.join(files::MADE), "").unwrap();
    }),
    ("a work graph", |data| {
        Connection::open(data.join("work.db"))
            .unwrap()
            .execute_batch("CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);")
            .unwrap();
    }),
];

fn junk(data: &Path, file: &str) {
    fs::write(data.join(file), "not a database ".repeat(400)).unwrap();
}

/// Runs `args` on each folder no upgrade takes, and holds it to say the record waits, with no note
/// and nothing in the data folder or the config changed. `make` gives the home, whose import records are kept.
pub(crate) fn writes_nothing_where_refused(make: impl Fn() -> Home, args: &[&str]) {
    for (what, plant) in REFUSED {
        let h = make();
        let data = data(&h);
        for entry in fs::read_dir(&data).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                fs::remove_dir_all(&path).unwrap();
            } else if path.extension().is_none_or(|e| e != "json") {
                fs::remove_file(&path).unwrap();
            }
        }
        plant(&data);
        let config = h.home.path().join("config/config.toml");
        let configured = fs::read_to_string(&config).unwrap();
        let before = (held(&data), held(h.vault.path()));

        let out = h.brain().args(args).output().unwrap();

        let said = String::from_utf8_lossy(&out.stderr);
        let said = said.into_owned() + &String::from_utf8_lossy(&out.stdout);
        let waits = "brain needs to update its record of your notes";
        assert!(said.contains(waits), "{what}: {said}");
        assert!(!said.contains("copied"), "{what}: {said}");
        let after = (held(&data), held(h.vault.path()));
        let names = |of: &[(PathBuf, Vec<u8>)]| of.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&after.1), names(&before.1), "{what}: {said}");
        assert_eq!(after, before, "{what}: {said}");
        let after = fs::read_to_string(&config).unwrap();
        assert_eq!(after, configured, "{what}: {said}");
    }
}

/// The names in the data folder, logs with them, less the lock a run takes.
fn names(data: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(".lock"))
        .collect();
    names.sort();
    names
}

/// The index of a release before the store is opened only once the folder is taken: a look at a
/// file in WAL mode makes logs beside it.
#[test]
fn a_refused_folder_gets_no_log_beside_its_old_index() {
    // `init` takes up the record alone first, `index` starts a writer over the notes.
    for args in [&["init", "--me", "riley"][..], &["index"]] {
        let h = configured();
        let data = data(&h);
        fs::remove_dir_all(&data).unwrap();
        brain_platform::fs::create_dir_private(&data).unwrap();
        junk(&data, files::HOURS);
        let old = data.join(files::OLD_INDEX);
        Connection::open(&old)
            .unwrap()
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE notes(id, path, note_uuid);
                 INSERT INTO notes VALUES (1, 'a.md', NULL);",
            )
            .unwrap();
        let before = names(&data);
        assert_eq!(before, [files::HOURS, files::OLD_INDEX]);
        // Bytes 18 and 19 of the header say the file is in WAL mode.
        assert_eq!(fs::read(&old).unwrap()[18..20], [2, 2]);

        let mut brain = h.brain();
        brain.args(args);
        if args[0] == "init" {
            brain.arg("--vault").arg(h.vault.path());
        }
        let out = brain.output().unwrap();

        let why = String::from_utf8_lossy(&out.stderr);
        assert!(
            why.contains("not-a-database in hours.db"),
            "{args:?}: {why}"
        );
        assert_eq!(names(&data), before, "{args:?}");
    }
}

fn configured() -> Home {
    let h = Home::new();
    h.init();
    h
}

/// Nothing may be put in the notes of a folder brain will not open: no record would know of it,
/// and what the person left out cannot be read.
#[test]
fn a_memory_sync_on_a_refused_folder_writes_no_note() {
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(
        memory.join("one.md"),
        "---\nname: one\ndescription: one first\ntype: project\n---\n",
    )
    .unwrap();
    let follow = ["memory", "follow", projects.path().to_str().unwrap()];
    writes_nothing_where_refused(configured, &follow);
}

#[test]
fn a_providers_import_on_a_refused_folder_writes_no_note() {
    let src = tempfile::tempdir().unwrap();
    let zip = super::provider_import::chatgpt_zip(src.path());
    let import = ["import", "chatgpt", zip.to_str().unwrap()];
    writes_nothing_where_refused(configured, &import);
}

/// Past sessions' file as 0.14.1 left it, with `sql` run on it.
fn sessions_of(h: &Home, sql: &str) {
    let path = data(h).join(files::TRANSCRIPTS);
    released(&path, fold::TRANSCRIPTS.steps, sql);
    Connection::open(path)
        .unwrap()
        .execute_batch("UPDATE meta SET value = '2' WHERE key = 'schema_version'")
        .unwrap();
}

/// What the person told an earlier release stands, whether setup asks or takes the defaults, and
/// a question shows it.
#[test]
fn a_setup_before_the_upgrade_keeps_what_was_chosen_of_past_sessions() {
    const OFF: &str = "INSERT INTO meta VALUES ('switch', 'off'), ('days', '30');";
    for (args, answers) in [
        (&["--me", "Ann Example"][..], ""),
        (&["--guided"], "Ann Example\n\n\n\n\n\n\n\n\n"),
    ] {
        let h = Home::new();
        sessions_of(&h, OFF);

        let out = super::setup::setup(&h, args, answers);

        let said = String::from_utf8_lossy(&out.stdout);
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {said}{why}");
        assert!(said.contains("Past sessions: not read"), "{args:?}: {said}");
        if !answers.is_empty() {
            assert!(said.contains("sessions? (on/off) [off]"), "{said}");
        }
        let status = h.run(&["transcripts", "status"]);
        assert!(status.contains("reading: off"), "{args:?}: {status}");
        assert!(status.contains("kept: 30 days"), "{args:?}: {status}");
    }

    // One who never answered gets the default, as on a new folder, and a flag still decides.
    for (sql, args, reading) in [
        ("", &["--me", "Ann Example"][..], "reading: on"),
        (
            OFF,
            &["--me", "Ann Example", "--sessions", "on"],
            "reading: on",
        ),
    ] {
        let h = Home::new();
        sessions_of(&h, sql);
        let out = super::setup::setup(&h, args, "");
        assert!(out.status.success(), "{args:?}");
        let status = h.run(&["transcripts", "status"]);
        assert!(status.contains(reading), "{args:?}: {status}");
    }
}

/// While another process holds the folder nothing can be read of the choice, so none is written.
#[test]
fn a_setup_that_cannot_upgrade_writes_no_choice_of_past_sessions() {
    let h = Home::new();
    sessions_of(&h, "INSERT INTO meta VALUES ('switch', 'off');");
    let lock = data(&h).join(files::WRITER_LOCK);
    let held = brain_platform::fs::Lock::try_acquire(&lock).unwrap();
    assert!(held.is_some());

    let out = super::setup::setup(&h, &["--me", "Ann Example"], "");

    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("sessions: unreadable"), "{said}");
    drop(held);
    h.run(&["index"]);
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("reading: off"), "{status}");
}

/// The folders left out are of auto-memory too, so while they cannot be read nothing is followed
/// unasked, and a yes to it is refused before the config is written.
#[test]
fn a_setup_that_cannot_read_what_is_left_out_follows_no_memory() {
    for args in [&[][..], &["--memory", "on"]] {
        let h = Home::new();
        fs::create_dir_all(h.user.path().join(".claude/projects/p/memory")).unwrap();
        sessions_of(&h, "INSERT INTO skips(folder) VALUES ('/work/kiln');");
        let lock = data(&h).join(files::WRITER_LOCK);
        let held = brain_platform::fs::Lock::try_acquire(&lock).unwrap();
        assert!(held.is_some());
        let args = [&["--me", "Ann Example"], args].concat();

        let out = super::setup::setup(&h, &args, "");

        let why = String::from_utf8_lossy(&out.stderr);
        let config = fs::read_to_string(h.home.path().join("config/config.toml"));
        if args.contains(&"--memory") {
            assert_eq!(out.status.code(), Some(1), "{why}");
            assert!(why.contains("auto-memory was not turned on"), "{why}");
            assert!(config.is_err(), "{config:?}");
        } else {
            assert!(out.status.success(), "{why}");
            assert!(!config.unwrap().contains("projects"));
        }

        // Once it can be read, the same command follows.
        drop(held);
        let out = super::setup::setup(&h, &args, "");
        assert!(out.status.success(), "{out:?}");
        let config = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
        assert!(config.contains("projects"), "{config}");
    }
}

/// An import ledger that cannot be read stops setup before the record is taken up or a folder made.
#[test]
fn a_setup_stopped_by_the_ledger_has_written_nothing() {
    let h = Home::new();
    fs::create_dir_all(h.user.path().join(".claude/projects/p/memory")).unwrap();
    hours(&data(&h).join(files::HOURS));
    fs::write(data(&h).join("import-ledger.json"), "{nope").unwrap();
    let before = held(&data(&h));

    let out = super::setup::setup(&h, &["--me", "Ann Example"], "");

    let why = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{why}");
    assert!(why.contains("import-ledger.json"), "{why}");
    assert_eq!(held(&data(&h)), before);
}

/// What the person chose is never dropped unsaid: with the folder held, setup says it was not
/// taken and ends as a failure before it records anything, auto-memory as followed included.
#[test]
fn a_setup_that_cannot_keep_a_choice_says_so_and_fails() {
    let given: [(&[&str], &str); 5] = [
        (&["--sessions", "off"], ""),
        (&["--leave-out", "/work/kiln"], ""),
        (&["--session-days", "30"], ""),
        (&["--agent-sessions", "on"], ""),
        (&["--guided"], "\n\n\noff\n\n\n\n\n"),
    ];
    for (args, answers) in given {
        let h = Home::new();
        fs::create_dir_all(h.user.path().join(".claude/projects/p/memory")).unwrap();
        sessions_of(&h, "INSERT INTO meta VALUES ('days', '90');");
        let lock = data(&h).join(files::WRITER_LOCK);
        let held = brain_platform::fs::Lock::try_acquire(&lock).unwrap();
        assert!(held.is_some());
        let args = [&["--me", "Ann Example"], args].concat();

        let out = super::setup::setup(&h, &args, answers);

        let said = String::from_utf8_lossy(&out.stdout);
        let why = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {said}{why}");
        for words in ["were not taken", "Restart brain", "run `brain setup` again"] {
            assert!(why.contains(words), "{args:?}: {why}");
        }
        assert!(!said.contains("brain is set up"), "{args:?}: {said}");
        let config = h.home.path().join("config/config.toml");
        assert!(!config.exists(), "{args:?}: nothing is recorded as chosen");

        // Once the folder is let go, the same command is taken.
        drop(held);
        let out = super::setup::setup(&h, &args, answers);
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
}

/// A damaged record is mended by this setup before what it was told is judged, so no choice is
/// refused for the damage and the folder is not left with it.
#[test]
fn a_setup_with_a_choice_mends_a_damaged_record_and_keeps_the_choice() {
    for (args, answers) in [
        (&["--sessions", "off"][..], ""),
        (&["--guided"], "\n\n\n\noff\n\n\n\n\n"),
    ] {
        let h = configured();
        let data = data(&h);
        for end in ["-wal", "-shm"] {
            let _ = fs::remove_file(data.join(format!("{}{end}", files::BRAIN)));
        }
        junk(&data, files::BRAIN);

        let out = super::setup::setup(&h, args, answers);

        let said = String::from_utf8_lossy(&out.stdout);
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {said}{why}");
        assert!(said.contains("Past sessions: not read"), "{args:?}: {said}");
        let fresh = why.matches("started a fresh one").count();
        assert_eq!(fresh, 1, "{args:?}: {why}");
        assert_eq!(copies::set_aside(&data, files::BRAIN).len(), 1, "{args:?}");
        let status = h.run(&["transcripts", "status"]);
        assert!(status.contains("reading: off"), "{args:?}: {status}");
    }
}

/// A record of a newer brain is not damaged: setup starts no writer over it, and says that the
/// choice was not taken and what to do.
#[test]
fn a_setup_with_a_choice_over_a_newer_record_says_to_update() {
    let h = configured();
    let brain = data(&h).join(files::BRAIN);
    Connection::open(&brain)
        .unwrap()
        .execute_batch(
            "INSERT INTO schema_migrations
             SELECT namespace, '9999_later', applied_at FROM schema_migrations
             WHERE namespace = 'sessions' LIMIT 1",
        )
        .unwrap();

    let out = super::setup::setup(&h, &["--sessions", "off"], "");

    let why = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{why}");
    for words in ["your choices were not taken", "update brain"] {
        assert!(why.contains(words), "{why}");
    }
    assert!(copies::set_aside(&data(&h), files::BRAIN).is_empty());
}

/// By the time the choices are written the record may have moved with the folder, so a setup that
/// stops there does not say that nothing was taken.
#[test]
fn a_setup_that_stops_while_it_writes_the_choices_says_not_all_were_taken() {
    let h = configured();
    let data = data(&h);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::CACHE)));
    }
    junk(&data, files::CACHE);
    let lock = data.join(files::WRITER_LOCK);
    let held = brain_platform::fs::Lock::try_acquire(&lock).unwrap();
    assert!(held.is_some());

    let out = super::setup::setup(&h, &["--sessions", "off"], "");

    let said = String::from_utf8_lossy(&out.stdout);
    let why = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}{why}");
    // Past the first check: the record was reached and is kept.
    assert!(said.contains("kept your record of these notes"), "{said}");
    assert!(why.contains("not all of your choices were taken"), "{why}");
    assert!(!why.contains("your choices were not taken"), "{why}");
    assert!(!said.contains("brain is set up"), "{said}");

    drop(held);
    let out = super::setup::setup(&h, &["--sessions", "off"], "");
    assert!(out.status.success(), "{out:?}");
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("reading: off"), "{status}");
}

/// Verdicts are a cache's, so a damaged file of them refuses no folder: it is kept under another
/// name, and what the records hold comes through.
#[test]
fn a_damaged_verdicts_file_is_kept_aside_and_the_folder_opens() {
    let h = Home::new();
    let data = data(&h);
    hours(&data.join(files::HOURS));
    let damaged = "not a database ".repeat(400);
    fs::write(data.join(files::VERDICTS), &damaged).unwrap();

    h.init_without_setup();

    let brain = data.join(files::BRAIN);
    assert_eq!(column(&brain, "SELECT name FROM clients"), ["Acme Ltd"]);
    let aside = copies::set_aside(&data, files::VERDICTS);
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(fs::read(data.join(&aside[0])).unwrap(), damaged.as_bytes());
    assert!(h.run(&["status"]).contains("verdicts.db"));
}
