//! The call recorder's two commands, held to the contract it speaks.

use std::path::PathBuf;
use std::process::Output;
use std::time::{Duration, Instant};

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::MIGRATIONS;
use brain_platform::dirs::Dirs;
use rusqlite::Connection;

use crate::Home;

const SAM: &str = "0123456789abcdef0123456789abcdef";
const LEE: &str = "00112233445566778899aabbccddeeff";
const NOTE_LEE: &str = r#"{"scope":"record","source":"meet","evidence":"abcdefghijklmnopqrst","who":[{"names":["Lee Example"]}]}"#;

fn store_path(home: &Home) -> PathBuf {
    Dirs::from_home(home.home.path()).data.join(files::BRAIN)
}

/// A home whose store is at `schema`, as the daemon leaves one.
fn home_at(schema: usize) -> Home {
    let home = Home::new();
    let path = store_path(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    drop(db::open(&path, &MIGRATIONS.first(schema), Durability::Full).unwrap());
    std::fs::write(path.with_file_name(files::BRAIN_MADE), "").unwrap();
    home
}

fn home() -> Home {
    home_at(MIGRATIONS.steps.len())
}

fn people(home: &Home, command: &str, stdin: &str) -> Output {
    home.brain()
        .args(["people", command])
        .write_stdin(stdin)
        .output()
        .unwrap()
}

fn answer(out: &Output) -> (Option<i32>, String) {
    let said = String::from_utf8(out.stdout.clone()).unwrap();
    (out.status.code(), said.trim_end().to_owned())
}

fn asking(who: &[(&str, &str)]) -> String {
    let who: Vec<_> = who
        .iter()
        .map(|(pid, name)| serde_json::json!({"pid": pid, "names": [name]}))
        .collect();
    serde_json::json!({"scope": "record", "who": who}).to_string()
}

fn note_lee(home: &Home) {
    assert_eq!(
        people(home, "note-decline", NOTE_LEE).status.code(),
        Some(0)
    );
}

fn facts(home: &Home) -> i64 {
    Connection::open(store_path(home))
        .unwrap()
        .query_row("SELECT count(*) FROM person_facts", [], |r| r.get(0))
        .unwrap()
}

/// Neither allow nor deny: the recorder records nothing.
fn no_answer(out: &Output) {
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

#[test]
fn the_recorders_question_about_a_stranger_is_allowed() {
    let home = home();
    let question =
        format!(r#"{{"scope":"record","who":[{{"pid":"{SAM}","names":["Sam Example"]}}]}}"#);
    let out = people(&home, "may-record", &question);
    assert_eq!(answer(&out), (Some(0), r#"{"verdict":"allow"}"#.into()));
}

#[test]
fn a_no_told_by_note_decline_denies_the_next_question_by_pid() {
    let home = home();
    note_lee(&home);
    let out = people(&home, "may-record", &asking(&[(LEE, "lee  EXAMPLE")]));
    let denied = format!(r#"{{"verdict":"deny","pids":["{LEE}"]}}"#);
    assert_eq!(answer(&out), (Some(1), denied));
}

#[test]
fn a_batch_names_only_the_declined() {
    let home = home();
    note_lee(&home);
    let question = asking(&[(SAM, "Sam Example"), (LEE, "Lee Example")]);
    let denied = format!(r#"{{"verdict":"deny","pids":["{LEE}"]}}"#);
    assert_eq!(
        answer(&people(&home, "may-record", &question)),
        (Some(1), denied)
    );
}

#[test]
fn a_denied_name_with_no_pid_still_denies() {
    let home = home();
    note_lee(&home);
    let question = r#"{"scope":"record","who":[{"names":["Sam Example","Lee Example"]}]}"#;
    assert_eq!(
        answer(&people(&home, "may-record", question)),
        (Some(1), r#"{"verdict":"deny","pids":[]}"#.into())
    );
}

#[test]
fn no_answer_is_a_deny() {
    // No store yet.
    no_answer(&people(
        &Home::new(),
        "may-record",
        &asking(&[(SAM, "Sam Example")]),
    ));
    let home = home();
    for question in [
        "",
        "not json",
        r#"{"scope":"record"}"#,
        r#"{"scope":"voice","who":[{"names":["Sam Example"]}]}"#,
        r#"{"scope":"record","who":[{"names":[]}]}"#,
        r#"{"scope":"record","who":[{"names":["  "]}]}"#,
        r#"{"scope":"record","who":[{"names":["Sam Example"],"handles":[]}]}"#,
        r#"{"scope":"record","evidence":"x","who":[]}"#,
    ] {
        no_answer(&people(&home, "may-record", question));
    }
    for told in [
        r#"{"scope":"record","evidence":"r","who":[{"names":["Lee Example"]}]}"#,
        r#"{"scope":"record","source":"signed","evidence":"r","who":[{"names":["Lee Example"]}]}"#,
        r#"{"scope":"record","source":"meet","who":[{"names":["Lee Example"]}]}"#,
        r#"{"scope":"record","source":"meet","evidence":"r","who":[]}"#,
    ] {
        no_answer(&people(&home, "note-decline", told));
    }
    assert_eq!(facts(&home), 0);
}

#[test]
fn a_question_with_a_bad_entry_writes_nothing() {
    let home = home();
    let told = r#"{"scope":"record","source":"meet","evidence":"r","who":[{"names":["Lee Example"]},{"names":[""]}]}"#;
    no_answer(&people(&home, "note-decline", told));
    assert_eq!(facts(&home), 0);
}

#[test]
fn an_unreadable_store_exits_3_with_no_verdict() {
    let home = home();
    note_lee(&home);
    Connection::open(store_path(&home))
        .unwrap()
        .execute_batch("DROP TABLE person_facts")
        .unwrap();
    no_answer(&people(
        &home,
        "may-record",
        &asking(&[(LEE, "Lee Example")]),
    ));
    std::fs::write(store_path(&home), "not a database").unwrap();
    no_answer(&people(
        &home,
        "may-record",
        &asking(&[(LEE, "Lee Example")]),
    ));
}

#[test]
fn a_bad_question_is_refused_without_echoing_it() {
    let home = home();
    for question in [
        r#"{"scope":"record","who":"Lee Example"}"#,
        r#"{"scope":"record","Lee Example":1,"who":[]}"#,
        r#"{"scope":"Lee Example","who":[]}"#,
    ] {
        let out = people(&home, "may-record", question);
        no_answer(&out);
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(!said.is_empty() && !said.contains("Lee"), "{said}");
    }
}

#[test]
fn an_argument_is_refused_and_not_echoed() {
    let home = home();
    for args in [
        &["people", "may-record", "Lee Example"][..],
        &["people", "Lee Example"],
        &["people"],
    ] {
        let out = home.brain().args(args).write_stdin("").output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8(out.stderr).unwrap().contains("Lee"));
    }
}

#[test]
fn a_locked_store_is_no_answer_within_the_recorders_second() {
    let home = home();
    let holder = Connection::open(store_path(&home)).unwrap();
    holder
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; INSERT INTO meta(key, value) VALUES ('held', '1');",
        )
        .unwrap();
    let started = Instant::now();
    no_answer(&people(
        &home,
        "may-record",
        &asking(&[(SAM, "Sam Example")]),
    ));
    // Well under SQLite's own five seconds; the margin is a loaded runner's process start.
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "{took:?}");
}

#[test]
fn a_store_behind_is_no_answer_and_stays_behind() {
    let home = home_at(2);
    let before = std::fs::read(store_path(&home)).unwrap();
    no_answer(&people(
        &home,
        "may-record",
        &asking(&[(SAM, "Sam Example")]),
    ));
    no_answer(&people(&home, "note-decline", NOTE_LEE));
    assert_eq!(std::fs::read(store_path(&home)).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn an_extension_named_people_is_not_run() {
    use std::os::unix::fs::PermissionsExt;
    let home = home();
    // Where `brain people` would be looked for as an extension.
    let bin = Dirs::from_home(home.home.path())
        .data
        .join("plugins/people");
    std::fs::create_dir_all(&bin).unwrap();
    let program = bin.join("brain-people");
    std::fs::write(&program, "#!/bin/sh\necho extension\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = home
        .brain()
        .args(["people", "may-record"])
        .write_stdin(asking(&[(SAM, "Sam Example")]))
        .output()
        .unwrap();
    assert_eq!(answer(&out), (Some(0), r#"{"verdict":"allow"}"#.into()));
}

/// What the recorder's own tests hold brain to: `plugins/meet`'s contract fixture, key `people`.
fn contract(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/meet/Tests/MeetCoreTests/Fixtures/consent-contract.json");
    let all: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    all["people"][name].clone()
}

#[test]
fn the_recorders_questions_get_the_recorders_answers() {
    let home = home();
    let question = contract("may_record_in");
    let out = people(&home, "may-record", &question.to_string());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        contract("may_record_allow")
    );
    let told = contract("note_decline_in");
    let out = people(&home, "note-decline", &told.to_string());
    assert_eq!(out.status.code(), Some(0));
    // The same pid, now asked about the name that was declined.
    let mut again = question;
    again["who"][0]["names"] = told["who"][0]["names"].clone();
    let out = people(&home, "may-record", &again.to_string());
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        contract("may_record_deny")
    );
}

#[test]
fn people_subcommands_leave_no_process_holding_their_pipes() {
    let home = std::sync::Arc::new(home());
    for (command, stdin) in [
        ("may-record", asking(&[(SAM, "Sam Example")])),
        ("note-decline", NOTE_LEE.to_string()),
    ] {
        let (done, wait) = std::sync::mpsc::channel();
        let held = home.clone();
        std::thread::spawn(move || {
            let _ = done.send(people(&held, command, &stdin).status.code());
        });
        // `output` ends only when every holder of the pipes has, so a hang is a holder left behind.
        assert_eq!(wait.recv_timeout(Duration::from_secs(10)), Ok(Some(0)));
    }
}
