use std::fs;
use std::path::Path;

use brain_index::copies::{self, Copied};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_money::{
    Amount, BRAIN_MONEY_MIGRATIONS, FEWEST, Flow, Folded, Mapping, Money, Off, Pending, Switch,
    Totals, Unknown, Unreadable, minor_units,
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
        pending: None,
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
        pending: None,
    }
}

/// A card export: spending printed positive.
fn card() -> Mapping {
    Mapping {
        description: vec!["Details".into()],
        amount: Amount::SpendPositive("Amount".into()),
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
            .import(
                &fixture("mapped-everyday.csv"),
                Some(everyday()),
                "everyday",
                NOW,
            )
            .unwrap_err();
        assert!(refused.is::<Off>(), "{refused:#}");
        for table in ["money_transactions", "money_layouts"] {
            let held = count(data.path(), &format!("SELECT count(*) FROM {table}"));
            assert_eq!(held, 0, "{table} was written while money was {switch:?}");
        }
    }
    money.set_switch(Switch::On).unwrap();
    let done = money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert_eq!(done.added, 5);
}

#[test]
fn unknown_layout_is_refused_not_guessed() {
    let (data, money) = made();
    for file in ["unknown.csv", "mapped-everyday.csv"] {
        let refused = money
            .import(&fixture(file), None, "everyday", NOW)
            .unwrap_err();
        assert!(refused.is::<Unknown>(), "{file}: {refused:#}");
    }
    // A mapping naming a column the file lacks is refused too, not matched to the nearest.
    let wrong = Mapping {
        date: "Posted".into(),
        ..everyday()
    };
    assert!(
        money
            .import(
                &fixture("mapped-everyday.csv"),
                Some(wrong),
                "everyday",
                NOW
            )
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
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert_eq!(amounts(data.path()), [-8420, -550, -550, 125_000, -9215]);
    let typed = "SELECT count(*) FROM money_transactions WHERE typeof(amount) <> 'integer'";
    assert_eq!(count(data.path(), typed), 0);
}

#[test]
fn duplicate_import_counts_once() {
    let (data, money) = made();
    let first = money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert_eq!((first.read, first.added, first.held), (5, 5, 0));
    let again = money
        .import(&fixture("mapped-everyday.csv"), None, "everyday", NOW)
        .unwrap();
    assert_eq!((again.read, again.added, again.held), (5, 0, 5));
    // A wider export holding the same rows adds only what is new; the two coffees of one day
    // stay two, and a third on another day is its own.
    let wider = money
        .import(&fixture("mapped-overlap.csv"), None, "everyday", NOW)
        .unwrap();
    assert_eq!((wider.read, wider.added, wider.held), (6, 2, 4));
    assert_eq!(
        amounts(data.path()),
        [-8420, -550, -550, 125_000, -9215, -550, -6100]
    );
    // The same rows under another account, mapped for it, are that account's.
    let other = money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "savings",
            NOW,
        )
        .unwrap();
    assert_eq!(other.added, 5);
}

#[test]
fn a_mapped_header_is_known_next_time() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 1);
    let next = money
        .import(&fixture("mapped-overlap.csv"), None, "everyday", NOW)
        .unwrap();
    assert_eq!(next.refused, Vec::<u64>::new());
    let accounts: Vec<String> = records(data.path()).into_iter().map(|r| r.1).collect();
    assert!(accounts.iter().all(|a| a == "everyday"), "{accounts:?}");
}

#[test]
fn preamble_lines_are_passed_over() {
    let (data, money) = made();
    let done = money
        .import(
            &fixture("preamble-signed.csv"),
            Some(preamble()),
            "business",
            NOW,
        )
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
    let again = money.import(&crlf, None, "business", NOW).unwrap();
    assert_eq!((again.added, again.held), (0, 3));
}

