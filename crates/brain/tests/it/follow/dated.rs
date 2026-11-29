//! A copy says when its memory was written, from the memory's own words, and no import or pass
//! dates it by the day it ran or the file's time.

use std::fs;

use serde_json::Value;

use super::{Projects, copy, follow};
use crate::{Home, changed_at, set_changed};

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
