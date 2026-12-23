//! A copy says when its memory was written, from the memory's own words, and no import or pass
//! dates it by the day it ran or the file's time.

use std::fs;

use serde_json::Value;

use super::{Projects, copy, copy_path, follow};
use crate::daemon::{Daemon, until};
use crate::{Home, changed_at, digest, set_changed};

const LINE: &str = "modified: 2026-03-04\n";

/// Followed memories whose copies and records are as 0.2.14 left them: no `modified` line.
fn copied_before(names: &[&str]) -> (Home, Projects) {
    let words: Vec<(&str, &str)> = names.iter().map(|n| (*n, "egret nests")).collect();
    let (h, p) = followed(&words);
    let path = h.home.path().join("data/import-ledger.json");
    let mut ledger: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    for name in names {
        let copied = copy_path(h.vault.path(), name);
        let before = copy(&h, name).unwrap().replace(LINE, "");
        fs::write(&copied, &before).unwrap();
        let entry = &mut ledger[format!("memory/-proj/{name}.md")];
        entry["dst_hash"] = digest(before.as_bytes()).into();
        entry.as_object_mut().unwrap().remove("was");
        set_changed(&copied, "2026-01-01T12:00:00Z");
        set_changed(&p.file(name), "2026-01-01T12:00:00Z");
    }
    fs::write(&path, serde_json::to_string(&ledger).unwrap()).unwrap();
    h.run(&["index"]);
    (h, p)
}

fn run_pass(h: &Home) -> String {
    h.person(&["--now", "2026-11-29T00:00:00Z", "memory", "run"])
}

fn lists(h: &Home) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(h.home.path().join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("dated-copies-"))
        .collect();
    names.sort();
    names
}

/// How many copies a pass dates counts every copy, one tagged `no-ai` too, so a tool's shell is
/// not told.
#[test]
fn a_pass_tells_a_tool_nothing_of_the_copies_it_dates() {
    let (h, _p) = copied_before(&["one", "two"]);
    let out = h.run(&["--now", "2026-11-29T00:00:00Z", "memory", "run"]);
    assert!(!out.contains("dating"), "{out}");
}

#[test]
fn a_copy_made_before_gets_its_date_once() {
    let (h, _p) = copied_before(&["one", "two", "three"]);
    let before = copy(&h, "one").unwrap();
    let at = changed_at(&copy_path(h.vault.path(), "one"));
    assert_eq!(said(&h, "egret", ONE), None);
    let out = run_pass(&h);
    assert!(
        out.contains("dating 3 copies with their memory's own date"),
        "{out}"
    );
    let after = copy(&h, "one").unwrap();
    assert_eq!(after.replace(LINE, ""), before);
    assert!(after.contains(LINE), "{after}");
    assert_eq!(changed_at(&copy_path(h.vault.path(), "one")), at);
    assert_eq!(said(&h, "egret", ONE).as_deref(), Some("2026-03-04"));
    assert_eq!(lists(&h), ["dated-copies-2026-11-29.txt"]);
    let listed = h.home.path().join("data/dated-copies-2026-11-29.txt");
    assert_eq!(
        fs::read_to_string(listed).unwrap(),
        "working-memory/-proj/one.md\nworking-memory/-proj/three.md\n\
         working-memory/-proj/two.md\n"
    );
    let again = run_pass(&h);
    assert!(!again.contains("dating"), "{again}");
    assert!(again.contains("0 updated"), "{again}");
    assert_eq!(lists(&h).len(), 1);
}

