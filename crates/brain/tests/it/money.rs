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

/// The same of `mapped-long.csv`, and the net the tool gives of it. These figures are too long for
/// an id, a time or a hash to hold one by chance.
const LONG_HELD_BACK: &[&str] = &[
    "EXAMPLE WIDGETS",
    "COFFEE CART",
    "SAMPLE GROCER",
    "95163728404.61",
    "95,163,728,404.61",
    "9516372840461",
    "73918264058.37",
    "73,918,264,058.37",
    "7391826405837",
    "62847391505.29",
    "62,847,391,505.29",
    "6284739150529",
    "41601927170.05",
    "41,601,927,170.05",
    "4160192717005",
];

/// Set up, with money turned on as a yes in the window does, and the assistant let read its
/// totals as a yes in its own window does.
fn on() -> Home {
    let h = kept_only();
    sql(
        &h,
        "INSERT INTO money_settings(key, value) VALUES ('assistant', 'on')",
    );
    h
}

/// Set up, with money turned on and no yes yet for the assistant.
fn kept_only() -> Home {
    let h = Home::new();
    h.init();
    sql(
        &h,
        "INSERT INTO money_settings(key, value) VALUES ('money', 'on')",
    );
    h
}

pub(crate) fn sql(h: &Home, sql: &str) {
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
    import_mapped(h, "mapped-everyday.csv")
}

fn import_mapped(h: &Home, name: &str) -> std::process::Output {
    h.brain()
        .args(["money", "import"])
        .arg(fixture(name))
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

/// Which of `LONG_HELD_BACK` a file's bytes hold, as text in any case or as SQLite stores a whole
/// number of their size: six bytes, the highest first.
fn long_held(bytes: &[u8]) -> Vec<&'static str> {
    let said = |word: &str| {
        bytes
            .windows(word.len())
            .any(|w| w.eq_ignore_ascii_case(word.as_bytes()))
    };
    let stored = |n: i64| bytes.windows(6).any(|w| w == &n.to_be_bytes()[2..]);
    LONG_HELD_BACK
        .iter()
        .copied()
        .filter(|word| said(word) || word.parse().is_ok_and(|n: i64| stored(n) || stored(-n)))
        .collect()
}

#[test]
fn a_figure_is_found_in_a_table_and_in_a_log() {
    // Outside these a whole number, or its negative, is not six bytes in SQLite.
    let six_bytes = (1_i64 << 31) + 1..1 << 47;
    for n in LONG_HELD_BACK.iter().filter_map(|w| w.parse().ok()) {
        assert!(six_bytes.contains(&n), "{n}");
    }
    let dir = tempfile::tempdir().unwrap();
    let table = |name: &str, value: &dyn rusqlite::ToSql| {
        let path = dir.path().join(name);
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t(v)").unwrap();
        conn.execute("INSERT INTO t VALUES (?1)", [value]).unwrap();
        drop(conn);
        long_held(&fs::read(path).unwrap())
    };
    assert_eq!(table("in.db", &9_516_372_840_461_i64), ["9516372840461"]);
    assert_eq!(table("out.db", &-7_391_826_405_837_i64), ["7391826405837"]);
    assert_eq!(
        table("text.db", &r#"{"net":-6284739150529}"#),
        ["6284739150529"]
    );
    assert_eq!(long_held(b"paid 73918264058.37 to"), ["73918264058.37"]);
    assert_eq!(long_held(b"invoice example widgets"), ["EXAMPLE WIDGETS"]);
    assert_eq!(
        long_held(b"paid 73,918,264,058.37 to"),
        ["73,918,264,058.37"]
    );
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
    let out = import_mapped(&h, "mapped-long.csv");
    let (said, err) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{err}");
    assert_eq!(
        said.trim(),
        "money: everyday in NZD: 5 rows read, 5 added, 0 already held, 0 pending left out, 0 refused\n\
         Every date in this file would also read with the month first, which the file cannot \
         tell: check one against your bank. brain reads the day before the month, or the year \
         first, only, so a file with the month first cannot be imported yet. If this one is, \
         brain money remove --account=everyday takes it out, and with it everything held \
         for that account, so import its other files again after."
    );
    assert_eq!(long_held(&out.stdout), Vec::<&str>::new());
    assert_eq!(long_held(&out.stderr), Vec::<&str>::new());
    grocer(&h);
    let mut m = Mcp::start(&h);
    let (said, failed) = m.text("money", json!({}));
    assert!(!failed);
    assert_eq!(long_held(said.as_bytes()), ["4160192717005"]);
    drop(m);

    let record: Vec<u8> = ["", "-wal"]
        .iter()
        .flat_map(|end| fs::read(format!("{}{end}", h.store_db().display())).unwrap_or_default())
        .collect();
    let kept = long_held(&record);
    for cents in ["9516372840461", "7391826405837", "6284739150529"] {
        assert!(kept.contains(&cents), "{cents} is not in the record");
    }

    let mut found = Vec::new();
    files_outside_the_record(h.home.path(), &mut found);
    files_outside_the_record(h.vault.path(), &mut found);
    assert!(!found.is_empty());
    for path in found {
        let bytes = fs::read(&path).unwrap();
        assert_eq!(long_held(&bytes), Vec::<&str>::new(), "{}", path.display());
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
    // The test home opens no window, so on says it cannot ask, and stays off.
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
        "money: nothing changed"
    );
    assert!(!import(&h).status.success());
    let yes = stub(&h, 0, 0);
    let said = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&said.stdout).trim(),
        "money: on\nYour assistant cannot read money totals until you say yes to that too \
         (brain money assistant on); a session already open may need a restart to see the \
         money tool."
    );
    assert!(shown(&h)[0].starts_with("Let brain keep the transactions"));
    assert!(import(&h).status.success());
}

/// The two windows: what is typed, what is on before each, and what its yes turns on.
#[cfg(unix)]
const WINDOWS: [(&[&str], &str, &str); 2] = [
    (&["money", "on"], "no-such-key", "money"),
    (&["money", "assistant", "on"], "money", "assistant"),
];

/// Turns `key` on as its yes does.
#[cfg(unix)]
fn turn_on(h: &Home, key: &str) {
    sql(
        h,
        &format!("INSERT INTO money_settings(key, value) VALUES ('{key}', 'on')"),
    );
}