#[test]
fn removal_scrubs_every_copy() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    money
        .import(
            &fixture("preamble-signed.csv"),
            Some(preamble()),
            "business",
            NOW,
        )
        .unwrap();
    let copied = copy(data.path());
    let in_copy = |sql: &str| -> i64 {
        Connection::open(&copied)
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(in_copy("SELECT count(*) FROM money_transactions"), 8);

    assert_eq!(money.remove(Some("everyday")).unwrap().records, 5);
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
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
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
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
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
        .import(
            &fixture("mapped-overlap.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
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

/// A day is read in the mapping's format alone: a cell in any other is no day.
#[test]
fn a_day_is_read_in_its_named_format_only() {
    let (data, money) = made();
    let named = |f: &str| Mapping {
        date_format: f.into(),
        ..everyday()
    };
    for (format, cell, read) in [
        ("d/m/y", "02/11/2026", Some("2026-11-02")),
        ("d/m/y", "2/1/2026", Some("2026-01-02")),
        ("d/m/y", "02/11/26", None),
        ("d/m/y", "02/257/2026", None),
        ("d/m/y", "31/02/2026", None),
        ("d/m/y", "2026-11-02", None),
        ("d/m/yy", "02/11/26", Some("2026-11-02")),
        ("d/m/yy", "02/11/2026", None),
        ("y-m-d", "2026-11-02", Some("2026-11-02")),
    ] {
        let file = format!("Date,Description,Amount\n{cell},A,1\n");
        let done = money.import(file.as_bytes(), Some(named(format)), format, NOW);
        let kept: Vec<String> = records(data.path())
            .into_iter()
            .filter(|r| r.1 == format)
            .map(|r| r.0)
            .collect();
        match read {
            Some(day) => assert_eq!((done.is_ok(), kept), (true, vec![day.to_string()])),
            None => assert!(done.unwrap_err().is::<Unreadable>(), "{format} {cell}"),
        }
        money.remove(Some(format)).unwrap();
    }
    assert!(
        money
            .import(
                b"Date,Description,Amount\n02/11/2026,A,1\n",
                Some(named("m/d/y")),
                "x",
                NOW
            )
            .is_err()
    );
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
            .import(&fixture(file), Some(card()), "card", NOW)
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
    let done = money.import(file, Some(with_ids), "everyday", NOW).unwrap();
    assert_eq!((done.added, done.held), (2, 0));
    let file = b"Id,Date,Description,Amount\nA2,02/11/2026,Coffee Cart Ltd,-5.50\nA3,02/11/2026,COFFEE CART,-5.50\n";
    let done = money.import(file, None, "everyday", NOW).unwrap();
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
    let file = b"Date,Description,Debit,Credit\n02/11/2026,A,5.50,\n02/11/2026,B,,100.00\n02/11/2026,C,7.00,0.00\n02/11/2026,D,,\n";
    let done = money.import(file, Some(split), "everyday", NOW).unwrap();
    assert_eq!(done.refused, [5]);
    assert_eq!(amounts(data.path()), [-550, 10_000, -700]);
}

#[test]
fn no_sum_across_currencies() {
    let (_data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let file = b"Date,Description,Amount\n02/11/2026,SAMPLE HOSTING,-1200\n";
    let yen = Mapping {
        currency: "JPY".into(),
        ..everyday()
    };
    money.import(file, Some(yen), "travel", NOW).unwrap();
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
    assert!(money.import(file, Some(unknown), "travel", NOW).is_err());
}

/// The week of a day is the ISO week of the calendar date the bank printed. In New Zealand
/// Monday 7 December begins while it is still Sunday in UTC, and 2026 has a 53rd week that holds
/// New Year's Day 2027.
#[test]
fn week_boundary_is_calendar_not_utc() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n06/12/2026,A,-1.00\n07/12/2026,B,-2.00\n27/12/2026,C,-4.00\n28/12/2026,D,-8.00\n01/01/2027,E,-16.00\n03/01/2027,F,-32.00\n04/01/2027,G,-64.00\n";
    money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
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
        .import(
            &fixture("preamble-signed.csv"),
            Some(preamble()),
            "business",
            NOW,
        )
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
    let flow = |count| Flow::of(-100 * count, count);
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
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let copied = copy(data.path());
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&data.path().join(files::BRAIN)), 0o600);
    assert_eq!(mode(copied.parent().unwrap()), 0o700);
}

fn split() -> Mapping {
    Mapping {
        amount: Amount::Split {
            debit: "Debit".into(),
            credit: "Credit".into(),
        },
        ..everyday()
    }
}

/// A month's totals of uncategorised `amounts` and of `categories`, each a name and its
/// transactions' amounts, as `Money::months` adds them up.
fn month(uncategorised: &[i64], categories: &[(&str, &[i64])]) -> Totals {
    let mut all = Vec::new();
    let mut flow = Flow::default();
    for &a in uncategorised {
        flow.add(Flow::of(a, 1));
    }
    if flow.count > 0 {
        all.push(brain_money::Category {
            category: None,
            flow,
        });
    }
    for (name, amounts) in categories {
        all.push(brain_money::Category {
            category: Some(name.to_string()),
            flow: Flow::of(amounts.iter().sum(), amounts.len() as i64),
        });
    }
    let mut total = Flow::default();
    all.iter().for_each(|c| total.add(c.flow));
    Totals {
        period: "2026-11".into(),
        currency: "NZD".into(),
        flow: total,
        transfers: 0,
        categories: all,
    }
}

/// Every figure an assistant is shown for the month: the month's and each bucket's.
fn figures(f: &Folded) -> Vec<(Option<i64>, Option<i64>, Option<i64>)> {
    let mut shown = vec![f.shown];
    shown.extend(f.categories.iter().map(|c| c.shown));
    shown.extend(f.other);
    shown
        .iter()
        .map(|s| (s.money_in, s.money_out, s.net))
        .collect()
}

/// One payment in and four out: money in would be that one payment, so the month and its
/// buckets give the net and the count alone.
#[test]
fn a_side_of_fewer_than_three_is_never_shown() {
    let one_in = month(&[125_000, -8420, -550, -550, -9215], &[])
        .folded()
        .unwrap();
    assert_eq!(
        figures(&one_in),
        [(None, None, Some(106_265)), (None, None, Some(106_265))]
    );
    assert_eq!(one_in.shown.count, 5);
    // Three in and three out: both sides are shown.
    let three = month(&[100, 200, 300, -1, -2, -3], &[]).folded().unwrap();
    assert_eq!(figures(&three)[0], (Some(600), Some(6), None));
    // A category's refund nets within it, so its one side stands for all of it.
    let netted = month(&[-1, -2, -3], &[("books", &[-4500, 4500, -800])])
        .folded()
        .unwrap();
    assert_eq!(figures(&netted)[0], (Some(0), Some(806), None));
}

/// Each bucket's sides hold three, but the month's money in less the one category's would be
/// the single payment the uncategorised side holds: every figure gives its net instead.
#[test]
fn a_side_is_never_found_by_subtraction() {
    let t = month(
        &[125_000, -1, -2, -3],
        &[("sales", &[10_000, 20_000, 30_000])],
    );
    assert_eq!((t.flow.count_in, t.flow.count_out), (4, 3));
    let f = t.folded().unwrap();
    assert_eq!(f.categories.len(), 2);
    for (money_in, money_out, net) in figures(&f) {
        assert_eq!((money_in, money_out), (None, None));
        assert!(net.is_some());
    }
    let shown = serde_json::to_value(&f).unwrap();
    assert!(!shown.to_string().contains("125000"), "{shown}");
}

/// Two accounts at one bank give the same header: each is read by its own mapping, and an
/// account with no mapping of its own is refused, not read by the other's.
#[test]
fn a_second_account_with_the_same_header_is_not_read_by_the_first_ones_mapping() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let refused = money
        .import(&fixture("mapped-everyday.csv"), None, "savings", NOW)
        .unwrap_err();
    assert!(refused.is::<Unknown>(), "{refused:#}");
    // A card account whose export has the same header reads spending positive, by its own.
    let card = Mapping {
        amount: Amount::SpendPositive("Amount".into()),
        currency: "AUD".into(),
        ..everyday()
    };
    let done = money
        .import(&fixture("mapped-everyday.csv"), Some(card), "card", NOW)
        .unwrap();
    assert_eq!((&*done.account, &*done.currency), ("card", "AUD"));
    let next = money
        .import(&fixture("mapped-overlap.csv"), None, "everyday", NOW)
        .unwrap();
    assert_eq!(
        (&*next.account, &*next.currency, next.added, next.held),
        ("everyday", "NZD", 2, 4)
    );
    let card = "SELECT count(*) FROM money_transactions WHERE account = 'card' AND amount = 550";
    assert_eq!(count(data.path(), card), 2);
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 2);
}

