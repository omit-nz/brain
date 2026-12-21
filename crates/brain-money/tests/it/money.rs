use std::fs;
use std::path::Path;

use brain_index::copies::{self, Copied};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_money::{BRAIN_MONEY_MIGRATIONS, Mapping, Money, Off, Switch, Unknown, cents};
use jiff::civil::date;
use rusqlite::Connection;
use serde_json::Value;

const NOW: i64 = 1_766_000_000_000;

fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

/// A data folder a writer has made, with the money namespace, and money on.
fn made() -> (tempfile::TempDir, Money) {
    let data = tempfile::tempdir().unwrap();
    let brain = data.path().join(files::BRAIN);
    drop(db::open(&brain, BRAIN_MONEY_MIGRATIONS, Durability::Full).unwrap());
    fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
    let money = Money::open(data.path()).unwrap();
    money.set_switch(Switch::On).unwrap();
    (data, money)
}

fn everyday() -> Mapping {
    Mapping {
        date: "Date".into(),
        amount: "Amount".into(),
        description: vec!["Description".into()],
        date_format: "d/m/y".into(),
        account: "everyday".into(),
    }
}

fn preamble() -> Mapping {
    Mapping {
        date: "Transaction Date".into(),
        amount: "Amount".into(),
        description: vec!["Details".into(), "Reference".into()],
        date_format: "y/m/d".into(),
        account: "business".into(),
    }
}