/// A no changes nothing: what was turned on while the window was open stays on.
#[cfg(unix)]
#[test]
fn a_no_leaves_a_yes_given_meanwhile() {
    use crate::clients::window::{held, shown};
    use crate::daemon::until;
    for (args, before, key) in WINDOWS {
        let h = Home::new();
        h.init();
        turn_on(&h, before);
        let (no, release) = held(&h, 1);
        let mut asking = h.brain();
        asking.args(args).env("BRAIN_TEST_DIALOG", &no);
        let asking = std::thread::spawn(move || asking.output().unwrap());
        until("the window", || shown(&h).len() == 1, String::new);
        turn_on(&h, key);
        fs::write(&release, "").unwrap();
        let out = asking.join().unwrap();
        assert!(out.status.success(), "{out:?}");
        let kept: String = rusqlite::Connection::open(h.store_db())
            .unwrap()
            .query_row(
                "SELECT value FROM money_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, "on", "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "money: nothing changed"
        );
    }
}

/// A no writes in no copy, so one that cannot be written does not make it fail.
#[cfg(unix)]
#[test]
fn a_no_asks_nothing_of_a_copy() {
    use crate::clients::window::stub;
    use brain_index::files;
    for (args, before, _) in WINDOWS {
        let h = Home::new();
        h.init();
        turn_on(&h, before);
        let copies = h.home.path().join("data").join(files::BRAIN_COPIES);
        fs::create_dir_all(&copies).unwrap();
        let copy = copies.join("1.2026-11-30.db");
        sql(&h, &format!("VACUUM INTO '{}'", copy.display()));
        let lock = rusqlite::Connection::open(&copy).unwrap();
        lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let no = stub(&h, 1, 0);
        let out = h
            .brain()
            .args(args)
            .env("BRAIN_TEST_DIALOG", &no)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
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
    let split = "Id,Day,\"Payee, printed\",Ref,Debit,Credit,Status\n\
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
        "Payee, printed",
        "--description",
        "Ref",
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
        let mut args = full.to_vec();
        while let Some(at) = args.iter().position(|f| *f == left_out) {
            args.drain(at..at + 2);
        }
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
        "money: 5 records removed, here and from brain's daily copies\n\
         What an assistant said about a total is not removed: with transcripts on, it stays in \
         that session's record until you take it out with brain transcripts delete --from <day> \
         --to <day>, which says what it would take until --apply."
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

/// A removal that a copy kept from being done, run again once the copy is mended, says what every
/// removal says, though it finds no record left here.
#[test]
fn a_removal_run_again_says_what_it_does_not_remove() {
    use brain_index::files;
    let h = on();
    assert!(import(&h).status.success());
    let copies = h.home.path().join("data").join(files::BRAIN_COPIES);
    fs::create_dir_all(&copies).unwrap();
    let copy = copies.join("1.2026-11-30.db");
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    let remove = || {
        h.brain()
            .args(["money", "remove", "--all"])
            .output()
            .unwrap()
    };
    let lock = rusqlite::Connection::open(&copy).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let out = remove();
    assert!(!out.status.success(), "{out:?}");
    drop(lock);
    let out = remove();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(said.starts_with("money: 0 records removed"), "{said}");
    assert!(
        said.contains("What an assistant said about a total is not removed"),
        "{said}"
    );
}

/// A daily copy a cut run left half made goes with a removal.
#[test]
fn a_removal_takes_a_half_made_copy_away() {
    use brain_index::files;
    let h = on();
    assert!(import(&h).status.success());
    let copies = h.home.path().join("data").join(files::BRAIN_COPIES);
    fs::create_dir_all(&copies).unwrap();
    let half = copies.join("1.2026-11-30.db.tmp.999");
    fs::write(&half, "half").unwrap();
    h.run(&["money", "remove", "--all"]);
    assert!(!half.exists());
}

const HALF_MADE: &str = "1.2026-11-30.db.tmp.999";

/// How an off that misses a copy begins, money's or the assistant's.
const MISSED: &str = "brain: it is off here, but a copy or kept store could not be checked or changed and may still say on; run this again to finish: ";

/// Where a half made copy of `h` is; a folder there cannot be deleted as one.
fn half_made(h: &Home) -> PathBuf {
    let copies = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::BRAIN_COPIES);
    copies.join(HALF_MADE)
}

/// One that cannot be deleted is named, with what to do, as a copy that cannot be cleaned is.
#[test]
fn a_half_made_copy_that_stays_is_named() {
    let h = on();
    fs::create_dir_all(half_made(&h)).unwrap();
    let out = h
        .brain()
        .args(["money", "remove", "--all"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        said.contains(HALF_MADE) && said.contains("make it and its folder readable and writable"),
        "{said}"
    );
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

fn money_tool(m: &mut Mcp) -> Option<Value> {
    let listed = m.request("tools/list", json!({}));
    listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "money")
        .cloned()
}

/// No rule can be set in this release, so a transfer between the person's own accounts is
/// counted as what it looks like: the tool and its reply say so, not that it is left out.
#[test]
fn the_tool_says_an_unmarked_transfer_is_counted() {
    let h = on();
    assert!(import(&h).status.success());
    let mut m = Mcp::start(&h);
    let said = "transfer between the person's own accounts counts as money in and out until a rule of theirs marks it; transfers counts the marked ones";
    let tool = money_tool(&mut m).unwrap();
    let description = tool["description"].as_str().unwrap();
    assert!(description.contains(said), "{description}");
    assert!(
        description.contains("may give only the net and the count"),
        "{description}"
    );
    let (reply, failed) = m.text("money", json!({}));
    assert!(!failed, "{reply}");
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert!(reply["amounts"].as_str().unwrap().contains(said), "{reply}");
}

/// `--spend-positive` names how a mapping reads its amount, so alone it is refused for the
/// columns it lacks, never ignored while a kept mapping reads the file as signed.
#[test]
fn spend_positive_alone_is_refused() {
    let h = on();
    assert!(import(&h).status.success());
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(fixture("mapped-everyday.csv"))
        .args(["--account", "everyday", "--spend-positive"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("--description"),
        "{err}"
    );
}

/// The warning on a file that reads both ways names only what brain has: no other date
/// format, and how to undo the import.
#[test]
fn the_both_ways_reply_names_only_what_exists() {
    let h = on();
    let out = import(&h);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("a file with the month first cannot be imported yet"),
        "{said}"
    );
    assert!(
        said.contains("brain money remove --account=everyday"),
        "{said}"
    );
    assert!(!said.contains("--date-format"), "{said}");
    let file = h.home.path().join("month-first.csv");
    fs::write(&file, "Date,Description,Amount\n04/15/2026,A,-1.00\n").unwrap();
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(&file)
        .args([
            "--account",
            "other",
            "--date",
            "Date",
            "--date-format",
            "d/m/y",
        ])
        .args(["--amount", "Amount", "--description", "Description"])
        .args(["--currency", "NZD"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("cannot be imported yet") && !err.contains("--date-format"),
        "{err}"
    );
}

/// Money is named to an assistant only once the person has turned it on and let the assistant
/// read its totals, and the off reply does not name the command that turns it on.
#[test]
fn the_money_tool_is_listed_only_while_money_and_the_assistant_are_on() {
    let h = Home::new();
    h.init();
    let mut m = Mcp::start(&h);
    assert_eq!(money_tool(&mut m), None);
    let (said, failed) = m.text("money", json!({}));
    assert!(!failed && said.starts_with("money is off"), "{said}");
    assert!(!said.contains("brain money"), "{said}");
    sql(
        &h,
        "INSERT INTO money_settings(key, value) VALUES ('money', 'on'), ('assistant', 'on')",
    );
    let tool = money_tool(&mut m).unwrap();
    assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    assert_eq!(tool["annotations"]["destructiveHint"], false, "{tool}");
    h.run(&["money", "off"]);
    assert_eq!(money_tool(&mut m), None);
}

/// A month too small to show is named, by period and currency, with no figure or count.
#[test]
fn a_month_left_out_is_named() {
    let h = on();
    assert!(import(&h).status.success());
    let file = h.home.path().join("december.csv");
    fs::write(
        &file,
        "Date,Description,Amount,Balance\n02/12/2026,SAMPLE GROCER KINGSLAND,-61.00,1.00\n",
    )
    .unwrap();
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(&file)
        .args(["--account", "everyday"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut m = Mcp::start(&h);
    let (said, failed) = m.text("money", json!({}));
    assert!(!failed, "{said}");
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(reply["left_out"], json!(["2026-12 NZD"]));
    assert_eq!(reply["months"].as_array().unwrap().len(), 1);
    assert!(!said.contains("6100") && !said.contains("61.00"), "{said}");
}

/// Flags that contradict each other, or name a pending mark by half, are refused.
#[test]
fn a_mapping_that_contradicts_itself_is_refused() {
    let h = on();
    let base = [
        "--account",
        "everyday",
        "--date",
        "Date",
        "--date-format",
        "d/m/y",
        "--description",
        "Description",
        "--currency",
        "NZD",
    ];
    for (extra, says) in [
        (
            &[
                "--spend-positive",
                "--debit",
                "Amount",
                "--credit",
                "Balance",
            ][..],
            "--amount",
        ),
        (
            &["--amount", "Amount", "--pending", "Status"][..],
            "Status=Pending",
        ),
        (
            &["--amount", "Amount", "--pending", "Balance= "][..],
            "Status=Pending",
        ),
    ] {
        let out = h
            .brain()
            .args(["money", "import"])
            .arg(fixture("mapped-everyday.csv"))
            .args(base)
            .args(extra)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains(says),
            "{extra:?}: {err}"
        );
    }
    let conn = rusqlite::Connection::open(h.store_db()).unwrap();
    let held: i64 = conn
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
}

/// While another brain process reads the live log, a removal says its pages are still in
/// brain's files, every time, even when it removed nothing.
#[test]
fn a_removal_says_when_the_log_is_still_held() {
    let h = on();
    assert!(import(&h).status.success());
    let reader = rusqlite::Connection::open(h.store_db()).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    for removed in [5, 0] {
        let out = h
            .brain()
            .args(["money", "remove", "--account", "everyday"])
            .env("BRAIN_TEST_BUSY_MS", "100")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            said.starts_with(&format!("money: {removed} records removed"))
                && said.contains(
                    "Old pages of removed records may still be in brain's files while another \
                     brain process reads them; run this again in a minute."
                ),
            "{said}"
        );
    }
}

/// The advice that removes an account says it removes all of it, and names a label that holds
/// a space so that it can be typed back.
#[test]
fn the_undo_advice_says_it_removes_the_whole_account() {
    let h = on();
    let mapping = [
        "--date",
        "Date",
        "--date-format",
        "d/m/y",
        "--amount",
        "Amount",
        "--description",
        "Description",
        "--currency",
        "NZD",
    ];
    let named = |extra: &[&str]| {
        let mut args = vec!["--account", "joint savings"];
        args.extend(mapping);
        args.extend(extra);
        args.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(fixture("mapped-everyday.csv"))
        .args(named(&[]))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(
            "brain money remove --account='joint savings' takes it out, and with it \
             everything held for that account"
        ),
        "{said}"
    );
    // The same layout read another way, and another layout over its days: both name it quoted.
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(fixture("mapped-everyday.csv"))
        .args(named(&["--spend-positive"]))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("--account='joint savings'), which removes everything it holds"),
        "{err}"
    );
    let file = h.home.path().join("other.csv");
    fs::write(&file, "Posted,Payee,Amount\n05/11/2026,FUEL,-1.00\n").unwrap();
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(&file)
        .args(["--account", "joint savings", "--date", "Posted"])
        .args(["--date-format", "d/m/y", "--amount", "Amount"])
        .args(["--description", "Payee", "--currency", "NZD"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("(brain money remove --account='joint savings')"),
        "{err}"
    );
}

/// `n` rows of a table `n`, their column `i` from 0.
fn counted(n: u32) -> String {
    format!("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < {n} - 1)")
}

/// `each` rules, a category to each, and 3 purchases of each in each of `months` months from
/// `first`, in each of `currencies`.
fn fill(h: &Home, first: &str, months: u32, each: u32, currencies: &[&str]) {
    sql(h, "DELETE FROM money_rules");
    sql(
        h,
        &format!(
            "INSERT INTO money_rules(words, category)
             {} SELECT 'shop' || i, 'category number ' || i FROM n",
            counted(each)
        ),
    );
    for currency in currencies {
        sql(
            h,
            &format!(
                "INSERT INTO money_transactions(account, day, currency, amount, description,
                 matched, layout, imported_ms)
                 {} SELECT 'everyday', date('{first}', '+' || (i / {each} / 3) || ' months'),
                 '{currency}', -100, 'shop' || (i % {each}), 'shop' || (i % {each}), 'l', 0 FROM n",
                counted(months * each * 3)
            ),
        );
    }
}

/// The money tool's reply to `args`, inside the limit of every tool that lists.
fn totals(h: &Home, args: Value) -> Value {
    let (text, failed) = Mcp::start(h).text("money", args);
    assert!(!failed && text.len() <= 32_000, "{} bytes", text.len());
    serde_json::from_str(&text).unwrap()
}

/// The months of a reply, each once whatever currencies it is in.
fn periods(said: &Value) -> Vec<&str> {
    let mut periods: Vec<&str> = (said["months"].as_array().unwrap().iter())
        .map(|m| m["period"].as_str().unwrap())
        .collect();
    periods.dedup();
    periods
}

/// The remove command an import names works typed, for any label; a plain one is typed as it is.
#[cfg(unix)]
#[test]
fn the_undo_command_works_for_any_label() {
    let h = on();
    for (label, plain) in [
        ("everyday", true),
        ("-spare", true),
        ("joint savings", false),
        ("-joint's \"$home\" `x`", false),
    ] {
        let out = h
            .brain()
            .args(["money", "import"])
            .arg(fixture("mapped-everyday.csv"))
            .arg(format!("--account={label}"))
            .args(["--date", "Date", "--date-format", "d/m/y"])
            .args(["--amount", "Amount", "--description", "Description"])
            .args(["--currency", "NZD"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let (_, rest) = said.split_once("brain money remove ").expect(&said);
        let (typed, _) = rest.split_once(" takes it out").expect(&said);
        assert_eq!(typed == format!("--account={label}"), plain, "{typed}");
        let read = std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s\n' {typed}")])
            .output()
            .unwrap();
        let arg = String::from_utf8(read.stdout).unwrap();
        let removed = h.run(&["money", "remove", arg.trim_end()]);
        assert!(removed.starts_with("money: 5 records removed"), "{removed}");
    }
}

/// The reply keeps to the limit of every tool that lists: the newest whole months that fit, and
/// how many older ones it left out, which `from` and `to` then ask for. A month is whole in every
/// currency it holds, and counts once.
#[test]
fn the_reply_keeps_the_newest_months_that_fit() {
    let h = on();
    fill(&h, "2021-01-05", 60, 40, &["AUD", "NZD"]);
    let said = totals(&h, json!({}));
    let months = periods(&said);
    assert_eq!(months.last().unwrap(), &"2025-12");
    assert!(months.len() > 3 && months.is_sorted(), "{months:?}");
    let all = said["months"].as_array().unwrap();
    assert_eq!(all.len(), 2 * months.len(), "a month in one currency only");
    for month in all {
        assert_eq!(month["categories"].as_array().unwrap().len(), 40);
    }
    let left = 60 - months.len();
    assert_eq!(
        said["older"],
        format!("{left} older months did not fit in this reply: ask for them with from and to")
    );
    // A month asked for that fits says nothing of others.
    let said = totals(&h, json!({"from": "2021-01", "to": "2021-02"}));
    assert_eq!(periods(&said), ["2021-01", "2021-02"]);
    assert_eq!(said["older"], Value::Null);
}

/// One month left out is said in the singular.
#[test]
fn one_older_month_is_one_month() {
    let h = on();
    fill(&h, "2025-11-05", 2, 220, &["NZD"]);
    let said = totals(&h, json!({}));
    assert_eq!(periods(&said), ["2025-12"]);
    assert_eq!(
        said["older"],
        "1 older month did not fit in this reply: ask for it with from and to"
    );
}

/// A month too long for any one reply is named as that, and keeps no other from being given.
#[test]
fn a_month_too_long_for_one_reply_is_named() {
    let h = on();
    fill(&h, "2025-12-05", 1, 500, &["NZD"]);
    let few = "INSERT INTO money_transactions(account, day, currency, amount, description, matched,
               layout, imported_ms) VALUES ('everyday', '2025-11-05', 'NZD', -100, 'x', 'x', 'l', 0)";
    (0..3).for_each(|_| sql(&h, few));
    let said = totals(&h, json!({}));
    assert_eq!(periods(&said), ["2025-11"]);
    assert_eq!(said["older"], Value::Null);
    let long =
        "too long for one reply, so not given: 2025-12; ask for other months with from and to";
    assert_eq!(said["too_long"], long);
    let said = totals(&h, json!({"from": "2025-12"}));
    assert_eq!(said["too_long"], long);
}

/// A window that ends before it starts is refused with both months, not answered as empty.
#[test]
fn a_from_later_than_its_to_is_refused() {
    let h = on();
    let args = json!({"from": "2026-05", "to": "2026-03"});
    let (said, failed) = Mcp::start(&h).text("money", args);
    assert!(failed, "{said}");
    assert!(
        said.contains("2026-05") && said.contains("2026-03"),
        "{said}"
    );
}

/// Money and the assistant turned on before the data folder was a synced one: turning either on
/// again says so, that money is still on, and the command that takes the records out, which does.
#[cfg(unix)]
#[test]
fn a_yes_already_given_says_a_folder_is_synced_now() {
    let h = on();
    assert!(import(&h).status.success());
    let home = synced(&h);
    for args in [&["money", "on"][..], &["money", "assistant", "on"]] {
        let out = h
            .brain()
            .env("BRAIN_HOME", &home)
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && said.contains("Dropbox"), "{out:?}");
        assert!(
            said.contains("Money is still on") && said.contains("any records you imported"),
            "{said}"
        );
        // Moved first, brain would look for the records in the new folder.
        let at = |words: &str| {
            said.find(words)
                .unwrap_or_else(|| panic!("{words}: {said}"))
        };
        assert!(
            at("brain money remove --all") < at("set BRAIN_HOME"),
            "{said}"
        );
    }
    let out = h
        .brain()
        .env("BRAIN_HOME", &home)
        .args(["money", "remove", "--all"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(amounts(&h), Vec::<i64>::new());
}

/// brain has no command that shows transaction lines yet: neither the tool nor its reply sends
/// the person to one.
#[test]
fn the_tool_names_no_way_to_read_lines_before_there_is_one() {
    let h = on();
    assert!(import(&h).status.success());
    let mut m = Mcp::start(&h);
    let said = "brain shows no transaction lines yet; they are in the person's own bank export";
    let tool = money_tool(&mut m).unwrap();
    let description = tool["description"].as_str().unwrap();
    let (reply, failed) = m.text("money", json!({}));
    assert!(!failed, "{reply}");
    for text in [description, reply.as_str()] {
        assert!(text.contains(said) && !text.contains("terminal"), "{text}");
    }
}

/// The question that turns money on keeps records on this computer and says nothing of an
/// assistant; the assistant's own question says where its totals go.
#[cfg(unix)]
#[test]
fn the_money_question_names_no_assistant() {
    use crate::clients::window::{shown, stub};
    let h = Home::new();
    h.init();
    let yes = stub(&h, 0, 0);
    let out = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = h
        .brain()
        .args(["money", "assistant", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert!(out.status.success());
    let asked = shown(&h);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(
        !asked[0].to_lowercase().contains("assistant"),
        "{}",
        asked[0]
    );
    assert!(
        asked[1].contains("goes to the company behind that assistant"),
        "{}",
        asked[1]
    );
}

/// The yes to money keeps records and nothing more: the tool is not listed and gives no total
/// until the assistant's own yes, a no in its window changes nothing, and only a yes opens it.
#[cfg(unix)]
#[test]
fn the_assistant_reads_no_total_without_its_own_yes() {
    use crate::clients::window::stub;
    let h = kept_only();
    assert!(import(&h).status.success());
    let mut m = Mcp::start(&h);
    let closed = |m: &mut Mcp| {
        assert_eq!(money_tool(m), None);
        let (said, failed) = m.text("money", json!({}));
        assert!(!failed && said.contains("not for an assistant"), "{said}");
        assert_eq!(holds(&said), Vec::<&str>::new());
        assert!(!said.contains("months"), "{said}");
    };
    closed(&mut m);
    let no = stub(&h, 1, 0);
    let out = h
        .brain()
        .args(["money", "assistant", "on"])
        .env("BRAIN_TEST_DIALOG", &no)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "money: nothing changed"
    );
    closed(&mut m);
    let yes = stub(&h, 0, 0);
    let out = h
        .brain()
        .args(["money", "assistant", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(money_tool(&mut m).is_some());
    let (said, failed) = m.text("money", json!({}));
    assert!(!failed && said.contains("\"months\""), "{said}");
    h.run(&["money", "assistant", "off"]);
    closed(&mut m);
}

/// Money off takes the assistant's yes with it: money on again keeps records, and the
/// assistant waits for a yes of its own; asked while money is off, it is refused.
#[cfg(unix)]
#[test]
fn the_assistant_yes_ends_with_money_off() {
    use crate::clients::window::stub;
    let h = on();
    assert!(import(&h).status.success());
    h.run(&["money", "off"]);
    let yes = stub(&h, 0, 0);
    let out = h
        .brain()
        .args(["money", "assistant", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("only once money is on"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("Your assistant cannot read money totals until you say yes to that too"),
        "{said}"
    );
    let mut m = Mcp::start(&h);
    assert_eq!(money_tool(&mut m), None);
    let (said, _) = m.text("money", json!({}));
    assert!(said.contains("not for an assistant"), "{said}");
}

/// A copy taken while the assistant could read totals is restored with it off: the no reaches
/// every daily copy.
#[test]
fn a_restored_copy_never_turns_the_assistant_on() {
    use brain_index::files;
    let h = on();
    assert!(import(&h).status.success());
    let data = h.home.path().join("data");
    let store = data.join(files::BRAIN);
    fs::create_dir_all(data.join(files::BRAIN_COPIES)).unwrap();
    let copy = data.join(files::BRAIN_COPIES).join("1.2026-11-30.db");
    rusqlite::Connection::open(&store)
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    h.run(&["money", "assistant", "off"]);
    // The record brought back is off without this too, since the lost one is gone.
    let copied: String = rusqlite::Connection::open(&copy)
        .unwrap()
        .query_row(
            "SELECT value FROM money_settings WHERE key = 'assistant'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(copied, "off");
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", store.display()));
    }
    let out = h.brain().args(["index"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("restored"), "{said}");
    let assistant: String = rusqlite::Connection::open(&store)
        .unwrap()
        .query_row(
            "SELECT value FROM money_settings WHERE key = 'assistant'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(assistant, "off");
    let mut m = Mcp::start(&h);
    assert_eq!(money_tool(&mut m), None);
}

/// What is left of a lost record.
enum Lost {
    /// Set aside, once this was run on it.
    Told(&'static str),
    /// Set aside, and no database.
    Unreadable,
    Gone,
}

/// `h` with its record lost and brought back by `brain index` from a daily copy of it as it is
/// here, with the copy of the fences beside the words whole or that file `cache` lost too.
fn brought_back(h: Home, lost: Lost, cache: bool) -> Home {
    use brain_index::files;
    let data = h.home.path().join("data");
    let copies = data.join(files::BRAIN_COPIES);
    fs::create_dir_all(&copies).unwrap();
    let copy = copies.join("1.2026-11-30.db");
    sql(&h, &format!("VACUUM INTO '{}'", copy.display()));
    let told = if let Lost::Told(sql) = lost { sql } else { "" };
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store
        .execute_batch(&format!(
            "INSERT INTO settings(key, value) VALUES ('hours', 'off');
             INSERT INTO session_skips(folder) VALUES ('/work/shed');
             {told}
             PRAGMA wal_checkpoint(TRUNCATE);"
        ))
        .unwrap();
    drop(store);
    let aside = data.join(format!("{}.unreadable-1700000000", files::BRAIN));
    match lost {
        Lost::Told(_) => fs::rename(h.store_db(), aside).unwrap(),
        Lost::Unreadable => fs::write(aside, "not a database ".repeat(400)).unwrap(),
        Lost::Gone => {}
    }
    let lose = |file: &Path| {
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{end}", file.display()));
        }
    };
    lose(&h.store_db());
    if !cache {
        lose(&data.join(files::CACHE));
    }
    let out = h.brain().args(["index"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("restored"), "{said}");
    h
}

/// What the record of `h` says of `key`.
fn says(h: &Home, key: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = conn
        .prepare(
            "SELECT value FROM (SELECT key, value FROM money_settings
             UNION ALL SELECT key, value FROM settings
             UNION ALL SELECT 'skips', folder FROM session_skips
             UNION ALL SELECT key, value FROM session_meta WHERE key = 'paused')
             WHERE key = ?1",
        )
        .unwrap();
    let rows = st.query_map([key], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// An off in the lost record holds in the one brought back from a copy that says on:
/// money's with the assistant's, and the assistant's alone. With no off there, a yes stays.
#[test]
fn a_lost_off_is_in_the_record_brought_back() {
    for (lost, money, assistant) in [
        ("UPDATE money_settings SET value = 'off';", "off", "off"),
        (
            "UPDATE money_settings SET value = 'off' WHERE key = 'money';",
            "off",
            "on",
        ),
        (
            "UPDATE money_settings SET value = 'off' WHERE key = 'assistant';",
            "on",
            "off",
        ),
        ("DELETE FROM money_settings;", "on", "on"),
        ("", "on", "on"),
    ] {
        let kept = brought_back(on(), Lost::Told(lost), false);
        assert_eq!(says(&kept, "money"), [money], "{lost}");
        assert_eq!(says(&kept, "assistant"), [assistant], "{lost}");
        assert_eq!(says(&kept, "hours"), ["off"], "{lost}");
        assert_eq!(says(&kept, "paused"), Vec::<String>::new(), "{lost}");
    }
}

/// Where the lost record does not say whether money was on, money and the assistant come back off,
/// though the copy says on and past sessions have a whole copy of their fences.
#[test]
fn money_comes_back_off_where_the_lost_record_does_not_say() {
    let off = || vec!["off".to_string()];
    let mut still_on = Vec::new();
    for (lost, case) in [
        (
            Lost::Told("DROP TABLE money_settings; CREATE TABLE money_settings(other TEXT);"),
            "its table does not read",
        ),
        (Lost::Unreadable, "it does not read"),
        (Lost::Gone, "it is gone"),
    ] {
        let kept = brought_back(on(), lost, true);
        // The copy of the fences beside the words was whole, so nothing is paused.
        assert_eq!(says(&kept, "paused"), Vec::<String>::new(), "{case}");
        if (says(&kept, "money"), says(&kept, "assistant")) != (off(), off()) {
            still_on.push(case);
        }
    }
    assert_eq!(still_on, Vec::<&str>::new());
    let kept = brought_back(on(), Lost::Told(""), true);
    assert_eq!(says(&kept, "money"), ["on"]);
    assert_eq!(says(&kept, "assistant"), ["on"]);
}

/// How often status, and a session's start, say that money is off, each asked twice.
fn told(h: &Home) -> (usize, usize) {
    let said = |text: String| text.matches("Money is off:").count();
    let status = (0..2).map(|_| said(h.run(&["status"]))).sum();
    let start = || {
        let hook = json!({"cwd": h.vault.path(), "session_id": "s", "source": "startup"});
        let out = h
            .brain()
            .args(["hook", "session-start"])
            .write_stdin(hook.to_string())
            .output()
            .unwrap();
        said(String::from_utf8(out.stdout).unwrap())
    };
    (status, start() + start())
}

/// Money that comes back off is said once at each door.
#[test]
fn money_brought_back_off_is_said_once_at_each_door() {
    let h = brought_back(on(), Lost::Gone, true);
    assert_eq!(told(&h), (1, 1));
}

/// Nothing is said where no yes ended: money that was never on, or was off, and a lost record
/// that reads whole.
#[test]
fn money_that_did_not_change_is_not_said() {
    let never = Home::new();
    never.init();
    let off = on();
    sql(&off, "UPDATE money_settings SET value = 'off'");
    for (h, lost) in [
        (never, Lost::Gone),
        (off, Lost::Unreadable),
        (on(), Lost::Told("")),
    ] {
        assert_eq!(told(&brought_back(h, lost, true)), (0, 0));
    }
}

/// A yes takes the notice back at a door that has not said it, and what was imported is there.
#[cfg(unix)]
#[test]
fn a_new_yes_takes_the_notice_back() {
    use crate::clients::window::stub;
    let h = on();
    assert!(import(&h).status.success());
    let h = brought_back(h, Lost::Gone, true);
    assert_eq!(amounts(&h).len(), 5);
    let yes = stub(&h, 0, 0);
    let out = h
        .brain()
        .args(["money", "on"])
        .env("BRAIN_TEST_DIALOG", &yes)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(told(&h), (0, 0));
}

/// So does money that is on already when it is turned on again, and an off, which is an answer too.
#[test]
fn a_later_answer_takes_the_notice_back() {
    for (switch, answer) in [("on", "on"), ("off", "off")] {
        let h = brought_back(on(), Lost::Gone, true);
        sql(&h, &format!("UPDATE money_settings SET value = '{switch}'"));
        h.run(&["money", answer]);
        assert_eq!(told(&h), (0, 0), "{answer}");
    }
}

/// `h` with its data folder inside a synced one, by a link: that folder, to name as `BRAIN_HOME`.
#[cfg(unix)]
fn synced(h: &Home) -> PathBuf {
    let dropbox = h.user.path().join("Dropbox");
    fs::create_dir(&dropbox).unwrap();
    std::os::unix::fs::symlink(h.home.path(), dropbox.join("brain")).unwrap();
    dropbox.join("brain")
}

/// An import, and turning on money that is off, say how to take held records out of a folder that
/// is synced now; with no record held, every door says only to move brain.
#[cfg(unix)]
#[test]
fn held_records_in_a_folder_synced_now_are_said_at_an_import_and_at_a_new_yes() {
    let h = kept_only();
    assert!(import(&h).status.success());
    let home = synced(&h);
    let said = |args: &[&str]| {
        let out = h
            .brain()
            .env("BRAIN_HOME", &home)
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let import = ["money", "import", "not there.csv", "--account", "everyday"];
    let bare = "brain's data folder is inside Dropbox, which is synced off this computer: money \
                records stay on it, so set BRAIN_HOME to a folder outside it\n";
    let held = |state: &str| {
        format!(
            "brain: Money is {state}, and any records you imported are in a synced folder now. \
             First run brain money remove --all, which takes them out of brain's files there, \
             though the sync service may keep older versions of its own. Then move brain: {bare}"
        )
    };
    assert_eq!(said(&import), held("still on"));
    sql(&h, "UPDATE money_settings SET value = 'off'");
    assert_eq!(said(&["money", "on"]), held("off"));
    h.run(&["money", "remove", "--all"]);
    assert_eq!(said(&["money", "on"]), format!("brain: {bare}"));
    sql(&h, "UPDATE money_settings SET value = 'on'");
    for args in [&import[..], &["money", "on"], &["money", "assistant", "on"]] {
        assert_eq!(said(args), format!("brain: {bare}"), "{args:?}");
    }
}

/// An answer whose notice cannot be taken back says first what money is, then what failed.
#[test]
fn a_notice_that_stays_is_said_after_what_money_is() {
    let h = on();
    assert!(import(&h).status.success());
    let h = brought_back(h, Lost::Gone, true);
    sql(
        &h,
        "CREATE TRIGGER kept BEFORE DELETE ON meta BEGIN SELECT RAISE(ABORT, 'kept here'); END",
    );
    // The window opens only where money is off; a stand-in for it runs on Unix alone.
    #[cfg(unix)]
    let yes = crate::clients::window::stub(&h, 0, 0);
    #[cfg(not(unix))]
    let yes = String::new();
    let said = |home: &Path, answer: &str| {
        let out = h
            .brain()
            .env("BRAIN_HOME", home)
            .env("BRAIN_TEST_DIALOG", &yes)
            .args(["money", answer])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let failed = "\nAny notice that money waits for a new yes could not be taken back; run this \
                  again to finish: kept here";
    let check = |said: String, first: &str| {
        assert!(said.starts_with(&format!("brain: {first}")), "{said}");
        assert!(said.contains(failed), "{said}");
    };
    // Money came back off, so this yes is one in the window.
    #[cfg(unix)]
    {
        check(said(h.home.path(), "on"), "money: on\n");
        assert_eq!(says(&h, "money"), ["on"]);
    }
    let off = "money: off; nothing more is imported, your assistant reads no totals, and what was \
               imported stays until you remove it\n";
    check(said(h.home.path(), "off"), off);
    // A copy missed too: both are said.
    fs::create_dir_all(half_made(&h)).unwrap();
    let both = said(h.home.path(), "off");
    assert!(both.contains(HALF_MADE), "{both}");
    check(both, "it is off here, but a copy or kept store");
    sql(&h, "UPDATE money_settings SET value = 'on'");
    check(said(h.home.path(), "on"), "money: on\n");
    #[cfg(unix)]
    check(
        said(&synced(&h), "on"),
        "Money is still on, and any records",
    );
}

/// An off that misses a kept copy is off here, so it takes the notice back all the same.
#[test]
fn an_off_that_misses_a_copy_takes_the_notice_back() {
    let h = brought_back(on(), Lost::Gone, true);
    sql(&h, "UPDATE money_settings SET value = 'on'");
    fs::create_dir_all(half_made(&h)).unwrap();
    let out = h.brain().args(["money", "off"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains(HALF_MADE), "{said}");
    assert_eq!(says(&h, "money"), ["off"]);
    assert_eq!(told(&h), (0, 0));
}

/// An off that misses a copy was written here, so it says that even where a yes in another window
/// has turned money on again before it ends.
#[test]
fn an_off_that_misses_a_copy_is_told_from_the_failure_not_the_switch() {
    let h = on();
    fs::create_dir_all(half_made(&h)).unwrap();
    let copy = half_made(&h).with_file_name("1.2026-11-30.db");
    sql(&h, &format!("VACUUM INTO '{}'", copy.display()));
    // The off waits at this copy until the yes is in.
    let held = rusqlite::Connection::open(&copy).unwrap();
    held.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let mut off = h
        .command()
        .args(["money", "off"])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    while says(&h, "money") != ["off"] {
        assert!(off.try_wait().unwrap().is_none(), "ended with no off");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    sql(&h, "UPDATE money_settings SET value = 'on'");
    held.execute_batch("ROLLBACK").unwrap();
    let out = off.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.starts_with(MISSED) && !out.status.success(), "{said}");
    assert_eq!(says(&h, "money"), ["on"]);
}

/// The assistant's off that cannot be written says first whether the assistant can still read
/// totals, then each cause once; one that misses a copy says that it is off here.
#[test]
fn an_assistant_off_that_could_not_be_written_says_what_the_assistant_can_read() {
    let h = on();
    let off = || {
        let out = h
            .brain()
            .args(["money", "assistant", "off"])
            .env("BRAIN_TEST_BUSY_MS", "100")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let locked = || {
        let writer = rusqlite::Connection::open(h.store_db()).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        off()
    };
    assert_eq!(
        locked(),
        "brain: Your assistant can still read money totals, because that could not be turned \
         off; run this again: database is locked\n"
    );
    assert_eq!(says(&h, "assistant"), ["on"]);
    sql(
        &h,
        "UPDATE money_settings SET value = 'off' WHERE key = 'assistant'",
    );
    assert_eq!(
        locked(),
        "brain: Your assistant cannot read money totals, but this off could not be written, so \
         brain's copies were not looked at; run this again to finish: database is locked\n"
    );
    fs::create_dir_all(half_made(&h)).unwrap();
    let said = off();
    assert!(said.starts_with(MISSED), "{said}");
}

/// An off that cannot be written leaves money on, and says so before why; the notice, which no
/// answer has taken back, is not spoken of.
#[test]
fn an_off_that_could_not_be_written_says_money_is_still_on() {
    let h = brought_back(on(), Lost::Gone, true);
    sql(&h, "UPDATE money_settings SET value = 'on'");
    let writer = rusqlite::Connection::open(h.store_db()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let out = h
        .brain()
        .args(["money", "off"])
        .env("BRAIN_TEST_BUSY_MS", "100")
        .output()
        .unwrap();
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "brain: Money is still on, because it could not be turned off; run this again: database \
         is locked\n"
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(says(&h, "money"), ["on"]);
    assert_eq!(told(&h), (1, 1));
}

/// With money off already, an off that cannot be written says so before why, and each cause once.
#[test]
fn an_off_that_could_not_be_written_again_says_money_is_off() {
    let h = brought_back(on(), Lost::Gone, true);
    let writer = rusqlite::Connection::open(h.store_db()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let out = h
        .brain()
        .args(["money", "off"])
        .env("BRAIN_TEST_BUSY_MS", "100")
        .output()
        .unwrap();
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "brain: Money is off, but this off could not be written, so brain's copies were not \
         looked at and any notice that money waits for a new yes stays; run this again to \
         finish: database is locked\n"
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(told(&h), (1, 1));
}

/// Where the switch cannot be read after an off failed, the off's own error is said, and the
/// notice stays.
#[test]
fn an_off_whose_switch_cannot_be_read_says_the_first_error() {
    let h = brought_back(on(), Lost::Gone, true);
    let rename = |from: &str, to: &str| {
        let change = format!("ALTER TABLE money_settings RENAME COLUMN {from} TO {to}");
        sql(&h, &change);
    };
    rename("value", "said");
    let out = h.brain().args(["money", "off"]).output().unwrap();
    rename("said", "value");
    let said = String::from_utf8_lossy(&out.stderr);
    // The write names the table; the read that follows it would say "no such column".
    let first = "brain: table money_settings has no column named value";
    assert!(!out.status.success() && said.starts_with(first), "{said}");
    assert!(!said.contains("no such column"), "{said}");
    assert!(!said.contains("notice"), "{said}");
    assert_eq!(told(&h), (1, 1));
}

/// A lost record from before money has no table of it, and still gives the rest whole.
#[test]
fn a_lost_record_from_before_money_gives_the_rest_whole() {
    let before = "DROP TABLE money_settings; DROP TABLE money_transactions;
                  DROP TABLE money_layouts; DROP TABLE money_rules;
                  DELETE FROM schema_migrations WHERE namespace = 'money';";
    let kept = brought_back(on(), Lost::Told(before), false);
    assert_eq!(says(&kept, "hours"), ["off"]);
    assert_eq!(says(&kept, "skips"), ["/work/shed"]);
    assert_eq!(says(&kept, "paused"), Vec::<String>::new());
    assert_eq!(says(&kept, "money"), ["on"]);
}

/// With money off, an import says so before it looks at the flags or reads the file: a bank
/// file is never read into memory while money is off.
#[test]
fn an_import_says_money_is_off_before_it_reads_the_file() {
    let h = Home::new();
    h.init();
    let out = h
        .brain()
        .args(["money", "import"])
        .arg(h.home.path().join("not there.csv"))
        .args(["--account", "everyday", "--date", "Date"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("money is off"), "{said}");
    assert!(!said.contains("not there"), "{said}");
}

/// In a synced folder, an import is refused before the file is read.
#[cfg(unix)]
#[test]
fn an_import_in_a_synced_folder_does_not_read_the_file() {
    let h = kept_only();
    let home = synced(&h);
    let out = h
        .brain()
        .env("BRAIN_HOME", &home)
        .args(["money", "import", "not there.csv", "--account", "everyday"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("Dropbox"), "{said}");
    assert!(!said.contains("not there"), "{said}");
}

/// In a synced folder, neither yes is asked for: the window would ask for what is then refused.
#[cfg(unix)]
#[test]
fn no_window_is_asked_for_in_a_synced_folder() {
    use crate::clients::window::{shown, stub};
    let h = kept_only();
    let home = synced(&h);
    let yes = stub(&h, 0, 0);
    let run = |args: &[&str]| {
        h.brain()
            .env("BRAIN_HOME", &home)
            .env("BRAIN_TEST_DIALOG", &yes)
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["money", "assistant", "on"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("Dropbox"), "{said}");
    sql(
        &h,
        "UPDATE money_settings SET value = 'off' WHERE key = 'money'",
    );
    let out = run(&["money", "on"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("Dropbox"), "{said}");
    assert_eq!(shown(&h), Vec::<String>::new());
}

/// A debit printed negative is refused, as a reversal brain does not guess at, and the reply says
/// how many, since the totals then show income with no spending. No figure and no description is
/// in it, and a row refused for another cause is not counted, though it holds a negative debit
/// too: a summary line with figures, a shifted row, and a row in another currency.
#[test]
fn a_negative_side_is_said_with_its_count() {
    let h = on();
    let said = |n: usize| {
        format!(
            "Rows refused for a negative figure in the debit or the credit column: {n}. brain \
             reads each of those columns as a positive figure and does not guess what a negative \
             one means, so the totals leave out every such row."
        )
    };
    let import = |name: &str, body: &str| {
        let file = h.home.path().join(name);
        fs::write(&file, body).unwrap();
        h.brain()
            .args(["money", "import"])
            .arg(&file)
            .args(["--account", name, "--date", "Day"])
            .args([
                "--date-format",
                "y-m-d",
                "--debit",
                "Debit",
                "--credit",
                "Credit",
            ])
            .args(["--description", "Payee", "--currency", "NZD"])
            .output()
            .unwrap()
    };
    let out = import(
        "negative.csv",
        "Day,Payee,Debit,Credit,Currency\n\
         2026-11-02,COFFEE,-5.50,,NZD\n\
         2026-11-03,EXAMPLE,,100.00,NZD\n\
         Total,,-5.50,100.00,\n\
         2026-11-04,TEA,-1.00,,NZD,MORE\n\
         2026-11-05,TEA,-1.00,,AUD\n",
    );
    let reply = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(reply.contains("4 refused (lines 2, 4, 5, 6)"), "{reply}");
    assert!(reply.contains(&said(1)), "{reply}");
    let sentence = &reply[reply.find("Rows refused").unwrap()..];
    assert!(
        !sentence.contains("5.50") && !sentence.contains("COFFEE"),
        "{reply}"
    );
    // Two negative credits.
    let out = import(
        "credits.csv",
        "Day,Payee,Debit,Credit\n\
         2026-11-02,REFUND,,-1.00\n\
         2026-11-03,REFUND,,-2.00\n\
         2026-11-04,EXAMPLE,,100.00\n",
    );
    let reply = String::from_utf8_lossy(&out.stdout);
    assert!(reply.contains(&said(2)), "{reply}");
    // An ordinary refused row says nothing of it.
    let out = import(
        "ordinary.csv",
        "Day,Payee,Debit,Credit\n2026-11-04,TEA,abc,\n2026-11-05,EXAMPLE,,100.00\n",
    );
    let reply = String::from_utf8_lossy(&out.stdout);
    assert!(reply.contains("1 refused (lines 2)"), "{reply}");
    assert!(!reply.contains("negative"), "{reply}");
    // Every row refused, all of them purchases printed negative: the refusal says why.
    let out = import(
        "purchases.csv",
        "Day,Payee,Debit,Credit\n\
         2026-11-02,COFFEE,-5.50,\n\
         2026-11-03,TEA,-4.00,\n\
         2026-11-04,FUEL,-60.00,\n",
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("no row has a date and an amount this mapping reads")
            && err.contains(&said(3)),
        "{err}"
    );
}