/// A card export read first as signed, then mapped again with spending positive: the second
/// writes nothing, since its rows would sit beside the first's with the other sign.
#[test]
fn a_corrected_mapping_is_refused_not_added_beside_the_wrong_rows() {
    let (data, money) = made();
    let signed = Mapping {
        amount: Amount::Signed("Amount".into()),
        ..card()
    };
    money
        .import(
            &fixture("card-first.csv"),
            Some(signed.clone()),
            "card",
            NOW,
        )
        .unwrap();
    let refused = money
        .import(&fixture("card-first.csv"), Some(card()), "card", NOW)
        .unwrap_err();
    assert!(
        format!("{refused}").contains("remove that account first"),
        "{refused}"
    );
    assert_eq!(amounts(data.path()), [4500, 550, 550]);
    // The same mapping again is no change; the corrected one reads once the account is gone.
    money
        .import(&fixture("card-first.csv"), Some(signed), "card", NOW)
        .unwrap();
    money.remove(Some("card")).unwrap();
    money
        .import(&fixture("card-first.csv"), Some(card()), "card", NOW)
        .unwrap();
    assert_eq!(amounts(data.path()), [-4500, -550, -550]);
}

/// An unquoted comma in a payee moves the figures right: the row is refused, not read short.
#[test]
fn a_row_with_more_cells_than_the_header_is_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,SAMPLE, 2,-84.20\n02/11/2026,SHORT\n02/11/2026,COFFEE CART,-5.50\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.refused, [2, 3]);
    assert_eq!(amounts(data.path()), [-550]);
    // A row one cell short of a header that ends in Balance is refused too.
    let short = b"Date,Description,Amount,Balance\n02/11/2026,A,-5.00\n02/11/2026,B,-1.00,10.00\n";
    let done = money.import(short, Some(everyday()), "short", NOW).unwrap();
    assert_eq!(done.refused, [2]);
}

