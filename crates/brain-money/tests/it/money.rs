use std::fs;
use std::path::Path;

use brain_index::copies::{self, Copied};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_money::{
    Amount, BRAIN_MONEY_MIGRATIONS, FEWEST, Flow, Mapping, Money, Off, Switch, Totals, Unknown,
    minor_units,
};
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

/// Brain's data folder at `data`, made by a writer with the money namespace.
fn made_at(data: &Path) -> Money {
    let brain = data.join(files::BRAIN);
    drop(db::open(&brain, BRAIN_MONEY_MIGRATIONS, Durability::Full).unwrap());
    fs::write(data.join(files::BRAIN_MADE), "").unwrap();
    Money::open(data).unwrap()
}

/// A data folder a writer has made, with the money namespace, and money on.
fn made() -> (tempfile::TempDir, Money) {
    let data = tempfile::tempdir().unwrap();
    let money = made_at(data.path());
    money.set_switch(Switch::On).unwrap();
    (data, money)
}

fn everyday() -> Mapping {
    Mapping {
        date: "Date".into(),
        date_format: "d/m/y".into(),
        amount: Amount::Signed("Amount".into()),
        description: vec!["Description".into()],
        id: None,
        currency: "NZD".into(),
        account: "everyday".into(),
    }
}

fn preamble() -> Mapping {
    Mapping {
        date: "Transaction Date".into(),
        date_format: "y/m/d".into(),
        amount: Amount::Signed("Amount".into()),
        description: vec!["Details".into(), "Reference".into()],
        id: None,
        currency: "nzd".into(),
        account: "business".into(),
    }
}

/// A card export: spending printed positive.
fn card() -> Mapping {
    Mapping {
        description: vec!["Details".into()],
        amount: Amount::SpendPositive("Amount".into()),
        account: "card".into(),
        ..everyday()
    }
}

/// `(period, currency, in, out, count)` of each month.
fn months(money: &Money) -> Vec<(String, String, i64, i64, i64)> {
    let months = money.months(None, None).unwrap();
    months
        .into_iter()
        .map(|t| {
            (
                t.period,
                t.currency,
                t.flow.money_in,
                t.flow.money_out,
                t.flow.count,
            )
        })
        .collect()
}

fn count(data: &Path, sql: &str) -> i64 {
    Connection::open(data.join(files::BRAIN))
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

/// `(day, account, amount, description)` of every record, in the order kept.
fn records(data: &Path) -> Vec<(String, String, i64, String)> {
    let conn = Connection::open(data.join(files::BRAIN)).unwrap();
    let mut st = conn
        .prepare("SELECT day, account, amount, description FROM money_transactions ORDER BY id")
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
        .flat_map(|t| t.categories)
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
    for (cell, decimals, want) in [
        ("1,200", 0, Some(1200)),
        ("1200.00", 0, Some(1200)),
        ("12.5", 0, None),
        ("1.250", 3, Some(1250)),
        ("0.5", 3, Some(500)),
        ("3.10", 1, Some(31)),
    ] {
        assert_eq!(minor_units(cell, decimals), want, "{cell:?} in {decimals}");
    }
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
        assert_eq!(minor_units(cell, 2), want, "{cell:?}");
    }
    let (data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    assert_eq!(amounts(data.path()), [-8420, -550, -550, 125_000, -9215]);
    let typed = "SELECT count(*) FROM money_transactions WHERE typeof(amount) <> 'integer'";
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
    money.rule_add("grocer", Some("groceries")).unwrap();
    assert_eq!(placed(&money), [(None, 4), (Some("groceries".into()), 1)]);
    // Words a description holds apart, or only part of one of its words, place nothing.
    money
        .rule_add("fuel stop example widgets", Some("nothing"))
        .unwrap();
    money.rule_add("ex", Some("partial")).unwrap();
    money.rule_add("cart coffee", Some("never")).unwrap();
    assert_eq!(placed(&money), [(None, 4), (Some("groceries".into()), 1)]);
}

#[test]
fn first_rule_wins() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    money.rule_add("coffee", Some("treats")).unwrap();
    let cafe = money.rule_add("Coffee  Cart", Some("cafe")).unwrap();
    assert_eq!((cafe.position, &*cafe.words), (2, "Coffee  Cart"));
    assert_eq!(placed(&money), [(None, 3), (Some("treats".into()), 2)]);
    let rules: Vec<Option<String>> = money
        .rules()
        .unwrap()
        .into_iter()
        .map(|r| r.category)
        .collect();
    assert_eq!(rules, [Some("treats".into()), Some("cafe".into())]);
}