/// The list is there before any note is written, and a pass killed part-way leaves every copy
/// following its source.
#[test]
fn a_pass_cut_while_dating_loses_no_copy() {
    for written in ["0", "1"] {
        let (h, p) = copied_before(&["one", "two", "three"]);
        let out = h
            .brain()
            .env("BRAIN_TEST_ABORT_AFTER_CLEARED", written)
            .args(["--now", "2026-11-29T00:00:00Z", "memory", "run"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(lists(&h).len(), 1);
        run_pass(&h);
        for name in ["one", "two", "three"] {
            assert!(copy(&h, name).unwrap().contains(LINE), "{name}");
            stamped(&p, name, "egret moved");
            let out = run_pass(&h);
            assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
        }
    }
}

#[test]
fn an_edited_copy_gets_no_date() {
    let (h, _p) = copied_before(&["one"]);
    let edited = format!("{}my own line\n", copy(&h, "one").unwrap());
    fs::write(copy_path(h.vault.path(), "one"), &edited).unwrap();
    let out = run_pass(&h);
    assert!(!out.contains("dating"), "{out}");
    assert_eq!(copy(&h, "one").unwrap(), edited);
}

#[test]
fn a_withheld_stub_gets_no_date() {
    let key = "q7".repeat(6);
    let words = format!("password: {key}");
    let (h, _p) = followed(&[("one", &words)]);
    let stub = copy(&h, "one").unwrap();
    assert!(!stub.contains("modified"), "{stub}");
    for _ in 0..2 {
        let out = run_pass(&h);
        assert!(!out.contains("dating"), "{out}");
    }
    assert_eq!(copy(&h, "one").unwrap(), stub);
}

/// A memory that says when only in Claude Code's own `modified` line.
fn stamped(p: &Projects, name: &str, words: &str) {
    p.write(name, words);
    fs::write(
        p.file(name),
        format!(
            "---\nname: {name}\ndescription: {words}\nmetadata:\n  type: project\n  \
             modified: 2026-03-04T05:06:07Z\n---\n"
        ),
    )
    .unwrap();
}

/// The day search says the note at `path` was written.
fn said(h: &Home, query: &str, path: &str) -> Option<String> {
    let found: Value =
        serde_json::from_str(&h.run(&["--now", "2026-11-29T00:00:00Z", "search", query, "--json"]))
            .unwrap();
    let hit = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit["path"] == path)
        .unwrap_or_else(|| panic!("{path} not found: {found}"));
    hit["said"].as_str().map(str::to_string)
}

fn followed(names: &[(&str, &str)]) -> (Home, Projects) {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    for (name, words) in names {
        stamped(&p, name, words);
    }
    follow(&h, &p);
    (h, p)
}

const ONE: &str = "working-memory/-proj/one.md";

#[test]
fn a_memory_copy_keeps_the_memorys_modified_date() {
    let (h, _p) = followed(&[("one", "egret nests")]);
    assert!(copy(&h, "one").unwrap().contains("modified: 2026-03-04\n"));
    assert_eq!(said(&h, "egret", ONE).as_deref(), Some("2026-03-04"));
}

#[test]
fn a_memorys_modified_date_only_fills_a_gap() {
    let (h, _p) = followed(&[("one", "egret nests, decided 9 Feb 2026")]);
    assert_eq!(said(&h, "egret", ONE).as_deref(), Some("2026-02-09"));
}

#[test]
fn a_second_import_changes_no_date() {
    let h = Home::new();
    h.init();
    let vault = tempfile::tempdir().unwrap();
    let notes = [
        (
            "3-permanent/dated.md",
            "---\ndate: 2026-03-04\n---\negret one\n",
        ),
        ("3-permanent/2026-02-05-named.md", "egret two\n"),
        ("3-permanent/undated.md", "egret three\n"),
    ];
    for (rel, text) in notes {
        let path = vault.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        set_changed(&path, "2026-01-01T12:00:00Z");
    }
    let memory = Projects::new();
    stamped(&memory, "one", "egret nests");
    set_changed(&memory.file("one"), "2026-01-01T12:00:00Z");
    let import = || {
        h.run(&[
            "--now",
            "2026-11-29T00:00:00Z",
            "import",
            "learning-loop",
            "--from",
            vault.path().to_str().unwrap(),
            "--memory",
            memory.path().to_str().unwrap(),
            "--no-ll-config",
        ])
    };
    let dates = || {
        [
            ("3-permanent/dated.md", Some("2026-03-04")),
            ("3-permanent/2026-02-05-named.md", Some("2026-02-05")),
            ("3-permanent/undated.md", None),
            (ONE, Some("2026-03-04")),
        ]
        .map(|(rel, want)| {
            assert_eq!(said(&h, "egret", rel).as_deref(), want, "{rel}");
            changed_at(&h.vault.path().join(rel))
        })
    };
    import();
    h.run(&["index"]);
    let first = dates();
    let at = changed_at(&memory.file("one"));
    assert_eq!(first, [at; 4]);
    let again = import();
    assert!(again.contains("0 new"), "{again}");
    h.run(&["index"]);
    assert_eq!(dates(), first);
}

#[test]
fn an_undated_note_stays_undated() {
    let h = Home::new();
    h.init();
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("undated.md"), "egret three\n").unwrap();
    set_changed(&vault.path().join("undated.md"), "2026-01-01T12:00:00Z");
    h.run(&[
        "import",
        "learning-loop",
        "--from",
        vault.path().to_str().unwrap(),
        "--no-ll-config",
    ]);
    h.run(&["index"]);
    assert_eq!(said(&h, "egret", "undated.md"), None);
    h.run(&["index"]);
    assert_eq!(said(&h, "egret", "undated.md"), None);
}