/// Month first dates read with a day first mapping: one that will not read refuses the file,
/// and nothing is kept, the mapping neither. A file whose every date reads both ways says so.
#[test]
fn one_unreadable_date_refuses_the_whole_file() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n03/04/2026,A,-1.00\n03/15/2026,B,-2.00\n";
    let refused = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap_err();
    assert_eq!(refused.downcast_ref::<Unreadable>().unwrap().line, 3);
    for table in ["money_transactions", "money_layouts"] {
        let held = count(data.path(), &format!("SELECT count(*) FROM {table}"));
        assert_eq!(held, 0, "{table}");
    }
    // Every row refused keeps no mapping either.
    let none = b"Date,Description,Amount\n03/04/2026,A,x\n";
    assert!(
        money
            .import(none, Some(everyday()), "everyday", NOW)
            .is_err()
    );
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
    let both = money
        .import(
            b"Date,Description,Amount\n03/04/2026,A,-1.00\n05/05/2026,B,-1.00\n",
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert!(both.both_ways);
    // A day past the 12th reads one way only.
    let one = b"Date,Description,Amount\n03/04/2026,A,-1.00\n25/11/2026,B,-1.00\n";
    let one = money.import(one, Some(everyday()), "plain", NOW).unwrap();
    assert!(!one.both_ways);
}

/// An id column that names more than one transaction, or a row the bank reissued with another
/// amount, refuses the file by its line: never silently held as the first.
#[test]
fn a_repeated_id_with_another_amount_is_refused_not_dropped() {
    let (data, money) = made();
    let ids = Mapping {
        id: Some("Reference".into()),
        ..everyday()
    };
    let rent = b"Reference,Date,Description,Amount\nRENT,01/11/2026,RENT,-500.00\nRENT,01/12/2026,RENT,-500.00\n";
    let refused = money
        .import(rent, Some(ids.clone()), "everyday", NOW)
        .unwrap_err();
    assert!(
        format!("{refused}").starts_with("lines 2 and 3:"),
        "{refused}"
    );
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    let first = b"Reference,Date,Description,Amount\nA1,01/11/2026,SHOP,-5.50\n";
    money.import(first, Some(ids), "everyday", NOW).unwrap();
    let reissued =
        b"Reference,Date,Description,Amount\nA2,02/11/2026,SHOP,-1.00\nA1,01/11/2026,SHOP,-6.00\n";
    let refused = money.import(reissued, None, "everyday", NOW).unwrap_err();
    assert!(format!("{refused}").starts_with("line 3:"), "{refused}");
    assert_eq!(amounts(data.path()), [-550]);
}