#[test]
fn numbers_are_plain_integers_by_week_and_month() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-overlap.csv"), Some(everyday()), None, NOW)
        .unwrap();
    money.rule_add("coffee", Some("cafe")).unwrap();
    // A Wednesday: the week is Monday 2 to Sunday 8 November.
    let n = money.numbers(date(2026, 11, 4)).unwrap();
    assert_eq!((&*n.week, &*n.monday), ("2026-W45", "2026-11-02"));
    let [week] = &n.totals[..] else {
        panic!("{:?}", n.totals)
    };
    assert_eq!(
        (week.flow.money_in, week.flow.money_out, week.flow.count),
        (125_000, 550 + 550 + 9215, 4)
    );
    let months: Vec<(&str, i64, i64)> = n
        .months
        .iter()
        .map(|m| (m.period.as_str(), m.flow.money_in, m.flow.money_out))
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
    let cats = shown["totals"][0]["categories"].as_array().unwrap();
    assert_eq!(cats[0]["category"], Value::Null);
    assert_eq!(cats[1]["category"], "cafe");
    assert_eq!(cats[1]["money_out"], 1100);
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

/// Two card exports that share a boundary day: the same two coffees in each, one printed with
/// other spacing, case and card mask; a refund; spending printed positive; a row with no figure.
/// Read in either order, they come to the same record, and reading them again adds nothing.
#[test]
fn overlapping_exports_converge() {
    let read = |money: &Money, file: &str| {
        let done = money
            .import(&fixture(file), Some(card()), None, NOW)
            .unwrap();
        (done.read, done.added, done.held, done.refused)
    };
    let (_a, first) = made();
    assert_eq!(read(&first, "card-first.csv"), (3, 3, 0, vec![]));
    assert_eq!(read(&first, "card-second.csv"), (5, 2, 2, vec![5]));
    let (_b, second) = made();
    assert_eq!(read(&second, "card-second.csv"), (5, 4, 0, vec![5]));
    assert_eq!(read(&second, "card-first.csv"), (3, 1, 2, vec![]));
    for money in [&first, &second] {
        money.rule_add("sample books", Some("books")).unwrap();
        money.rule_add("coffee", Some("cafe")).unwrap();
        // Out is the fuel and the two coffees: the book and its refund net to nothing.
        let want = [("2026-12".into(), "NZD".into(), 0, 8000 + 550 + 550, 5)];
        assert_eq!(months(money), want);
        assert_eq!(read(money, "card-first.csv"), (3, 0, 3, vec![]));
        assert_eq!(read(money, "card-second.csv"), (5, 0, 4, vec![5]));
        assert_eq!(months(money), want);
    }
    let books = &first.months(None, None).unwrap()[0].categories[1];
    assert_eq!(
        (books.flow.money_in, books.flow.money_out, books.flow.count),
        (0, 0, 2)
    );
}

#[test]
fn a_bank_id_is_the_key_where_the_export_has_one() {
    let (data, money) = made();
    let with_ids = Mapping {
        id: Some("Id".into()),
        ..everyday()
    };
    // Two alike but for their ids are two; the same id read again, its words drifted, is one.
    let file = b"Id,Date,Description,Amount\nA1,02/11/2026,COFFEE CART,-5.50\nA2,02/11/2026,COFFEE CART,-5.50\n";
    let done = money.import(file, Some(with_ids), None, NOW).unwrap();
    assert_eq!((done.added, done.held), (2, 0));
    let file = b"Id,Date,Description,Amount\nA2,02/11/2026,Coffee Cart Ltd,-5.50\nA3,02/11/2026,COFFEE CART,-5.50\n";
    let done = money.import(file, None, None, NOW).unwrap();
    assert_eq!((done.added, done.held), (1, 1));
    assert_eq!(amounts(data.path()), [-550, -550, -550]);
}

#[test]
fn debit_and_credit_make_one_signed_amount() {
    let (data, money) = made();
    let split = Mapping {
        amount: Amount::Split {
            debit: "Debit".into(),
            credit: "Credit".into(),
        },
        ..everyday()
    };
    let file = b"Date,Description,Debit,Credit\n02/11/2026,A,5.50,\n02/11/2026,B,,100.00\n02/11/2026,C,-7.00,0.00\n02/11/2026,D,,\n";
    let done = money.import(file, Some(split), None, NOW).unwrap();
    assert_eq!(done.refused, [5]);
    assert_eq!(amounts(data.path()), [-550, 10_000, -700]);
}

