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
        "money: everyday in NZD: 5 rows read, 5 added, 0 already held, 0 pending left out, 0 refused\n\
         Every date in this file would also read with its day and month swapped, which the file \
         cannot tell: check one against your bank. If it is the other way round, remove this \
         account and import it again with the other --date-format."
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

/// The month holds one payment in and four out: money in would be that one payment, so the
/// tool gives the net and the count alone, for the month and each bucket.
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
    let net = json!({"net": 125_000 - (8420 + 550 + 550 + 9215), "count": 5});
    let (said, months) = november(&mut m);
    let mut want = json!({"period": "2026-11", "currency": "NZD", "transfers": 0});
    want.as_object_mut()
        .unwrap()
        .extend(net.as_object().unwrap().clone());
    let mut uncategorised = json!({"category": null});
    uncategorised
        .as_object_mut()
        .unwrap()
        .extend(net.as_object().unwrap().clone());
    let mut shown = want.clone();
    shown["categories"] = json!([uncategorised]);
    assert_eq!(months, json!([shown]));
    // One grocer is too few to be shown alone: it is folded, with the next smallest, into other.
    grocer(&h);
    let (_, months) = november(&mut m);
    want["other"] = net;
    assert_eq!(months, json!([want]));
    for word in [
        "EXAMPLE",
        "COFFEE",
        "GROCER",
        "everyday",
        "description",
        "2026-11-02",
        "125000",
        "money_in",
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

/// `brain money import` with `args`, from a file of `text`.
fn import_text(h: &Home, text: &str, args: &[&str]) -> std::process::Output {
    let file = h.home.path().join("export.csv");
    fs::write(&file, text).unwrap();
    h.brain()
        .args(["money", "import"])
        .arg(&file)
        .args(args)
        .output()
        .unwrap()
}

fn amounts(h: &Home) -> Vec<i64> {
    let conn = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = conn
        .prepare("SELECT amount FROM money_transactions ORDER BY id")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Each flag of a mapping reaches the record as itself, and a mapping missing one is refused
/// with the flag to give.
#[test]
fn every_mapping_flag_reaches_the_record() {
    let h = on();
    let split = "Id,Day,Payee,Ref,Debit,Credit,Status\n\
                 A1,2026-11-02,COFFEE,CART,5.50,,Posted\n\
                 A2,2026-11-03,EXAMPLE,WIDGETS,,100.00,Posted\n\
                 A3,2026-11-04,HELD,,9.00,,PENDING\n";
    let full = [
        "--account",
        "Business",
        "--date",
        "Day",
        "--date-format",
        "y-m-d",
        "--debit",
        "Debit",
        "--credit",
        "Credit",
        "--description",
        "Payee,Ref",
        "--id",
        "Id",
        "--currency",
        "aud",
        "--pending",
        "Status=pending",
    ];
    for (left_out, says) in [
        ("--date", "--date"),
        ("--date-format", "--date-format"),
        ("--debit", "--amount"),
        ("--description", "--description"),
        ("--currency", "--currency"),
    ] {
        let at = full.iter().position(|f| *f == left_out).unwrap();
        let mut args = full.to_vec();
        args.drain(at..at + 2);
        let out = import_text(&h, split, &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains(says),
            "{left_out}: {err}"
        );
    }
    let out = import_text(&h, split, &full);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.starts_with("money: business in AUD: 3 rows read, 2 added, 0 already held, 1 pending left out, 0 refused"),
        "{said}"
    );
    assert_eq!(amounts(&h), [-550, 10_000]);
    let conn = rusqlite::Connection::open(h.store_db()).unwrap();
    let kept: (String, String, String, String) = conn
        .query_row(
            "SELECT account, currency, description, bank_id FROM money_transactions ORDER BY id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        kept,
        (
            "business".into(),
            "AUD".into(),
            "COFFEE CART".into(),
            "A1".into()
        )
    );
    // A card export: spending printed positive.
    let card = "Date,Details,Amount\n02/11/2026,COFFEE,5.50\n";
    let out = import_text(
        &h,
        card,
        &[
            "--account",
            "card",
            "--date",
            "Date",
            "--date-format",
            "d/m/y",
            "--amount",
            "Amount",
            "--spend-positive",
            "--description",
            "Details",
            "--currency",
            "NZD",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(amounts(&h), [-550, 10_000, -550]);
    // No account is no import.
    let out = import_text(&h, card, &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--account"));
}

#[test]
fn remove_takes_one_account_or_all() {
    let h = on();
    assert!(import(&h).status.success());
    let both = h
        .brain()
        .args(["money", "remove", "--account", "everyday", "--all"])
        .output()
        .unwrap();
    let neither = h.brain().args(["money", "remove"]).output().unwrap();
    for out in [both, neither] {
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("--account <label> or --all"));
    }
    assert_eq!(amounts(&h).len(), 5);
    let other = h
        .brain()
        .args(["money", "remove", "--account", "savings"])
        .output()
        .unwrap();
    assert!(other.status.success());
    assert_eq!(amounts(&h).len(), 5);
    let out = h
        .brain()
        .args(["money", "remove", "--account", "Everyday"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "money: 5 records removed, here and from brain's daily copies"
    );
    assert!(import(&h).status.success());
    let out = h
        .brain()
        .args(["money", "remove", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(amounts(&h), Vec::<i64>::new());
}

/// Nothing public names money until the slice that makes it public: not the help.
#[test]
fn money_is_not_in_the_help() {
    let h = Home::new();
    let out = h.brain().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && help.contains("hours"), "{help}");
    assert!(!help.to_lowercase().contains("money"), "{help}");
}