/// A row the bank marks pending is left out and counted; the posted row a later export holds,
/// on its own day and with its own words, is the one kept.
#[test]
fn a_pending_row_is_not_kept() {
    let (data, money) = made();
    let marked = Mapping {
        pending: Some(Pending {
            column: "Status".into(),
            word: "pending".into(),
        }),
        ..everyday()
    };
    let today = b"Date,Description,Amount,Status\n03/11/2026,CARD PURCHASE,-12.00,Pending\n02/11/2026,COFFEE CART,-5.50,Posted\n";
    let done = money.import(today, Some(marked), "everyday", NOW).unwrap();
    assert_eq!((done.read, done.added, done.pending), (2, 1, 1));
    let later = b"Date,Description,Amount,Status\n04/11/2026,EXAMPLE SHOP,-12.00,Posted\n02/11/2026,COFFEE CART,-5.50,Posted\n";
    let done = money.import(later, None, "everyday", NOW).unwrap();
    assert_eq!((done.added, done.held, done.pending), (1, 1, 0));
    assert_eq!(amounts(data.path()), [-550, -1200]);
}

/// Money turned on, then brain's data folder found inside a synced one: an import is refused.
#[test]
fn import_is_refused_once_the_data_folder_is_synced() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("Dropbox").join("brain");
    fs::create_dir_all(&data).unwrap();
    let money = made_at(&data);
    Connection::open(data.join(files::BRAIN))
        .unwrap()
        .execute(
            "INSERT INTO money_settings(key, value) VALUES ('money', 'on')",
            [],
        )
        .unwrap();
    let refused = money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap_err();
    assert!(format!("{refused}").contains("synced"), "{refused}");
    assert_eq!(count(&data, "SELECT count(*) FROM money_transactions"), 0);
}

#[test]
fn a_blank_account_or_rule_is_refused() {
    let (data, money) = made();
    for account in ["", "  "] {
        let refused = money
            .import(
                &fixture("mapped-everyday.csv"),
                Some(everyday()),
                account,
                NOW,
            )
            .unwrap_err();
        assert!(format!("{refused}").contains("blank"), "{refused}");
    }
    assert!(money.remove(Some(" ")).is_err());
    for (words, category) in [
        ("", Some("cafe")),
        (" !! ", Some("cafe")),
        ("coffee", Some(" ")),
    ] {
        assert!(
            money.rule_add(words, category).is_err(),
            "{words:?} {category:?}"
        );
    }
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_rules"), 0);
    assert_eq!(
        count(data.path(), "SELECT count(*) FROM money_transactions"),
        0
    );
}

/// A header on line 20 is found; one on line 21 is past where brain looks.
#[test]
fn a_header_past_line_20_is_unknown() {
    let (_data, money) = made();
    let file = |above: usize| {
        let mut f = "Account summary\n".repeat(above);
        f.push_str("Date,Description,Amount\n02/11/2026,A,-1.00\n");
        f
    };
    let done = money
        .import(file(19).as_bytes(), Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.added, 1);
    assert!(
        money
            .import(file(19).as_bytes(), None, "everyday", NOW)
            .is_ok()
    );
    let refused = money
        .import(file(20).as_bytes(), None, "everyday", NOW)
        .unwrap_err();
    assert!(refused.is::<Unknown>(), "{refused:#}");
    assert!(
        money
            .import(file(20).as_bytes(), Some(everyday()), "everyday", NOW)
            .is_err()
    );
}

/// Where a point groups thousands, `1.000` is a thousand: no figure in two decimals.
#[test]
fn a_three_digit_fraction_is_not_read_as_cents() {
    for (cell, decimals, want) in [
        ("1.000", 2, None),
        ("1.000", 0, None),
        ("0,500", 2, None),
        ("01,000", 2, None),
        ("1.000", 3, Some(1000)),
        ("1,000.00", 2, Some(100_000)),
        ("0.50", 2, Some(50)),
    ] {
        assert_eq!(minor_units(cell, decimals), want, "{cell:?} in {decimals}");
    }
}