#[test]
fn no_sum_across_currencies() {
    let (_data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    let file = b"Date,Description,Amount\n02/11/2026,SAMPLE HOSTING,-1200\n";
    let yen = Mapping {
        currency: "JPY".into(),
        account: "travel".into(),
        ..everyday()
    };
    money.import(file, Some(yen), None, NOW).unwrap();
    assert_eq!(
        months(&money),
        [
            ("2026-11".into(), "JPY".into(), 0, 1200, 1),
            (
                "2026-11".into(),
                "NZD".into(),
                125_000,
                8420 + 550 + 550 + 9215,
                5
            ),
        ]
    );
    let n = money.numbers(date(2026, 11, 2)).unwrap();
    let currencies: Vec<&str> = n.totals.iter().map(|t| t.currency.as_str()).collect();
    assert_eq!(currencies, ["JPY", "NZD"]);
    let unknown = Mapping {
        currency: "ZZZ".into(),
        ..everyday()
    };
    assert!(money.import(file, Some(unknown), None, NOW).is_err());
}

/// The week of a day is the ISO week of the calendar date the bank printed. In New Zealand
/// Monday 7 December begins while it is still Sunday in UTC, and 2026 has a 53rd week that holds
/// New Year's Day 2027.
#[test]
fn week_boundary_is_calendar_not_utc() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n06/12/2026,A,-1.00\n07/12/2026,B,-2.00\n27/12/2026,C,-4.00\n28/12/2026,D,-8.00\n01/01/2027,E,-16.00\n03/01/2027,F,-32.00\n04/01/2027,G,-64.00\n";
    money.import(file, Some(everyday()), None, NOW).unwrap();
    for (today, week, monday, out) in [
        (date(2026, 12, 6), "2026-W49", "2026-11-30", 100),
        (date(2026, 12, 7), "2026-W50", "2026-12-07", 200),
        (
            date(2027, 1, 2),
            "2026-W53",
            "2026-12-28",
            800 + 1600 + 3200,
        ),
        (date(2027, 1, 4), "2027-W01", "2027-01-04", 6400),
    ] {
        let n = money.numbers(today).unwrap();
        assert_eq!((&*n.week, &*n.monday), (week, monday), "{today}");
        assert_eq!(n.totals[0].period, week);
        assert_eq!(n.totals[0].flow.money_out, out, "{today}");
    }
}

/// A transfer between the person's own accounts, marked by their own rule, is in neither money
/// in nor money out; until they mark it, it is what it looks like.
#[test]
fn transfer_is_left_out_of_in_and_out() {
    let (_data, money) = made();
    money
        .import(&fixture("preamble-signed.csv"), Some(preamble()), None, NOW)
        .unwrap();
    let november = |money: &Money| {
        let t = &money.months(None, None).unwrap()[0];
        (t.flow.money_in, t.flow.money_out, t.flow.count, t.transfers)
    };
    assert_eq!(november(&money), (50_000 + 1000, 4210, 3, 0));
    money.rule_add("transfer from savings", None).unwrap();
    assert_eq!(november(&money), (1000, 4210, 2, 1));
    // The refund nets against the grocer's spending once a rule puts them together.
    money.rule_add("sample grocer", Some("groceries")).unwrap();
    assert_eq!(november(&money), (0, 3210, 2, 1));
}

/// The totals an assistant sees: a category of fewer than three transactions goes into other,
/// other is never fewer than three, and a period of fewer than three is not shown.
#[test]
fn small_bucket_folds_into_other() {
    let flow = |count| Flow {
        money_in: 0,
        money_out: 100 * count,
        count,
    };
    let cat = |name: Option<&str>, count| brain_money::Category {
        category: name.map(String::from),
        flow: flow(count),
    };
    let totals = |categories: Vec<brain_money::Category>| {
        let count = categories.iter().map(|c| c.flow.count).sum();
        Totals {
            period: "2026-11".into(),
            currency: "NZD".into(),
            flow: flow(count),
            transfers: 0,
            categories,
            other: None,
        }
    };
    let shown = |t: Totals| {
        t.folded().map(|t| {
            let names: Vec<Option<String>> = t.categories.into_iter().map(|c| c.category).collect();
            (names, t.other.map(|o| o.count))
        })
    };
    let cafe = || Some("cafe".to_string());
    // Fuel and books, two between them, take the next smallest with them.
    let three = totals(vec![
        cat(None, 5),
        cat(Some("cafe"), 4),
        cat(Some("fuel"), 1),
        cat(Some("books"), 1),
    ]);
    assert_eq!(shown(three), Some((vec![None], Some(6))));
    let two = totals(vec![
        cat(Some("cafe"), 3),
        cat(Some("fuel"), 2),
        cat(Some("books"), 1),
    ]);
    assert_eq!(shown(two), Some((vec![cafe()], Some(3))));
    let none_small = totals(vec![cat(Some("cafe"), 3), cat(None, 3)]);
    assert_eq!(shown(none_small), Some((vec![None, cafe()], None)));
    assert_eq!(shown(totals(vec![cat(Some("cafe"), 2)])), None);
    assert_eq!(FEWEST, 3);
}

#[test]
fn money_lives_outside_a_synced_folder() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("Dropbox (Personal)").join("brain");
    fs::create_dir_all(&data).unwrap();
    let money = made_at(&data);
    let refused = money.set_switch(Switch::On).unwrap_err();
    assert!(format!("{refused}").contains("synced"), "{refused}");
    assert_eq!(money.switch().unwrap(), Switch::Unasked);
}

/// brain's data folder, its copies folder and `brain.db` are the owner's alone.
#[cfg(unix)]
#[test]
fn money_lives_in_owner_only_files() {
    use std::os::unix::fs::PermissionsExt;
    let (data, money) = made();
    money
        .import(&fixture("mapped-everyday.csv"), Some(everyday()), None, NOW)
        .unwrap();
    let copied = copy(data.path());
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&data.path().join(files::BRAIN)), 0o600);
    assert_eq!(mode(copied.parent().unwrap()), 0o700);
}
