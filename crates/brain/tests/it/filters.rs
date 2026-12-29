//! `brain filters`: what each filter keeps back from a model, told to the person at a terminal and
//! to no one else.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::Home;
use super::newer_record::{NEWER, UNREAD};

const DIARY: &str = "retainers/diary.md";
const LATE: &str = "retainers/late.md";
const BIG: &str = "retainers/big.md";
const OPEN: &str = "retainers/open.md";

/// Has the config name `vault` as the notes folder.
pub(crate) fn point_at(h: &Home, vault: &Path) {
    let at = h.home.path().join("config/config.toml");
    let mut config: toml::Table = fs::read_to_string(&at).unwrap().parse().unwrap();
    config.insert("vault".into(), vault.to_str().unwrap().into());
    fs::write(&at, toml::to_string(&config).unwrap()).unwrap();
}

/// A tagged note and one too large to be a note, indexed, then a note tagged after the pass.
fn noted() -> Home {
    let h = Home::new();
    h.init();
    h.put(DIARY, "quokka diary #no-ai\n");
    h.put(OPEN, "quokka open\n");
    h.put(BIG, &"quokka\n".repeat(400_000));
    h.run(&["index"]);
    h.put(LATE, "---\ntags: [no-ai]\n---\nquokka late\n");
    h
}

/// `brain args` with no terminal: a tool's shell.
pub(crate) fn piped(h: &Home, args: &[&str]) -> Output {
    h.command().args(args).output().unwrap()
}

/// `brain args` run by the person at a terminal.
pub(crate) fn at_terminal(h: &Home, args: &[&str]) -> Output {
    let mut c = h.command();
    c.args(args).env("BRAIN_TEST_TERMINAL", "1");
    c.output().unwrap()
}

pub(crate) fn printed(out: &Output) -> (bool, String, String) {
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_person_is_told_each_filter_and_what_brain_could_not_judge() {
    let h = noted();
    let (ok, out, err) = printed(&at_terminal(&h, &["filters"]));
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "no-ai\n  \
         holds from: AI models (not every way in reads it yet)\n  \
         new notes: a new note passes unless tagged\n  \
         kept back: 2\n    \
         retainers/diary.md\n    \
         retainers/late.md\n\
         could not be judged, so kept back: 1\n    \
         retainers/big.md  (larger than a note may be)\n"
    );
    let (ok, out, err) = printed(&at_terminal(&h, &["filters", "--json"]));
    assert!(ok, "{err}");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({
            "filters": [{
                "name": "no-ai",
                "holds_from": "AI models",
                "new_note": "a new note passes unless tagged",
                "count": 2,
                "paths": [DIARY, LATE],
            }],
            "unjudged": {
                "count": 1,
                "files": [{"path": BIG, "why": "larger than a note may be"}],
            },
        })
    );
}