/// A spreadsheet on Windows saves a CSV in Windows-1252: its accented payee reads as the same
/// words as the UTF-8 file's, so the row is held once and a rule with the accent places it.
#[test]
fn a_windows_1252_payee_matches_its_utf8_self() {
    let (data, money) = made();
    let utf8 = "Date,Description,Amount\n02/11/2026,CAF\u{c9} M\u{c4}NUKA,-5.50\n";
    let cp1252 = b"Date,Description,Amount\n02/11/2026,CAF\xC9 M\xC4NUKA,-5.50\n";
    let apostrophe = b"Date,Description,Amount\n03/11/2026,KAI\x92S BAKERY,-4.00\n";
    let done = money
        .import(utf8.as_bytes(), Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.added, 1);
    let done = money.import(cp1252, None, "everyday", NOW).unwrap();
    assert_eq!((done.added, done.held), (0, 1));
    money.rule_add("caf\u{e9}", Some("cafe")).unwrap();
    let placed: Vec<_> = money.months(None, None).unwrap()[0]
        .categories
        .iter()
        .map(|c| c.category.clone())
        .collect();
    assert_eq!(placed, [Some("cafe".to_string())]);
    // 0x92 is a right quote in Windows-1252, not the control Latin-1 would make it.
    money.import(apostrophe, None, "everyday", NOW).unwrap();
    let kept = records(data.path());
    assert_eq!(kept.last().unwrap().3, "KAI\u{2019}S BAKERY");
    let utf16 = b"\xFF\xFED\x00a\x00";
    let refused = money.import(utf16, None, "everyday", NOW).unwrap_err();
    assert!(format!("{refused}").contains("UTF-16"), "{refused}");
}

/// A file with a Currency column of its own: a row in another currency than the mapping names
/// is refused, never read as it.
#[test]
fn a_row_in_another_currency_is_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,Currency\n02/11/2026,A,-5.50,NZD\n02/11/2026,B,-9.00,usd\n02/11/2026,C,-1.00,nzd\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.refused, [3]);
    assert_eq!(amounts(data.path()), [-550, -100]);
}

#[test]
fn an_account_label_matches_whatever_its_case() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "Everyday",
            NOW,
        )
        .unwrap();
    let again = money
        .import(&fixture("mapped-everyday.csv"), None, " everyday ", NOW)
        .unwrap();
    assert_eq!(
        (again.account.as_str(), again.added, again.held),
        ("everyday", 0, 5)
    );
    assert_eq!(money.remove(Some("EVERYDAY ")).unwrap().records, 5);
    assert_eq!(
        count(data.path(), "SELECT count(*) FROM money_transactions"),
        0
    );
}

/// In a debit and a credit column each figure is positive: a negative one is a reversal whose
/// meaning brain does not guess, so the row is refused.
#[test]
fn a_negative_debit_is_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Debit,Credit\n02/11/2026,A,-7.00,\n02/11/2026,B,,-3.00\n02/11/2026,C,5.50,\n";
    let done = money.import(file, Some(split()), "everyday", NOW).unwrap();
    assert_eq!(done.refused, [2, 3]);
    assert_eq!(amounts(data.path()), [-550]);
}

/// A data folder that is a link into a synced folder, or a synced folder's name in another
/// case, is refused as the synced folder is.
#[cfg(unix)]
#[test]
fn a_linked_folder_into_a_synced_one_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let synced = root.path().join("Dropbox");
    fs::create_dir_all(synced.join("brain")).unwrap();
    let home = root.path().join("home");
    std::os::unix::fs::symlink(&synced, &home).unwrap();
    let money = made_at(&home.join("brain"));
    let refused = money.set_switch(Switch::On).unwrap_err();
    assert!(format!("{refused}").contains("synced"), "{refused}");
    let lower = root.path().join("dropbox (work)").join("brain");
    fs::create_dir_all(&lower).unwrap();
    assert!(made_at(&lower).set_switch(Switch::On).is_err());
}

