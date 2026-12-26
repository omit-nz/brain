use std::fs;
use std::path::Path;

use brain_index::copies::{self, Copied};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_money::{
    Amount, BRAIN_MONEY_MIGRATIONS, FEWEST, Flow, Folded, Mapping, Money, Off, Switch, Totals,
};
use jiff::civil::date;
use rusqlite::Connection;
use serde_json::Value;

pub(crate) const NOW: i64 = 1_766_000_000_000;

pub(crate) fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

/// Brain's data folder at `data`, made by a writer with the money namespace.
pub(crate) fn made_at(data: &Path) -> Money {
    let brain = data.join(files::BRAIN);
    drop(db::open(&brain, BRAIN_MONEY_MIGRATIONS, Durability::Full).unwrap());
    fs::write(data.join(files::BRAIN_MADE), "").unwrap();
    Money::open(data).unwrap()
}

/// A data folder a writer has made, with the money namespace, and money on.
pub(crate) fn made() -> (tempfile::TempDir, Money) {
    let data = tempfile::tempdir().unwrap();
    let money = made_at(data.path());
    money.set_switch(true).unwrap();
    (data, money)
}

pub(crate) fn everyday() -> Mapping {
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

pub(crate) fn preamble() -> Mapping {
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
pub(crate) fn card() -> Mapping {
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

pub(crate) fn count(data: &Path, sql: &str) -> i64 {
    Connection::open(data.join(files::BRAIN))
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

/// `(day, account, amount, description)` of every record, in the order kept.
pub(crate) fn records(data: &Path) -> Vec<(String, String, i64, String)> {
    let conn = Connection::open(data.join(files::BRAIN)).unwrap();
    let mut st = conn
        .prepare("SELECT day, account, amount, description FROM money_transactions ORDER BY id")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

pub(crate) fn amounts(data: &Path) -> Vec<i64> {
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
pub(crate) fn copy(data: &Path) -> std::path::PathBuf {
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
    let data = tempfile::tempdir().unwrap();
    let money = made_at(data.path());
    for switch in [Switch::Unasked, Switch::Off] {
        if switch == Switch::Off {
            money.set_switch(false).unwrap();
        }
        assert_eq!(money.switch().unwrap(), switch);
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
    money.set_switch(true).unwrap();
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

/// One purchase of `description` on one day, imported into `account`: how many records it added.
fn bought(money: &Money, account: &str, description: &str) -> usize {
    let file = format!("Date,Description,Amount\n02/11/2026,{description},-10.00\n");
    let done = money.import(file.as_bytes(), Some(everyday()), account, NOW);
    done.unwrap().added
}

/// A size is no card number: two payees that differ only there are two, so a purchase of the
/// second, in a later file of the same day, is added.
#[test]
fn a_size_in_a_description_tells_two_payees_apart() {
    let (_data, money) = made();
    for (first, second) in [
        ("6x330", "4x500"),
        ("2x40", "2X60"),
        ("90x45x18", "90x45x36"),
    ] {
        let of = |size: &str| bought(&money, first, &format!("TIMBER {size} YARD"));
        assert_eq!((of(first), of(second), of(second)), (1, 1, 0), "{second}");
    }
}

/// A masked card number is left out wherever a bank prints it, in each form, so the same purchase
/// printed another way is held already.
#[test]
fn a_masked_card_is_left_out_wherever_it_stands() {
    let (_data, money) = made();
    for card in [
        "9999-****-****-0000",
        "****0000",
        "999999******0000",
        "xxxx-xxxx-xxxx-0000",
        "XXXXXXXXXXXX0000",
        "9999 **** **** 0000",
    ] {
        // Printed in groups, its digits stand apart and stay, as they would beside any word.
        let plain = if card.contains(' ') { "9999 0000" } else { "" };
        assert_eq!(bought(&money, card, &format!("COFFEE {plain} CART")), 1);
        assert_eq!(
            bought(&money, card, &format!("COFFEE {card} CART")),
            0,
            "{card}"
        );
        if plain.is_empty() {
            assert_eq!(
                bought(&money, card, &format!("{card} COFFEE CART")),
                0,
                "{card}"
            );
            assert_eq!(
                bought(&money, card, &format!("COFFEE CART {card}")),
                0,
                "{card}"
            );
        }
    }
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
    money.set_switch(false).unwrap();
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

/// A synced folder is known by the start of its name, in any case.
#[test]
fn money_lives_outside_a_synced_folder() {
    let root = tempfile::tempdir().unwrap();
    for name in ["Dropbox (Personal)", "dropbox (work)"] {
        let data = root.path().join(name).join("brain");
        fs::create_dir_all(&data).unwrap();
        let money = made_at(&data);
        let refused = money.set_switch(true).unwrap_err();
        assert!(format!("{refused}").contains("synced"), "{refused}");
        assert_eq!(money.switch().unwrap(), Switch::Unasked);
    }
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

pub(crate) fn split() -> Mapping {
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

/// A row that cannot be written fails the import whole, which says so before why: no row is kept,
/// and no mapping.
#[test]
fn a_row_that_cannot_be_written_keeps_nothing() {
    let (data, money) = made();
    Connection::open(data.path().join(files::BRAIN))
        .unwrap()
        .execute_batch("CREATE UNIQUE INDEX one ON money_transactions(amount)")
        .unwrap();
    let file = b"Date,Description,Amount\n01/11/2026,SHOP,-5.50\n02/11/2026,CAFE,-5.50\n";
    let refused = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap_err();
    assert_eq!(
        format!("{refused:#}"),
        "line 3: this row could not be written; nothing was kept: UNIQUE constraint failed: \
         money_transactions.amount"
    );
    for table in ["money_transactions", "money_layouts"] {
        let held = format!("SELECT count(*) FROM {table}");
        assert_eq!(count(data.path(), &held), 0, "{table}");
    }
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

/// A data folder that is a link into a synced folder is refused as the synced folder is.
#[cfg(unix)]
#[test]
fn a_linked_folder_into_a_synced_one_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let synced = root.path().join("Dropbox");
    fs::create_dir_all(synced.join("brain")).unwrap();
    let home = root.path().join("home");
    std::os::unix::fs::symlink(&synced, &home).unwrap();
    let money = made_at(&home.join("brain"));
    let refused = money.set_switch(true).unwrap_err();
    assert!(format!("{refused}").contains("synced"), "{refused}");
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
    // The test's own short wait: the removal gives up on the log in a tenth of a second.
    money
        .set_busy(std::time::Duration::from_millis(100))
        .unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    let removed = money.remove(Some("everyday")).unwrap();
    assert_eq!((removed.records, removed.log_emptied), (5, false));
}

/// A live log that cannot be emptied still leaves the copies scrubbed, and the removal says
/// what it could not do.
#[test]
fn a_log_that_will_not_empty_still_scrubs_the_copies() {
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
    let refused = money
        .remove_with(Some("everyday"), |_| anyhow::bail!("disk full"))
        .unwrap_err();
    let said = format!("{refused}");
    assert!(said.starts_with("5 records were removed here"), "{said}");
    assert!(said.contains("live log (disk full)"), "{said}");
    let held: i64 = Connection::open(&copied)
        .unwrap()
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
}

/// A second numbered copy of the live record, as an older day's would be.
fn second_copy(data: &Path) -> std::path::PathBuf {
    let path = data.join(files::BRAIN_COPIES).join("2.2026-12-20.db");
    Connection::open(data.join(files::BRAIN))
        .unwrap()
        .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
        .unwrap();
    path
}

fn setting(copy: &Path, key: &str) -> Option<String> {
    Connection::open(copy)
        .unwrap()
        .query_row(
            "SELECT value FROM money_settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .ok()
}

/// One copy that cannot be changed does not keep money's off, or the assistant's, from any
/// other: both keys go in one pass.
#[test]
fn money_off_reaches_the_other_copies_when_one_fails() {
    let (data, money) = made();
    money.set_assistant(true).unwrap();
    let held = copy(data.path());
    let other = second_copy(data.path());
    let lock = Connection::open(&held).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let said = format!("{:#}", money.set_switch(false).unwrap_err());
    assert!(said.starts_with(OFF_MISSED), "{said}");
    assert_eq!(setting(&other, "money").as_deref(), Some("off"));
    assert_eq!(setting(&other, "assistant").as_deref(), Some("off"));
    assert_eq!(money.switch().unwrap(), Switch::Off);
    money.set_switch(true).unwrap();
    assert!(!money.assistant().unwrap());
}

/// The assistant's yes is refused once money is off, and money on again does not make it one.
#[test]
fn a_yes_given_after_money_went_off_is_refused() {
    let (_data, money) = made();
    money.set_switch(false).unwrap();
    let refused = money.set_assistant(true).unwrap_err();
    assert!(refused.is::<Off>(), "{refused:#}");
    money.set_switch(true).unwrap();
    assert!(!money.assistant().unwrap());
}

/// Copies that cannot be scrubbed are said, with the count removed here, and so is a live log
/// another reader holds.
#[test]
fn copies_that_cannot_be_reached_are_said() {
    let (data, money) = made();
    money
        .import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let held = copy(data.path());
    let lock = Connection::open(&held).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let reader = Connection::open(data.path().join(files::BRAIN)).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    money
        .set_busy(std::time::Duration::from_millis(100))
        .unwrap();
    let said = format!("{}", money.remove(Some("everyday")).unwrap_err());
    assert!(said.starts_with("5 records were removed here"), "{said}");
    assert!(said.contains(COPY_MISSED), "{said}");
    assert!(said.contains("still in its live log"), "{said}");
}

/// What an off or a removal that cannot reach every copy says of it: what is known, no more.
const COPY_MISSED: &str = "a copy or kept store could not be checked or changed";
/// What such an off says: off here, one that may still be on, and the way to finish. One wording
/// for money's off and the assistant's.
const OFF_MISSED: &str = "it is off here, but a copy or kept store could not be checked or changed and may still say on; run this again to finish";

/// The assistant's off alone, with a copy that cannot be changed, says the same.
#[test]
fn an_off_that_misses_a_copy_says_so() {
    let (data, money) = made();
    money.set_assistant(true).unwrap();
    let held = copy(data.path());
    let lock = Connection::open(&held).unwrap();
    lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let said = format!("{:#}", money.set_assistant(false).unwrap_err());
    assert!(said.starts_with(OFF_MISSED), "{said}");
    assert!(!money.assistant().unwrap());
}

/// Puts a link among the kept stores, which a scrub does not follow, and gives its path.
#[cfg(unix)]
fn link_among_the_kept(data: &Path) -> std::path::PathBuf {
    let archive = data.join(files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let link = archive.join("hours.db.1");
    std::os::unix::fs::symlink(data, &link).unwrap();
    link
}

/// A link among the kept stores is all that was not looked into: the off names it, turns the
/// daily copy off, and does not say that a daily copy is on.
#[cfg(unix)]
#[test]
fn an_off_that_meets_a_link_does_not_say_a_copy_is_on() {
    let (data, money) = made();
    money.set_assistant(true).unwrap();
    let good = copy(data.path());
    let link = link_among_the_kept(data.path());
    let said = format!("{:#}", money.set_switch(false).unwrap_err());
    assert_eq!(setting(&good, "money").as_deref(), Some("off"));
    assert_eq!(setting(&good, "assistant").as_deref(), Some("off"));
    assert!(said.contains(link.to_str().unwrap()), "{said}");
    assert!(!said.contains("daily copy"), "{said}");
    assert!(said.starts_with(OFF_MISSED), "{said}");
}

/// The same for a removal: the daily copy is emptied, and is not said to be out of reach.
#[cfg(unix)]
#[test]
fn a_removal_that_meets_a_link_does_not_blame_the_daily_copies() {
    let (data, money) = made();
    let file = fixture("mapped-everyday.csv");
    money
        .import(&file, Some(everyday()), "everyday", NOW)
        .unwrap();
    let good = copy(data.path());
    let link = link_among_the_kept(data.path());
    let said = format!("{:#}", money.remove(Some("everyday")).unwrap_err());
    let held: i64 = Connection::open(&good)
        .unwrap()
        .query_row("SELECT count(*) FROM money_transactions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
    assert!(said.starts_with("5 records were removed here"), "{said}");
    assert!(said.contains(link.to_str().unwrap()), "{said}");
    assert!(!said.contains("daily copies"), "{said}");
    assert!(said.contains(COPY_MISSED), "{said}");
}

/// With money off, an import says so before anything about the file.
#[test]
fn money_off_is_said_before_anything_about_the_file() {
    let (_data, money) = made();
    money.set_switch(false).unwrap();
    let refused = money
        .import(b"\xFF\xFEa\x00", Some(everyday()), "everyday", NOW)
        .unwrap_err();
    assert!(refused.is::<Off>(), "{refused:#}");
}

/// A file is read into its rows before the write lock is asked for: one that does not read is
/// refused as such while another change holds the lock.
#[test]
fn a_file_is_read_before_the_write_lock_is_taken() {
    let (data, money) = made();
    let blocker = Connection::open(data.path().join(files::BRAIN)).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    money
        .set_busy(std::time::Duration::from_millis(100))
        .unwrap();
    let refused = money
        .import(b"\xFF\xFEa\x00", Some(everyday()), "everyday", NOW)
        .unwrap_err();
    assert!(format!("{refused}").contains("UTF-16"), "{refused:#}");
}

/// A rule with no words, which only another hand could have written, places nothing.
#[test]
fn a_rule_with_no_words_places_nothing() {
    let (data, money) = made();
    let file = fixture("mapped-everyday.csv");
    money
        .import(&file, Some(everyday()), "everyday", NOW)
        .unwrap();
    let plain = placed(&money);
    Connection::open(data.path().join(files::BRAIN))
        .unwrap()
        .execute(
            "INSERT INTO money_rules(words, category) VALUES (' - ', 'none')",
            [],
        )
        .unwrap();
    assert_eq!(placed(&money), plain);
}

/// Says a loop is done once it goes out of scope.
struct Stop<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A month's totals, and a week's numbers with their months, are each read from one moment of the
/// record, while another hand changes a rule and the rows it places together, over and over.
#[test]
fn totals_and_numbers_are_each_of_one_moment() {
    let (data, money) = made();
    let row = |words: &str| {
        format!(
            "INSERT INTO money_transactions(account, day, currency, amount, description, matched,
             layout, imported_ms) VALUES ('a', '2026-12-21', 'NZD', -100, '{words}', '{words}',
             'l', 0);"
        )
    };
    let clear = "BEGIN IMMEDIATE; DELETE FROM money_rules; DELETE FROM money_transactions;";
    let turn = |words: &str, rows: usize| {
        format!(
            "{clear} INSERT INTO money_rules(words, category) VALUES ('{words}', 'c'); {} COMMIT;",
            row(words).repeat(rows)
        )
    };
    let (one, two) = (turn("shop", 1), turn("mall", 2));
    let path = data.path().join(files::BRAIN);
    let done = std::sync::atomic::AtomicBool::new(false);
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    std::thread::scope(|s| {
        s.spawn(|| {
            let hand = Connection::open(&path).unwrap();
            hand.execute_batch("PRAGMA synchronous = OFF").unwrap();
            while !done.load(relaxed) {
                hand.execute_batch(&one).unwrap();
                hand.execute_batch(&two).unwrap();
            }
        });
        // Ends the writer however this ends, a panic too, so the scope never waits for it.
        let _stop = Stop(&done);
        let mut torn = Vec::new();
        for _ in 0..3_000 {
            for month in money.months(None, None).unwrap() {
                if month.categories.iter().any(|c| c.category.is_none()) {
                    torn.push("months");
                }
            }
            let numbers = money.numbers(date(2026, 12, 21)).unwrap();
            let count = |t: &[Totals]| t.iter().map(|t| t.flow.count).sum::<i64>();
            if count(&numbers.totals) != count(&numbers.months) {
                torn.push("numbers");
            }
        }
        torn.dedup();
        assert_eq!(torn, Vec::<&str>::new());
    });
}

/// Runs `work` on its own `Money` in another thread while a second connection holds the write
/// lock with money's off written and not yet committed, then commits. A thread that looks at the
/// switch inside its own change waits for the commit and sees the off. One that is slow to start
/// sees it too, so the test can pass on a slow machine where the guard is gone, but never fail
/// where it holds.
fn while_an_off_waits<T: Send + 'static>(
    data: &Path,
    work: impl FnOnce(Money) -> T + Send + 'static,
) -> T {
    let blocker = Connection::open(data.join(files::BRAIN)).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    blocker
        .execute(
            "UPDATE money_settings SET value = 'off' WHERE key = 'money'",
            [],
        )
        .unwrap();
    let (started, wait) = std::sync::mpsc::channel();
    let path = data.to_path_buf();
    let thread = std::thread::spawn(move || {
        let money = Money::open(&path).unwrap();
        started.send(()).unwrap();
        work(money)
    });
    wait.recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    blocker.execute_batch("COMMIT").unwrap();
    thread.join().unwrap()
}

/// A yes that waits behind an off is refused: the switch is looked at in the change that
/// keeps the yes.
#[test]
fn a_yes_waiting_on_an_off_is_refused() {
    let (data, _money) = made();
    let said = while_an_off_waits(data.path(), |money| money.set_assistant(true));
    let refused = said.unwrap_err();
    assert!(refused.is::<Off>(), "{refused:#}");
    assert_ne!(
        setting(&data.path().join(files::BRAIN), "assistant").as_deref(),
        Some("on")
    );
}

/// An import that waits behind an off is refused and keeps nothing.
#[test]
fn an_import_waiting_on_an_off_is_refused() {
    let (data, _money) = made();
    let done = while_an_off_waits(data.path(), |money| {
        money.import(
            &fixture("mapped-everyday.csv"),
            Some(everyday()),
            "everyday",
            NOW,
        )
    });
    let refused = done.unwrap_err();
    assert!(refused.is::<Off>(), "{refused:#}");
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

/// The assistant's yes is read only beside money's own: a record that says money off and the
/// assistant on, which no command leaves, still lets the assistant read nothing.
#[test]
fn the_assistant_reads_nothing_while_money_is_off() {
    let (data, money) = made();
    Connection::open(data.path().join(files::BRAIN))
        .unwrap()
        .execute_batch(
            "INSERT INTO money_settings(key, value) VALUES ('money', 'off'), ('assistant', 'on')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .unwrap();
    assert!(!money.assistant().unwrap());
}

/// The twelve months end with today's, not the Monday's: on Sunday 6 December 2026 the week began
/// on 30 November, and December is still among them.
#[test]
fn the_twelve_months_end_with_todays_month() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n15/12/2025,A,-1.00\n15/01/2026,B,-2.00\n30/11/2026,C,-4.00\n06/12/2026,D,-8.00\n";
    money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    let n = money.numbers(date(2026, 12, 6)).unwrap();
    assert_eq!(n.monday, "2026-11-30");
    let months: Vec<(&str, i64)> = n
        .months
        .iter()
        .map(|m| (m.period.as_str(), m.flow.money_out))
        .collect();
    assert_eq!(
        months,
        [("2026-01", 200), ("2026-11", 400), ("2026-12", 800)]
    );
}
