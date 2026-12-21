//! `brain money` and the `money` tool: an import says counts, the agent gets totals and counts
//! only, and no figure reaches a note, a log or any file but brain's own record.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Home;
use crate::mcp::Mcp;

/// Invented: no person, bank customer or account is in it.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brain-money/tests/fixtures")
        .join(name)
}

/// Words and figures of `mapped-everyday.csv` that must stay in brain's record.
const HELD_BACK: &[&str] = &[
    "EXAMPLE WIDGETS",
    "COFFEE CART",
    "SAMPLE GROCER",
    "1250.00",
    "1,250.00",
    "125000",
    "84.20",
    "8420",
    "92.15",
    "9215",
];

/// Set up, with money turned on as a yes in the window does.
fn on() -> Home {
    let h = Home::new();
    h.init();
    sql(
        &h,
        "INSERT INTO money_settings(key, value) VALUES ('money', 'on')",
    );
    h
}

fn sql(h: &Home, sql: &str) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(sql, [])
        .unwrap();
}

/// A rule the person set: groceries for what names a grocer.
fn grocer(h: &Home) {
    sql(
        h,
        "INSERT INTO money_rules(words, category) VALUES ('grocer', 'groceries')",
    );
}

fn import(h: &Home) -> std::process::Output {
    h.brain()
        .args(["money", "import"])
        .arg(fixture("mapped-everyday.csv"))
        .args([
            "--account",
            "everyday",
            "--date",
            "Date",
            "--amount",
            "Amount",
            "--description",
            "Description",
            "--date-format",
            "d/m/y",
        ])
        .output()
        .unwrap()
}

fn holds(text: &str) -> Vec<&'static str> {
    HELD_BACK
        .iter()
        .copied()
        .filter(|w| text.contains(w))
        .collect()
}

/// Every file under `dir`, but brain's own record and its copies.
fn files_outside_the_record(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(brain_index::files::BRAIN) || name == brain_index::files::BRAIN_COPIES {
            continue;
        }
        if path.is_dir() {
            files_outside_the_record(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[test]
fn no_figure_in_any_log_or_note() {
    let h = on();
    let out = import(&h);
    let (said, err) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{err}");
    assert_eq!(
        said.trim(),
        "money: 5 rows read, 5 added, 0 already held, 0 refused"
    );
    assert_eq!(holds(&said), Vec::<&str>::new());
    assert_eq!(holds(&err), Vec::<&str>::new());
    grocer(&h);
    let mut m = Mcp::start(&h);
    let (_, failed) = m.text("money", json!({}));
    assert!(!failed);
    drop(m);

    let mut found = Vec::new();
    files_outside_the_record(h.home.path(), &mut found);
    files_outside_the_record(h.vault.path(), &mut found);
    assert!(!found.is_empty());
    for path in found {
        let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
        assert_eq!(holds(&text), Vec::<&str>::new(), "{}", path.display());
    }
}

#[test]
fn ai_tool_returns_totals_not_lines() {
    let h = on();
    assert!(import(&h).status.success());
    grocer(&h);
    let mut m = Mcp::start(&h);
    let (said, failed) = m.text("money", json!({"from": "2026-11"}));
    assert!(!failed, "{said}");
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(
        reply["months"],
        json!([{
            "month": "2026-11", "in_cents": 125_000, "out_cents": 8420 + 550 + 550 + 9215,
            "count": 5,
            "categories": [
                {"category": null, "in_cents": 125_000, "out_cents": 550 + 550 + 9215, "count": 4},
                {"category": "groceries", "in_cents": 0, "out_cents": 8420, "count": 1},
            ],
        }])
    );
    for word in [
        "EXAMPLE",
        "COFFEE",
        "GROCER",
        "everyday",
        "description",
        "2026-11-02",
    ] {
        assert!(!said.contains(word), "{word}: {said}");
    }
    // An agent asking for lines is told so, not quietly given totals.
    let (said, failed) = m.text("money", json!({"lines": true}));
    assert!(failed && said.contains("unknown field `lines`"), "{said}");

    // Off, the tool says so and gives nothing.
    h.run(&["money", "off"]);
    let (said, failed) = m.text("money", json!({}));
    assert!(!failed);
    assert!(said.starts_with("money is off"), "{said}");
    assert_eq!(holds(&said), Vec::<&str>::new());
}

#[test]
fn import_is_refused_until_the_yes() {
    let h = Home::new();
    h.init();
    let out = import(&h);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("money is off"), "{err}");
    // No window here: on says it cannot ask, and stays off.
    let out = h.brain().args(["money", "on"]).output().unwrap();
    assert!(!out.status.success());
    assert!(!import(&h).status.success());
}

#[cfg(unix)]
#[test]
fn money_turns_on_only_with_the_yes_in_a_window() {
    use crate::clients::window::{shown, stub};
    let h = Home::new();
    h.init();
    let no = stub(&h, 1, 0);
    let said = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &no)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&said.stdout).trim(),
        "money: still off"
    );
    assert!(!import(&h).status.success());
    let yes = stub(&h, 0, 0);
    let said = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), "money: on");
    assert!(shown(&h)[0].starts_with("Let brain keep the transactions"));
    assert!(import(&h).status.success());
}