/// Two rows of 0.00 and one payment: the payment would be the month's net, so rows of nothing
/// count for nothing and the month is left out; in a category they fold it into other.
#[test]
fn a_row_of_nothing_does_not_count_towards_the_floor() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n02/10/2026,FEE WAIVED,0.00\n03/10/2026,FEE WAIVED,0.00\n04/10/2026,INVOICE 0007,500.00\n02/11/2026,A,-1.00\n03/11/2026,B,-2.00\n04/11/2026,C,-3.00\n05/11/2026,CARD CHECK,0.00\n06/11/2026,CARD CHECK,0.00\n07/11/2026,CARD SHOP,-9.00\n";
    money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    money.rule_add("card", Some("shop")).unwrap();
    let months = money.months(None, None).unwrap();
    let [october, november] = &months[..] else {
        panic!("{months:?}")
    };
    assert_eq!(october.flow.count, 1);
    assert_eq!(october.clone().folded(), None);
    let shop = november
        .categories
        .iter()
        .find(|c| c.category.is_some())
        .unwrap();
    assert_eq!((shop.flow.count, shop.flow.money_out), (1, 900));
    let shown = november.clone().folded().unwrap();
    assert!(
        shown.categories.iter().all(|c| c.category.is_none()),
        "{shown:?}"
    );
    assert_eq!(shown.other.map(|o| o.count), Some(4));
}

/// A bank that ends every row with a comma is read; a row shifted by an unquoted comma into an
/// empty last column, among rows that are not, is refused, not read as the shifted cell.
#[test]
fn a_shifted_row_with_an_empty_last_column_is_refused() {
    let (data, money) = made();
    let mapping = Mapping {
        description: vec!["Description".into()],
        ..everyday()
    };
    let shifted = b"Date,Description,Amount,Reference\n02/11/2026,SMITH, 2,-84.20,\n02/11/2026,COFFEE CART,-5.50,R1\n";
    let done = money
        .import(shifted, Some(mapping.clone()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.refused, [2]);
    assert_eq!(amounts(data.path()), [-550]);
    let trailing = b"Date,Description,Amount\n02/11/2026,A,-1.00,\n03/11/2026,B,-2.00,\n";
    let done = money
        .import(trailing, Some(mapping), "trailing", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.len()), (2, 0));
}

#[test]
fn an_id_twice_in_one_file_is_refused_whatever_its_amount() {
    let (data, money) = made();
    let ids = Mapping {
        id: Some("Id".into()),
        ..everyday()
    };
    let same = b"Id,Date,Description,Amount\nA1,02/11/2026,SHOP,-5.50\nA2,02/11/2026,SHOP,-1.00\nA1,02/11/2026,SHOP,-5.50\n";
    let refused = money.import(same, Some(ids), "everyday", NOW).unwrap_err();
    let said = format!("{refused}");
    assert!(
        said.starts_with("lines 2 and 4:") && said.contains("may not be"),
        "{said}"
    );
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// An account read from one layout, then another layout of the same bank over the same days:
/// its rows would match nothing held, so it is refused; over later days it is taken.
#[test]
fn a_second_layout_over_held_days_is_refused() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let other = Mapping {
        date: "Posted".into(),
        description: vec!["Payee".into()],
        ..everyday()
    };
    let over =
        b"Posted,Payee,Amount\n05/11/2026,FUEL STOP EXAMPLE,-92.15\n09/11/2026,COFFEE CART,-5.50\n";
    let refused = money
        .import(over, Some(other.clone()), "everyday", NOW)
        .unwrap_err();
    let said = format!("{refused}");
    assert!(
        said.contains("the day after its last record (2026-11-05)"),
        "{said}"
    );
    assert_eq!(amounts(data.path()).len(), 5);
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 1);
    let later =
        b"Posted,Payee,Amount\n06/11/2026,COFFEE CART,-5.50\n09/11/2026,COFFEE CART,-5.50\n";
    let done = money.import(later, Some(other), "everyday", NOW).unwrap();
    assert_eq!(done.added, 2);
}

/// Only a day first mapping can be read the other way round: a year first file is not warned
/// about, whatever its days.
#[test]
fn a_year_first_file_is_not_warned_about() {
    let (_data, money) = made();
    let year_first = Mapping {
        date_format: "y-m-d".into(),
        ..everyday()
    };
    let file = b"Date,Description,Amount\n2026-03-04,A,-1.00\n2026-05-06,B,-1.00\n";
    let done = money
        .import(file, Some(year_first), "everyday", NOW)
        .unwrap();
    assert!(!done.both_ways);
}

