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
            "--currency",
            "NZD",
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
    let mut m = Mcp::start(&h);
    let november = |m: &mut Mcp| {
        let (said, failed) = m.text("money", json!({"from": "2026-11"}));
        assert!(!failed, "{said}");
        let reply: Value = serde_json::from_str(&said).unwrap();
        (said, reply["months"].clone())
    };
    let flow = json!({"money_in": 125_000, "money_out": 8420 + 550 + 550 + 9215, "count": 5});
    let (said, months) = november(&mut m);
    let mut want = json!({"period": "2026-11", "currency": "NZD", "transfers": 0});
    want.as_object_mut()
        .unwrap()
        .extend(flow.as_object().unwrap().clone());
    let mut uncategorised = json!({"category": null});
    uncategorised
        .as_object_mut()
        .unwrap()
        .extend(flow.as_object().unwrap().clone());
    let mut shown = want.clone();
    shown["categories"] = json!([uncategorised]);
    assert_eq!(months, json!([shown]));
    // One grocer is too few to be shown alone: it is folded, with the next smallest, into other.
    grocer(&h);
    let (_, months) = november(&mut m);
    want["other"] = flow;
    assert_eq!(months, json!([want]));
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

/// The tool answers whole calendar months: a window of days or a week is refused, so no two
/// windows can be set to differ by one transaction.
#[test]
fn custom_window_is_refused() {
    let h = on();
    assert!(import(&h).status.success());
    let mut m = Mcp::start(&h);
    for args in [
        json!({"from": "2026-11-02", "to": "2026-11-03"}),
        json!({"from": "2026-11", "to": "2026-11-03"}),
        json!({"from": "2026-W45"}),
    ] {
        let (said, failed) = m.text("money", args.clone());
        assert!(
            failed && said.contains("not a whole month"),
            "{args}: {said}"
        );
        assert_eq!(holds(&said), Vec::<&str>::new());
    }
    for args in [json!({"days": 7}), json!({"week": "2026-W45"})] {
        let (said, failed) = m.text("money", args.clone());
        assert!(failed && said.contains("unknown field"), "{args}: {said}");
    }
}

#[test]
fn import_is_refused_until_the_yes() {
    let h = Home::new();
    h.init();
    let out = import(&h);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("money is off"), "{err}");
    // Where brain opens no window, on says it cannot ask, and stays off. A Mac opens one, and
    // `money_turns_on_only_with_the_yes_in_a_window` answers it there.
    if !cfg!(target_os = "macos") {
        let out = h.brain().args(["money", "on"]).output().unwrap();
        assert!(!out.status.success());
        assert!(!import(&h).status.success());
    }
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