fn count(data: &Path, sql: &str) -> i64 {
    Connection::open(data.join(files::BRAIN))
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

/// `(day, account, cents, description)` of every record, in the order kept.
fn records(data: &Path) -> Vec<(String, String, i64, String)> {
    let conn = Connection::open(data.join(files::BRAIN)).unwrap();
    let mut st = conn
        .prepare("SELECT day, account, cents, description FROM money_transactions ORDER BY rowid")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn amounts(data: &Path) -> Vec<i64> {
    records(data).into_iter().map(|r| r.2).collect()
}

/// Each category of every month and its count, what no rule placed as `None`.
fn placed(money: &Money) -> Vec<(Option<String>, i64)> {
    let months = money.months(None, None).unwrap();
    months
        .into_iter()
        .flat_map(|m| m.categories)
        .map(|c| (c.category, c.flow.count))
        .collect()
}

/// Today's numbered copy of `brain.db`, as the daemon makes it.
fn copy(data: &Path) -> std::path::PathBuf {
    let spec = Copied {
        file: files::BRAIN,
        dir: files::BRAIN_COPIES,
        label: "notes",
    };
    let open = || {
        db::open(
            &data.join(files::BRAIN),
            BRAIN_MONEY_MIGRATIONS,
            Durability::Full,
        )
    };
    copies::copy_today(data, &spec, date(2026, 12, 21), open).unwrap();
    data.join(files::BRAIN_COPIES).join("1.2026-12-21.db")
}

#[test]
fn off_until_the_yes() {
    let (data, money) = made();
    for switch in [Switch::Unasked, Switch::Off] {
        money.set_switch(switch).unwrap();
        let refused = money
            .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
            .unwrap_err();
        assert!(refused.is::<Off>(), "{refused:#}");
        for table in ["money_transactions", "money_layouts"] {
            let held = count(data.path(), &format!("SELECT count(*) FROM {table}"));
            assert_eq!(held, 0, "{table} was written while money was {switch:?}");
        }
    }
    money.set_switch(Switch::On).unwrap();
    let done = money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    assert_eq!(done.added, 5);
}

#[test]
fn unknown_layout_is_refused_not_guessed() {
    let (data, money) = made();
    for file in ["unknown.csv", "mapped-everyday.csv"] {
        let refused = money.import(&fixture(file), None, None, NOW).unwrap_err();
        assert!(refused.is::<Unknown>(), "{file}: {refused:#}");
    }
    // A mapping naming a column the file lacks is refused too, not matched to the nearest.
    let wrong = Mapping {
        date: "Posted".into(),
        ..everyday()
    };
    assert!(
        money
            .import(&fixture("mapped-everyday.csv"), Some(wrong), None, NOW)
            .is_err()
    );
    for table in ["money_transactions", "money_layouts"] {
        let held = count(data.path(), &format!("SELECT count(*) FROM {table}"));
        assert_eq!(held, 0, "{table}");
    }
}

#[test]
fn amounts_are_signed_integers_in_cents() {
    for (cell, want) in [
        ("-84.20", Some(-8420)),
        ("1,250.00", Some(125_000)),
        ("$12", Some(1200)),
        ("+0.5", Some(50)),
        ("$-3.07", Some(-307)),
        ("-$3.07", Some(-307)),
        ("12,34.00", None),
        ("1.234", None),
        ("12.", None),
        ("abc", None),
        ("", None),
        ("1e3", None),
        ("99999999999999999999", None),
    ] {
        assert_eq!(cents(cell), want, "{cell:?}");
    }
    let (data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    assert_eq!(amounts(data.path()), [-8420, -550, -550, 125_000, -9215]);
    let typed = "SELECT count(*) FROM money_transactions WHERE typeof(cents) <> 'integer'";
    assert_eq!(count(data.path(), typed), 0);
}

#[test]
fn duplicate_import_counts_once() {
    let (data, money) = made();
    let first = money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    assert_eq!((first.read, first.added, first.held), (5, 5, 0));
    let again = money
        .import(&fixture("mapped-everyday.csv"), None, None, NOW)
        .unwrap();
    assert_eq!((again.read, again.added, again.held), (5, 0, 5));
    // A wider export holding the same rows adds only what is new; the two coffees of one day
    // stay two, and a third on another day is its own.
    let wider = money
        .import(&fixture("mapped-overlap.csv"), None, None, NOW)
        .unwrap();
    assert_eq!((wider.read, wider.added, wider.held), (6, 2, 4));
    assert_eq!(
        amounts(data.path()),
        [-8420, -550, -550, 125_000, -9215, -550, -6100]
    );
    // The same rows under another account are that account's.
    let other = money
        .import(&fixture("mapped-everyday.csv"), None, Some("savings"), NOW)
        .unwrap();
    assert_eq!(other.added, 5);
}

#[test]
fn a_mapped_header_is_known_next_time() {
    let (data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 1);
    let next = money
        .import(&fixture("mapped-overlap.csv"), None, None, NOW)
        .unwrap();
    assert_eq!(next.refused, Vec::<u64>::new());
    let accounts: Vec<String> = records(data.path()).into_iter().map(|r| r.1).collect();
    assert!(accounts.iter().all(|a| a == "everyday"), "{accounts:?}");
}

#[test]
fn preamble_lines_are_passed_over() {
    let (data, money) = made();
    let done = money
        .import(&fixture("preamble-signed.csv"), Some(preamble()), None, NOW)
        .unwrap();
    assert_eq!((done.read, done.added, done.held), (4, 3, 0));
    // The row with no figure is refused by its line number, not guessed.
    assert_eq!(done.refused, [10]);
    let first = &records(data.path())[0];
    assert_eq!(
        (&*first.0, &*first.3),
        ("2026-11-04", "SAMPLE GROCER CARD 0000")
    );
    assert_eq!(amounts(data.path()), [-4210, 50_000, 1000]);
    // Windows line ends and a byte order mark read the same.
    let crlf: Vec<u8> = [b"\xEF\xBB\xBF".as_slice(), &fixture("preamble-signed.csv")]
        .concat()
        .iter()
        .flat_map(|&b| {
            if b == b'\n' {
                vec![b'\r', b'\n']
            } else {
                vec![b]
            }
        })
        .collect();
    let again = money.import(&crlf, None, None, NOW).unwrap();
    assert_eq!((again.added, again.held), (0, 3));
}

#[test]
fn removal_scrubs_every_copy() {
    let (data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    money
        .import(&fixture("preamble-signed.csv"), Some(preamble()), None, NOW)
        .unwrap();
    let copied = copy(data.path());
    let in_copy = |sql: &str| -> i64 {
        Connection::open(&copied)
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(in_copy("SELECT count(*) FROM money_transactions"), 8);

    assert_eq!(money.remove(Some("everyday")).unwrap(), 5);
    let everyday = "SELECT count(*) FROM money_transactions WHERE account = 'everyday'";
    assert_eq!(in_copy(everyday), 0);
    assert_eq!(count(data.path(), everyday), 0);
    assert_eq!(in_copy("SELECT count(*) FROM money_transactions"), 3);
    let bytes = fs::read(&copied).unwrap();
    let held = |word: &[u8]| bytes.windows(word.len()).any(|w| w == word);
    assert!(
        !held(b"EXAMPLE WIDGETS"),
        "a removed description is still in the copy's bytes"
    );

    money.remove(None).unwrap();
    assert_eq!(in_copy("SELECT count(*) FROM money_transactions"), 0);
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

#[test]
fn off_reaches_every_copy() {
    let (data, money) = made();
    let copied = copy(data.path());
    money.set_switch(Switch::Off).unwrap();
    let said: String = Connection::open(&copied)
        .unwrap()
        .query_row(
            "SELECT value FROM money_settings WHERE key = 'money'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(said, "off");
}

#[test]
fn uncategorised_stays_uncategorised() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    // No rule, no category: nothing is guessed.
    assert_eq!(placed(&money), [(None, 5)]);
    money.rule_add("grocer", "groceries").unwrap();
    assert_eq!(placed(&money), [(None, 4), (Some("groceries".into()), 1)]);
    // Words a description holds apart, or only part of one of its words, place nothing.
    money
        .rule_add("fuel stop example widgets", "nothing")
        .unwrap();
    money.rule_add("ex", "partial").unwrap();
    money.rule_add("cart coffee", "never").unwrap();
    assert_eq!(placed(&money), [(None, 4), (Some("groceries".into()), 1)]);
}

#[test]
fn first_rule_wins() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    money.rule_add("coffee", "treats").unwrap();
    let cafe = money.rule_add("Coffee  Cart", "cafe").unwrap();
    assert_eq!((cafe.position, &*cafe.words), (2, "Coffee  Cart"));
    assert_eq!(placed(&money), [(None, 3), (Some("treats".into()), 2)]);
    let rules: Vec<String> = money
        .rules()
        .unwrap()
        .into_iter()
        .map(|r| r.category)
        .collect();
    assert_eq!(rules, ["treats", "cafe"]);
}

#[test]
fn numbers_are_plain_integers_by_week_and_month() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-overlap.csv"), Some(everyday()), None, NOW)
        .unwrap();
    money.rule_add("coffee", "cafe").unwrap();
    // A Wednesday: the week is Monday 2 to Sunday 8 November.
    let n = money.numbers(date(2026, 11, 4)).unwrap();
    assert_eq!(n.monday, "2026-11-02");
    assert_eq!(
        (n.week.in_cents, n.week.out_cents, n.week.count),
        (125_000, 550 + 550 + 9215, 4)
    );
    let months: Vec<(&str, i64, i64)> = n
        .months
        .iter()
        .map(|m| (m.month.as_str(), m.flow.in_cents, m.flow.out_cents))
        .collect();
    // December is after the week's month and not counted.
    assert_eq!(months, [("2026-11", 125_000, 550 + 550 + 9215 + 550)]);
    fn integers_only(v: &Value) -> bool {
        match v {
            Value::Number(n) => n.is_i64(),
            Value::Array(a) => a.iter().all(integers_only),
            Value::Object(o) => o.values().all(integers_only),
            _ => true,
        }
    }
    let shown = serde_json::to_value(&n).unwrap();
    assert!(integers_only(&shown), "{shown}");
    let cats = shown["categories"].as_array().unwrap();
    assert_eq!(cats[0]["category"], Value::Null);
    assert_eq!(cats[1]["category"], "cafe");
    assert_eq!(cats[1]["out_cents"], 1100);
}

#[test]
fn a_day_is_read_in_its_named_format_only() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/26,A,1\n2/1/2026,B,1\n02/257/2026,C,1\n31/02/2026,D,1\n2026-11-02,E,1\n";
    let named = |f: &str| Mapping {
        date_format: f.into(),
        ..everyday()
    };
    let done = money.import(file, Some(named("d/m/y")), None, NOW).unwrap();
    assert_eq!((done.added, done.refused), (1, vec![2, 4, 5, 6]));
    let done = money
        .import(file, Some(named("d/m/yy")), None, NOW)
        .unwrap();
    assert_eq!((done.added, done.refused), (1, vec![3, 4, 5, 6]));
    let days: Vec<String> = records(data.path()).into_iter().map(|r| r.0).collect();
    assert_eq!(days, ["2026-01-02", "2026-11-02"]);
    assert!(money.import(file, Some(named("m/d/y")), None, NOW).is_err());
}

/// A brain that knows no money namespace, as the last release, opens `brain.db` as before once
/// money's tables are in it: only its own namespaces' steps are judged.
#[test]
fn a_brain_without_money_still_opens_the_record() {
    let (data, _money) = made();
    let brain = data.path().join(files::BRAIN);
    let activity = brain_index::activity::BRAIN_ACTIVITY_MIGRATIONS;
    drop(db::open(&brain, activity, Durability::Full).unwrap());
    let busy = std::time::Duration::from_secs(1);
    db::open_current(&brain, activity, Durability::Full, busy).unwrap();
}