/// The warning comes once, with the mapping it is about: a later file read by the kept mapping,
/// or the same mapping named again, says nothing more.
#[test]
fn a_kept_mapping_does_not_warn_again() {
    let (_data, money) = made();
    let first = money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert!(first.both_ways);
    let kept = money
        .import(&fixture("mapped-overlap.csv"), None, "everyday", NOW)
        .unwrap();
    assert!(!kept.both_ways);
    let named = money
        .import(
            &fixture("mapped-overlap.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    assert!(!named.both_ways);
}

/// One payment out among three in: money out would be that payment, so every figure is a net.
#[test]
fn one_payment_out_gives_the_net_alone() {
    let f = month(&[100, 200, 300, -500], &[]).folded().unwrap();
    assert_eq!(
        figures(&f),
        [(None, None, Some(100)), (None, None, Some(100))]
    );
}

/// The month's sides and every kept category's are long enough, but `other` holds one payment
/// in: shown apart, other's money in would be it, so every figure is a net.
#[test]
fn a_short_side_in_other_hides_the_split() {
    let t = month(
        &[],
        &[
            ("sales", &[1, 2, 3]),
            ("a", &[500]),
            ("b", &[-1, -2]),
            ("c", &[-3, -4, -5]),
        ],
    );
    assert!(t.flow.count_in >= FEWEST && t.flow.count_out >= FEWEST);
    let f = t.folded().unwrap();
    assert_eq!(f.other.map(|o| o.count), Some(3));
    for (money_in, money_out, net) in figures(&f) {
        assert_eq!((money_in, money_out), (None, None));
        assert!(net.is_some());
    }
}

/// A removed payee is gone from the live write ahead log, not only from the tables; while
/// another reader holds the log, the removal says it could not empty it.
#[test]
fn a_removed_payee_is_not_in_the_live_log() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let log = data.path().join(format!("{}-wal", files::BRAIN));
    let held = || {
        let bytes = fs::read(&log).unwrap_or_default();
        bytes.windows(15).any(|w| w == b"EXAMPLE WIDGETS")
    };
    assert!(
        held(),
        "the import's pages are not in the log, so this test proves nothing"
    );
    let removed = money.remove(Some("everyday")).unwrap();
    assert_eq!((removed.records, removed.log_emptied), (5, true));
    assert!(!held());

    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let reader = Connection::open(data.path().join(files::BRAIN)).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    let removed = money.remove(Some("everyday")).unwrap();
    assert_eq!((removed.records, removed.log_emptied), (5, false));
}

/// A quote opened in a cell and closed rows later, or never, joins rows into one cell: the file
/// is refused by its line, never read short.
#[test]
fn a_stray_quote_never_joins_two_rows() {
    let (data, money) = made();
    let closed = b"Date,Description,Amount\n02/11/2026,\"SAMPLE GROCER,-84.20\n02/11/2026,COFFEE CART\",-5.50\n03/11/2026,FUEL,-9.00\n";
    let never = b"Date,Description,Amount\n02/11/2026,COFFEE CART,-5.50\n03/11/2026,\"SAMPLE GROCER,-84.20\n04/11/2026,FUEL,-9.00\n";
    for (file, line) in [(&closed[..], 2), (&never[..], 3)] {
        let refused = money
            .import(file, Some(everyday()), "everyday", NOW)
            .unwrap_err();
        let said = format!("{refused}");
        assert!(said.starts_with(&format!("line {line}:")), "{said}");
    }
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

#[test]
fn a_column_named_twice_is_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,Amount\n02/11/2026,A,-5.50,5.50\n";
    let refused = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap_err();
    assert!(format!("{refused}").contains("Amount twice"), "{refused}");
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// The word that marks a row pending is matched without case, so naming it in another case is
/// the same mapping, not a changed one.
#[test]
fn a_pending_word_in_another_case_is_the_same_mapping() {
    let (_data, money) = made();
    let marked = |word: &str| Mapping {
        pending: Some(Pending {
            column: "Status".into(),
            word: word.into(),
        }),
        ..everyday()
    };
    let file =
        b"Date,Description,Amount,Status\n02/11/2026,A,-5.50,Posted\n03/11/2026,B,-1.00,PENDING\n";
    money
        .import(file, Some(marked("Pending")), "everyday", NOW)
        .unwrap();
    let again = money
        .import(file, Some(marked(" PENDING ")), "everyday", NOW)
        .unwrap();
    assert_eq!((again.held, again.pending), (1, 1));
}