/// What the listing says agrees with the doors: a listed note is refused to a piped caller, and an
/// unlisted one is answered.
#[test]
fn a_listed_note_is_refused_to_a_piped_caller_and_an_unlisted_one_is_answered() {
    let h = noted();
    let (ok, out, err) = printed(&at_terminal(&h, &["filters", "--json"]));
    assert!(ok, "{err}");
    let told: Value = serde_json::from_str(&out).unwrap();
    let listed: Vec<&str> = (told["filters"].as_array().unwrap().iter())
        .flat_map(|filter| filter["paths"].as_array().unwrap())
        .chain((told["unjudged"]["files"].as_array().unwrap().iter()).map(|file| &file["path"]))
        .map(|path| path.as_str().unwrap())
        .collect();
    let mut unlisted = Vec::new();
    for path in [DIARY, LATE, BIG, OPEN] {
        let (ok, out, err) = printed(&piped(&h, &["show", path]));
        if listed.contains(&path) {
            assert!(!ok && !out.contains("quokka"), "{path}: {out}");
        } else {
            assert!(ok && out.contains("quokka"), "{path}: {out}{err}");
            unlisted.push(path);
        }
    }
    assert_eq!(unlisted, [OPEN]);
    let (ok, out, err) = printed(&piped(&h, &["search", "quokka", "--json"]));
    assert!(ok, "{err}");
    let found: Value = serde_json::from_str(&out).unwrap();
    let paths: Vec<&str> = (found["hits"].as_array().unwrap().iter())
        .map(|hit| hit["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, unlisted);
}

/// A pipe, a caller id and a launcher's variable are refused alike, set up or not, and told no
/// path, no count and no filter's match.
#[test]
fn anyone_but_the_person_at_a_terminal_is_told_nothing() {
    let refusal = "brain: only you at a terminal are told what your filters keep back: run \
                   `brain filters` in one yourself\n";
    let refused = (false, String::new(), refusal.to_string());
    for h in [noted(), Home::new()] {
        for json in [&["filters"][..], &["filters", "--json"]] {
            assert_eq!(printed(&piped(&h, json)), refused, "{json:?}");
            let with_id = [json, &["--caller", "x"]].concat();
            assert_eq!(printed(&at_terminal(&h, &with_id)), refused, "{with_id:?}");
            let mut c = h.command();
            c.args(json)
                .env("BRAIN_TEST_TERMINAL", "1")
                .env("BRAIN_CALLER", "x");
            assert_eq!(
                printed(&c.output().unwrap()),
                refused,
                "BRAIN_CALLER {json:?}"
            );
        }
    }
}

/// A listing of nothing would read as nothing kept back, so none is printed.
#[test]
fn with_no_index_or_a_moved_vault_it_says_so_and_prints_no_count() {
    let h = noted();
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("vault");
    fs::rename(h.vault.path(), &moved).unwrap();
    let asked = || {
        let mut c = h.command();
        c.args(["filters"])
            .env("BRAIN_TEST_TERMINAL", "1")
            .current_dir(elsewhere.path());
        printed(&c.output().unwrap())
    };
    // The config still names the old place.
    let (ok, out, err) = asked();
    assert!(
        !ok && out.is_empty() && err.contains("no vault at"),
        "{out}{err}"
    );
    // The config names the new one, and no pass has read it there.
    point_at(&h, &moved.canonicalize().unwrap());
    let (ok, out, err) = asked();
    assert!(
        !ok && out.is_empty() && err.contains("has not read it there"),
        "{out}{err}"
    );
    // And with no index at all.
    fs::remove_file(h.index_db()).unwrap();
    let (ok, out, err) = asked();
    assert!(
        ok && out.contains("brain needs to update its record"),
        "{out}{err}"
    );
    assert!(!out.contains("kept back"), "{out}");
}

/// Each way brain could not judge a file is said in words of its own.
#[cfg(unix)]
#[test]
fn each_file_brain_could_not_judge_is_listed_with_why() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    for name in ["garbled", "none", "other", "open", "shut"] {
        h.put(&format!("suppliers/{name}.md"), "quokka\n");
    }
    fs::write(h.vault.path().join("suppliers/bytes.md"), b"\xff\n").unwrap();
    h.run(&["index"]);
    let at = |rel: &str| h.vault.path().join(rel);
    std::os::unix::fs::symlink(at("suppliers/open.md"), at("suppliers/link.md")).unwrap();
    let index = rusqlite::Connection::open(h.index_db()).unwrap();
    for (name, filters) in [
        ("garbled", Some("nonsense")),
        ("none", None),
        ("other", Some("[\"another\"]")),
    ] {
        let rows = index.execute(
            "UPDATE notes SET filters = ?1 WHERE path = ?2",
            rusqlite::params![filters, format!("suppliers/{name}.md")],
        );
        assert_eq!(rows.unwrap(), 1, "{name}");
    }
    drop(index);
    // Changed since the pass, so its row no longer speaks for it, and not to be read now.
    h.put("suppliers/shut.md", "quokka, and more\n");
    let shut = at("suppliers/shut.md");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads anything.
    let root = fs::File::open(&shut).is_ok();
    let (ok, out, err) = printed(&at_terminal(&h, &["filters", "--json"]));
    assert!(ok, "{err}");
    let mut expected = vec![
        ("bytes", "not UTF-8 text"),
        ("garbled", "the record of what matched it cannot be read"),
        ("link", "a link, which brain does not follow"),
        (
            "none",
            "brain keeps no verdict for it until a pass reads it",
        ),
        ("other", "a filter this brain does not know matched it"),
        ("shut", "cannot be read"),
    ];
    if root {
        expected.pop();
    }
    let expected: Vec<Value> = (expected.into_iter())
        .map(|(name, why)| json!({"path": format!("suppliers/{name}.md"), "why": why}))
        .collect();
    let told: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(told["unjudged"]["files"], Value::from(expected));
}

/// A file name is printed as one line with no escape in it, so it cannot pass for a line of
/// brain's own.
#[cfg(unix)]
#[test]
fn a_file_name_cannot_write_lines_of_its_own() {
    let h = Home::new();
    h.init();
    h.put("suppliers/a\nkept back: 0\u{1b}[8m.md", "quokka #no-ai\n");
    h.run(&["index"]);
    let (ok, out, err) = printed(&at_terminal(&h, &["filters"]));
    assert!(ok, "{err}");
    let listed = "  kept back: 1\n    suppliers/a kept back: 0.md\n";
    assert!(out.contains(listed), "{out:?}");
}

/// A name takes nothing after it off the listing, whatever it holds.
#[cfg(unix)]
#[test]
fn a_file_name_takes_no_later_line_with_it() {
    let h = Home::new();
    h.init();
    for name in ["a\u{1b}]b", "c\u{9d}d", "z"] {
        h.put(&format!("suppliers/{name}.md"), "quokka #no-ai\n");
    }
    for name in ["e\u{1b}]f", "y"] {
        fs::write(
            h.vault.path().join(format!("suppliers/{name}.md")),
            b"\xff\n",
        )
        .unwrap();
    }
    h.run(&["index"]);
    let (ok, out, err) = printed(&at_terminal(&h, &["filters"]));
    assert!(ok, "{err}");
    let listed = "  kept back: 3\n    \
                  suppliers/a\n    \
                  suppliers/c\n    \
                  suppliers/z.md\n\
                  could not be judged, so kept back: 2\n    \
                  suppliers/e  (not UTF-8 text)\n    \
                  suppliers/y.md  (not UTF-8 text)\n";
    assert!(out.ends_with(listed), "{out:?}");
}

/// A piped caller is read no file while the record holds a list brain cannot judge, however the
/// path is written. The person at a terminal reads it.
#[test]
fn show_reads_a_piped_caller_no_file_while_a_list_in_the_record_is_beyond_judging() {
    let h = Home::new();
    h.init();
    let lists = [
        ("garbled", "nonsense", UNREAD),
        ("mixed", "[\"another\",\"no-ai\"]", NEWER),
        ("other", "[\"another\"]", NEWER),
    ];
    for (name, ..) in lists {
        h.put(&format!("suppliers/{name}.md"), "quokka\n");
    }
    h.put(OPEN, "quokka open\n");
    h.put(LATE, "quokka late #no-ai\n");
    h.run(&["index"]);
    // A list brain can judge leaves the words to speak, and they hold no tag now.
    h.put(LATE, "quokka late\n");
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    let set = |name: &str, filters: &str| {
        for db in [&h.index_db(), &record] {
            let rows = rusqlite::Connection::open(db).unwrap().execute(
                "UPDATE notes SET filters = ?1 WHERE path = ?2",
                rusqlite::params![filters, format!("suppliers/{name}.md")],
            );
            assert_eq!(rows.unwrap(), 1, "{name}");
        }
    };
    for (name, filters, why) in lists {
        set(name, filters);
        for path in [
            format!("suppliers/{name}.md"),
            format!("suppliers//{name}.md"),
            format!("suppliers/./{name}.md"),
        ] {
            let (ok, out, err) = printed(&piped(&h, &["show", &path]));
            assert!(!ok && out.is_empty(), "{path}: {out}");
            assert_eq!(err, format!("brain: {why}\n"), "{path}");
            let (ok, out, err) = printed(&at_terminal(&h, &["show", &path]));
            assert!(ok && out == "quokka\n", "{path}: {out}{err}");
        }
        set(name, "[]");
    }
    for (path, words) in [(OPEN, "quokka open\n"), (LATE, "quokka late\n")] {
        let (ok, out, err) = printed(&piped(&h, &["show", path]));
        assert!(ok && out == words, "{path}: {out}{err}");
    }
    // With no index to ask, and nothing in the record, the file's words are all there is.
    fs::remove_file(h.index_db()).unwrap();
    let (ok, out, err) = printed(&piped(&h, &["show", OPEN]));
    assert!(ok && out == "quokka open\n", "{out}{err}");
}

/// Has the row of `rel` in the database `db` name a filter no brain knows.
fn name_another_filter(db: &Path, rel: &str) {
    let rows = rusqlite::Connection::open(db).unwrap().execute(
        "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
        [rel],
    );
    assert_eq!(rows.unwrap(), 1, "{rel}");
}

/// Marks the database `db` as one a newer brain has written.
fn made_newer(db: &Path, namespace: &str) {
    let rows = rusqlite::Connection::open(db).unwrap().execute(
        "INSERT INTO schema_migrations(namespace, id, applied_at)
         VALUES (?1, '9999_newer', '2026-12-27T00:00:00Z')",
        [namespace],
    );
    assert_eq!(rows.unwrap(), 1);
}

const OTHER: &str = "suppliers/other.md";

/// With no index to ask, `show` asks the record for a piped caller.
#[test]
fn show_to_a_piped_caller_with_no_index_goes_by_the_record() {
    let h = Home::new();
    h.init();
    h.put(OTHER, "quokka\n");
    h.put(OPEN, "quokka open\n");
    h.run(&["index"]);
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    name_another_filter(&record, OTHER);
    let shown = |path: &str| printed(&piped(&h, &["show", path])).1;
    let asked = |when: &str| {
        for path in [OTHER, OPEN] {
            let (ok, out, err) = printed(&piped(&h, &["show", path]));
            assert!(!ok && out.is_empty(), "{when}: {out}");
            assert_eq!(err, format!("brain: {NEWER}\n"), "{when}: {path}");
        }
        let (ok, out, err) = printed(&at_terminal(&h, &["show", OTHER]));
        assert!(ok && out == "quokka\n", "{when}: {out}{err}");
    };
    made_newer(&h.index_db(), "index");
    asked("a newer index");
    fs::remove_file(h.index_db()).unwrap();
    asked("no index");
    made_newer(&record, "store");
    asked("a newer record");
    // A record from before it held a list holds none.
    rusqlite::Connection::open(&record)
        .unwrap()
        .execute_batch("ALTER TABLE notes DROP COLUMN filters")
        .unwrap();
    assert_eq!(shown(OTHER), "quokka\n");
    // One that is there and cannot be read says no.
    for side in ["-wal", "-shm"] {
        let mut beside = record.clone().into_os_string();
        beside.push(side);
        let _ = fs::remove_file(beside);
    }
    fs::write(&record, "not a database\n".repeat(100)).unwrap();
    let (ok, out, err) = printed(&piped(&h, &["show", OPEN]));
    assert!(!ok && out.is_empty(), "{out}");
    assert_eq!(err, format!("brain: {UNREAD}\n"));
    // With none at all, the file's words are all there is.
    fs::remove_file(&record).unwrap();
    assert_eq!(shown(OPEN), "quokka open\n");
}

#[test]
fn show_to_a_piped_caller_answers_alike_after_a_change_of_case() {
    let h = Home::new();
    h.init();
    h.put(OTHER, "quokka\n");
    h.run(&["index"]);
    let record = h.home.path().join("data").join(brain_index::files::BRAIN);
    for db in [&h.index_db(), &record] {
        name_another_filter(db, OTHER);
    }
    let renamed = "suppliers/Other.md";
    fs::rename(h.vault.path().join(OTHER), h.vault.path().join(renamed)).unwrap();
    let asked = |when: &str| {
        let out = printed(&piped(&h, &["show", renamed])).1;
        assert!(!out.contains("quokka"), "{when}: {out}");
    };
    asked("with the index");
    // The person's index still has the old spelling, which only a case-blind disk opens.
    let err = printed(&at_terminal(&h, &["show", renamed])).2;
    assert!(!err.contains(NEWER), "{err}");
    fs::remove_file(h.index_db()).unwrap();
    asked("with the record alone");
    let (ok, out, err) = printed(&at_terminal(&h, &["show", renamed]));
    assert!(ok && out == "quokka\n", "{out}{err}");
}

#[cfg(unix)]
#[test]
fn a_file_name_in_json_holds_no_control_character() {
    let h = Home::new();
    h.init();
    for name in ["a\u{7f}b", "c\u{9d}d"] {
        h.put(&format!("suppliers/{name}.md"), "quokka #no-ai\n");
    }
    fs::write(h.vault.path().join("suppliers/e\u{9b}1mf.md"), b"\xff\n").unwrap();
    h.run(&["index"]);
    let (ok, out, err) = printed(&at_terminal(&h, &["filters", "--json"]));
    assert!(ok, "{err}");
    assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{out:?}");
    let told: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        told["filters"][0]["paths"],
        json!(["suppliers/ab.md", "suppliers/c"])
    );
    assert_eq!(told["unjudged"]["files"][0]["path"], "suppliers/ef.md");
}

/// Every file of the folder `dir` and its bytes, but for the two SQLite keeps beside a database
/// while it is open.
fn held_in(dir: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.to_string_lossy();
        if path.is_dir() {
            held_in(&path, into);
        } else if !name.ends_with("-wal") && !name.ends_with("-shm") {
            into.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
}

#[test]
fn it_writes_nothing() {
    let h = noted();
    let all = || {
        let mut files = BTreeMap::new();
        for dir in [h.home.path(), h.vault.path(), h.user.path()] {
            held_in(dir, &mut files);
        }
        files
    };
    let before = all();
    for args in [&["filters"][..], &["filters", "--json"]] {
        let (ok, _, err) = printed(&at_terminal(&h, args));
        assert!(ok, "{err}");
    }
    let after = all();
    let changed: Vec<&PathBuf> = (after.keys().chain(before.keys()))
        .filter(|path| before.get(*path) != after.get(*path))
        .collect();
    assert_eq!(changed, Vec::<&PathBuf>::new());
}