/// A memory that changed and could not be copied keeps its old words undated: the new day is not
/// theirs.
#[test]
fn an_old_copy_gets_no_date_from_a_changed_memory() {
    let (h, p) = copied_before(&["one"]);
    let before = copy(&h, "one").unwrap();
    // A title over two lines, which no copy can hold.
    fs::write(
        p.file("one"),
        "---\nname: egret\rnests\nmetadata:\n  modified: 2026-05-06\n---\n",
    )
    .unwrap();
    let out = run_pass(&h);
    assert!(
        out.contains("1 skipped") && !out.contains("dating"),
        "{out}"
    );
    assert_eq!(copy(&h, "one").unwrap(), before);
}

/// A dating cut short leaves a record of bytes never written. A "still true" before the next
/// pass is recorded over what the copy holds, so it still follows.
#[test]
fn a_confirm_after_a_cut_dating_still_follows() {
    let (h, p) = copied_before(&["one"]);
    let out = h
        .brain()
        .env("BRAIN_TEST_ABORT_AFTER_CLEARED", "0")
        .args(["--now", "2026-11-29T00:00:00Z", "memory", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mut m = crate::mcp::Mcp::spawn(&h, &[], &["--now", "2026-11-29T00:00:00Z"]);
    let (said, failed) = m.text("confirm", serde_json::json!({ "target": ONE }));
    assert!(!failed, "{said}");
    run_pass(&h);
    stamped(&p, "one", "egret moved");
    let out = run_pass(&h);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
}

/// A write refused on every pass is listed once, not once a pass.
#[cfg(unix)]
#[test]
fn a_dating_refused_again_makes_no_second_list() {
    use std::os::unix::fs::PermissionsExt;
    let (h, _p) = copied_before(&["one"]);
    let folder = h.vault.path().join("working-memory/-proj");
    let allow = |mode: u32| {
        fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o500);
    for _ in 0..3 {
        run_pass(&h);
    }
    let made = lists(&h);
    allow(0o700);
    assert_eq!(made, ["dated-copies-2026-11-29.txt"]);
}

/// A record left saying what was about to be written, the copy still as it was: dating it
/// records over what is there.
#[test]
fn dating_after_another_cut_rewrite_still_follows() {
    let (h, p) = copied_before(&["one"]);
    let path = h.home.path().join("data/import-ledger.json");
    let mut ledger: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let entry = &mut ledger["memory/-proj/one.md"];
    entry["was"] = entry["dst_hash"].clone();
    entry["dst_hash"] = digest(b"never written").into();
    fs::write(&path, serde_json::to_string(&ledger).unwrap()).unwrap();
    // Killed once the note is written, before the pass could record what is there.
    let out = h
        .brain()
        .env("BRAIN_TEST_ABORT_AFTER_CLEARED", "1")
        .args(["--now", "2026-11-29T00:00:00Z", "memory", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(copy(&h, "one").unwrap().contains(LINE));
    stamped(&p, "one", "egret moved");
    let out = run_pass(&h);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
}

/// A copy listed once is not listed again, whatever else the first list held.
#[test]
fn a_copy_dated_again_is_not_listed_again() {
    let (h, _p) = copied_before(&["one", "two"]);
    run_pass(&h);
    let path = h.home.path().join("data/import-ledger.json");
    for _ in 0..2 {
        let copied = copy_path(h.vault.path(), "one");
        let before = copy(&h, "one").unwrap().replace(LINE, "");
        fs::write(&copied, &before).unwrap();
        let mut ledger: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let entry = &mut ledger["memory/-proj/one.md"];
        entry["dst_hash"] = digest(before.as_bytes()).into();
        entry.as_object_mut().unwrap().remove("was");
        fs::write(&path, serde_json::to_string(&ledger).unwrap()).unwrap();
        let out = run_pass(&h);
        assert!(!out.contains("dating"), "{out}");
        assert!(copy(&h, "one").unwrap().contains(LINE));
    }
    assert_eq!(lists(&h), ["dated-copies-2026-11-29.txt"]);
}

/// A list brain cannot read stops no pass: the records of what the pass wrote are still saved.
#[test]
fn an_unreadable_list_loses_no_record() {
    let (h, p) = copied_before(&["one"]);
    let list = h.home.path().join("data/dated-copies-old.txt");
    fs::write(list, [0xff, 0xfe]).unwrap();
    stamped(&p, "two", "heron wades");
    run_pass(&h);
    assert!(copy(&h, "one").unwrap().contains(LINE));
    stamped(&p, "two", "heron moved");
    let out = run_pass(&h);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
}

/// A dating cut short, then the old import's review dates cleared before the next pass.
#[test]
fn clearing_after_a_cut_dating_still_follows() {
    let (h, p) = copied_before(&["one"]);
    let copied = copy_path(h.vault.path(), "one");
    let stamped_review = copy(&h, "one")
        .unwrap()
        .replacen("---\n", "---\nreview: 2026-07-01\n", 1);
    fs::write(&copied, &stamped_review).unwrap();
    let path = h.home.path().join("data/import-ledger.json");
    let mut ledger: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    ledger["memory/-proj/one.md"]["dst_hash"] = digest(stamped_review.as_bytes()).into();
    fs::write(&path, serde_json::to_string(&ledger).unwrap()).unwrap();
    let out = h
        .brain()
        .env("BRAIN_TEST_ABORT_AFTER_CLEARED", "0")
        .args(["--now", "2026-11-29T00:00:00Z", "memory", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let day: jiff::civil::Date = "2026-07-01".parse().unwrap();
    let days: Vec<String> = (1..=90)
        .map(|back| {
            day.checked_sub(jiff::Span::new().days(back))
                .unwrap()
                .to_string()
        })
        .collect();
    let mut args = vec![
        "--now",
        "2026-11-29T00:00:00Z",
        "import",
        "clear-review-dates",
        "--apply",
    ];
    for day in &days {
        args.extend(["--imported-on", day]);
    }
    h.person(&args);
    assert!(!copy(&h, "one").unwrap().contains("review:"));
    stamped(&p, "one", "egret moved");
    let out = run_pass(&h);
    assert!(out.contains("1 updated") && out.contains("0 kept"), "{out}");
}

/// How many copies a pass dated says how many the followed projects hold.
#[test]
fn a_pass_that_dates_copies_tells_a_caller_below_no_count() {
    let (mut h, _p) = copied_before(&["one", "two", "three"]);
    h.floors = true;
    let out = h.run(&["--now", "2026-11-29T00:00:00Z", "memory", "run"]);
    assert!(
        !out.contains("dating") && out.contains("at your terminal"),
        "{out}"
    );
    assert!(copy(&h, "one").unwrap().contains(LINE));
}

/// The daemon's log is the person's, so it says how many it dates.
#[test]
fn the_daemon_logs_how_many_copies_it_dates() {
    let (h, _p) = copied_before(&["one"]);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    until(
        "the dating said",
        || d.stderr().contains("dating 1 copy"),
        || d.stderr(),
    );
}
