//! The reader: a bank's CSV export, its header, its rows and every way a row is refused.

use std::path::Path;

use brain_money::{Amount, Mapping, Money, Pending, Unknown, Unreadable, minor_units};

use crate::money::*;

#[test]
fn unknown_layout_is_refused_not_guessed() {
    let (data, money) = made();
    for file in ["unknown.csv", "mapped-everyday.csv"] {
        let refused = money
            .import(&fixture(file), None, "everyday", NOW)
            .unwrap_err();
        assert!(refused.is::<Unknown>(), "{file}: {refused:#}");
        let said = format!("{refused}");
        assert!(
            said.contains("--debit") && said.contains("--credit"),
            "{said}"
        );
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
        ("1.\u{e9}", 1, None),
        ("1", u32::MAX, None),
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
        .import(trailing, Some(mapping.clone()), "trailing", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.len()), (2, 0));
    // A header that ends with a comma where a row does not: the shifted row is as long as the
    // header, but a row that stops short of the header's comma says the bank does not end its
    // rows so, so the shifted one is refused.
    let header_comma = b"Date,Description,Amount,Reference,\n02/11/2026,SMITH, 2,-84.20,\n02/11/2026,COFFEE CART,-5.50,R1\n";
    let done = money
        .import(header_comma, Some(mapping), "header", NOW)
        .unwrap();
    assert_eq!(done.refused, [2]);
    assert_eq!(
        records(data.path())
            .into_iter()
            .filter(|r| r.1 == "header")
            .map(|r| r.2)
            .collect::<Vec<_>>(),
        [-550]
    );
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
    // Over a kept mapping with an id, imported with no flags, the advice is one that can be
    // followed: name the columns again, leaving out --id.
    let good = b"Id,Date,Description,Amount\nA1,02/11/2026,SHOP,-5.50\n";
    money
        .import(good, Some(ids_mapping()), "kept", NOW)
        .unwrap();
    let said = format!("{}", money.import(same, None, "kept", NOW).unwrap_err());
    assert!(
        said.contains("Name this file's columns again, leaving out --id"),
        "{said}"
    );
}

fn ids_mapping() -> Mapping {
    Mapping {
        id: Some("Id".into()),
        ..everyday()
    }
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
        said.contains("another layout on 2026-11-05, inside")
            && said.contains("the new layout's files first")
            && said.contains("Import only files whose days do not overlap"),
        "{said}"
    );
    assert_eq!(amounts(data.path()).len(), 5);
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 1);
    let later =
        b"Posted,Payee,Amount\n06/11/2026,COFFEE CART,-5.50\n09/11/2026,COFFEE CART,-5.50\n";
    let done = money
        .import(later, Some(other.clone()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.added, 2);
    // Held days with a gap between them are named as they are held, not as one last day: the
    // days of the gap are for the person to see to.
    let held = b"Date,Description,Amount\n01/11/2026,A,-1.00\n05/11/2026,B,-2.00\n20/11/2026,C,-3.00\n30/11/2026,D,-4.00\n";
    money.import(held, Some(everyday()), "gap", NOW).unwrap();
    let over = b"Posted,Payee,Amount\n01/11/2026,A,-1.00\n15/11/2026,E,-5.00\n";
    let refused = money.import(over, Some(other), "gap", NOW).unwrap_err();
    let said = format!("{refused}");
    assert!(
        said.contains("on 2 days from 2026-11-01 to 2026-11-05")
            && said.contains("a day held in part needs a look"),
        "{said}"
    );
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

/// A quote opened in a cell and closed rows later, or never, joins rows into one cell: the file
/// is refused by its line, never read short.
#[test]
fn a_stray_quote_never_joins_two_rows() {
    let (data, money) = made();
    let closed = b"Date,Description,Amount\n02/11/2026,\"SAMPLE GROCER,-84.20\n02/11/2026,COFFEE CART\",-5.50\n03/11/2026,FUEL,-9.00\n";
    let never = b"Date,Description,Amount\n02/11/2026,COFFEE CART,-5.50\n03/11/2026,\"SAMPLE GROCER,-84.20\n04/11/2026,FUEL,-9.00\n";
    // A cell that begins with the line break it opened: trimmed away, it would lose the next row.
    let trimmed = b"Date,Amount,Description\n02/11/2026,-1.00,\"\n03/11/2026,-2.00,FUEL\n";
    for (file, line) in [(&closed[..], 2), (&never[..], 3), (&trimmed[..], 2)] {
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

/// Layouts one and two of an account, the second with the bank's id.
fn layouts() -> (Mapping, Mapping) {
    let two = Mapping {
        id: Some("Id".into()),
        ..everyday()
    };
    (everyday(), two)
}

/// A file of layout one (no id) or two (an id) with a payment on each of `days` of November.
fn november(two: bool, days: std::ops::RangeInclusive<u32>) -> Vec<u8> {
    let mut file = String::from(if two {
        "Id,Date,Description,Amount\n"
    } else {
        "Date,Description,Amount\n"
    });
    for day in days {
        let id = if two {
            format!("T{day},")
        } else {
            String::new()
        };
        file.push_str(&format!("{id}{day:02}/11/2026,SHOP {day},-{day}.00\n"));
    }
    file.into_bytes()
}

/// A file is never read over a day its account holds from another layout, whichever came first
/// and whether or not its own layout is known: such rows match nothing held, so every one of
/// these would be counted twice.
#[test]
fn a_kept_layout_over_another_layouts_days_is_refused() {
    let (one, two) = layouts();
    let refused = |money: &Money, data: &Path, file: Vec<u8>, mapping: Option<Mapping>| {
        let before = amounts(data).len();
        let said = format!(
            "{}",
            money.import(&file, mapping, "everyday", NOW).unwrap_err()
        );
        assert!(
            said.contains("held from another layout") && said.contains("do not overlap"),
            "{said}"
        );
        assert_eq!(amounts(data).len(), before);
        said
    };

    // A normal month end: the bank adds an id column, and the next export in the new layout
    // runs from the start of the month.
    let (data, money) = made();
    money
        .import(&november(false, 2..=5), Some(one.clone()), "everyday", NOW)
        .unwrap();
    money
        .import(&november(true, 6..=9), Some(two.clone()), "everyday", NOW)
        .unwrap();
    let said = refused(&money, data.path(), november(true, 2..=30), None);
    assert!(
        said.contains("on 4 days from 2026-11-02 to 2026-11-05"),
        "{said}"
    );

    // Refused, removed and read again in either order: the layout read second is refused.
    for (first, second) in [
        ((false, 2..=5, &one), (true, 2..=9, &two)),
        ((true, 2..=9, &two), (false, 2..=5, &one)),
    ] {
        let (data, money) = made();
        let file = |(id, days, _): &(bool, std::ops::RangeInclusive<u32>, &Mapping)| {
            november(*id, days.clone())
        };
        money
            .import(&file(&first), Some(first.2.clone()), "everyday", NOW)
            .unwrap();
        refused(&money, data.path(), file(&second), Some(second.2.clone()));
        money.remove(Some("everyday")).unwrap();
        money
            .import(&file(&second), Some(second.2.clone()), "everyday", NOW)
            .unwrap();
        refused(&money, data.path(), file(&first), None);
    }

    // Layout one, then two over later days, then one again over all of them.
    let (data, money) = made();
    money
        .import(&november(false, 1..=5), Some(one), "everyday", NOW)
        .unwrap();
    money
        .import(&november(true, 6..=9), Some(two), "everyday", NOW)
        .unwrap();
    let said = refused(&money, data.path(), november(false, 1..=9), None);
    assert!(
        said.contains("on 4 days from 2026-11-06 to 2026-11-09"),
        "{said}"
    );
}

/// A quote left open in a column the mapping does not read still joins the rows after it into
/// one cell: the file is refused, not read as one row.
#[test]
fn a_stray_quote_in_an_unmapped_column_is_refused() {
    let (data, money) = made();
    let mut file =
        String::from("Date,Description,Amount,Reference\n02/11/2026,COFFEE CART,-5.50,\"INV 42\n");
    for day in 3..=12 {
        file.push_str(&format!("{day:02}/11/2026,SHOP,-1.00,R{day}\n"));
    }
    let refused = money
        .import(file.as_bytes(), Some(everyday()), "everyday", NOW)
        .unwrap_err();
    let said = format!("{refused}");
    assert!(said.starts_with("line 2:"), "{said}");
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

/// A refused row is named by the line it is on, whether the file ends its lines as Windows does
/// and whatever blank lines come before it.
#[test]
fn a_line_is_named_right_whatever_ends_it() {
    let (_data, money) = made();
    let unix = fixture("preamble-signed.csv");
    let windows = String::from_utf8(unix.clone())
        .unwrap()
        .replace('\n', "\r\n");
    let done = money
        .import(windows.as_bytes(), Some(preamble()), "windows", NOW)
        .unwrap();
    assert_eq!(done.refused, [10]);
    let gaps = b"Date,Description,Amount\n\n\n02/11/2026,A,-1.00\r\n\r\n03/11/2026,B,abc\n";
    let done = money.import(gaps, Some(everyday()), "gaps", NOW).unwrap();
    assert_eq!(done.refused, [6]);
    // An old Mac export ends each line with a carriage return alone.
    let mac = String::from_utf8(unix).unwrap().replace('\n', "\r");
    let done = money
        .import(mac.as_bytes(), Some(preamble()), "mac", NOW)
        .unwrap();
    assert_eq!(done.refused, [10]);
    let short = b"Date,Description,Amount\r02/11/2026,A,-1.00\r03/11/2026,B,abc\r";
    let done = money.import(short, Some(everyday()), "short", NOW).unwrap();
    assert_eq!(done.refused, [3]);
}

/// A bank that ends every row, and its header, with a comma: one row shifted by an unquoted
/// comma is refused alone, by its line, and the rest are read.
#[test]
fn one_shifted_row_does_not_refuse_a_trailing_comma_file() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,\n02/11/2026,COFFEE CART,-5.50,\n02/11/2026,SMITH, 2,-84.20,\n03/11/2026,FUEL,-9.00,\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![3]));
    assert_eq!(amounts(data.path()), [-550, -900]);
    // Without the header's own trailing comma, no row is read; the refusal names the line that
    // breaks the common length.
    let file = b"Date,Description,Amount\n02/11/2026,COFFEE CART,-5.50,\n02/11/2026,SMITH, 2,-84.20,\n03/11/2026,FUEL,-9.00,\n";
    let refused = money
        .import(file, Some(everyday()), "other", NOW)
        .unwrap_err();
    let said = format!("{refused}");
    assert!(
        said.contains("Line 3 has another number of cells than line 2"),
        "{said}"
    );
    // A short line under rows that end with a comma, as A's footer: it stops short of the
    // header's comma but has no date, so the rows are read and it alone is refused.
    let footer = b"Date,Description,Amount,\n02/11/2026,A,-1.00,\n03/11/2026,B,-2.00,\n,Total\n";
    let done = money
        .import(footer, Some(everyday()), "footer", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![4]));
    // The same footer where the date is the last named column: the footer has no date cell at
    // all, so it is passed over by its length before its date is looked at.
    let last = Mapping {
        date: "Date".into(),
        ..everyday()
    };
    let date_last = b"Description,Amount,Date,\nA,-1.00,02/11/2026,\nB,-2.00,03/11/2026,\n,Total\n";
    let done = money
        .import(date_last, Some(last), "date last", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![4]));
}

/// A summary line under rows that end with a comma, with no date of its own, does not say the
/// bank's rows stop short of the header's comma: the rows are read and it alone is refused.
#[test]
fn a_summary_line_does_not_refuse_a_trailing_comma_file() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,\n02/11/2026,COFFEE CART,-5.50,\n03/11/2026,FUEL,-9.00,\n,Closing balance,100.00\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![4]));
    assert_eq!(amounts(data.path()), [-550, -900]);
}

/// Where the mapping names an id column, a row with an empty id could not be told from the same
/// row given its id in a later export: the whole file is refused, and reads without --id.
#[test]
fn a_file_with_an_empty_id_is_refused() {
    let (data, money) = made();
    let (_, ids) = layouts();
    let file = b"Id,Date,Description,Amount\nA1,02/11/2026,SHOP,-1.00\n,02/11/2026,SHOP,-5.50\n";
    let refused = money.import(file, Some(ids), "everyday", NOW).unwrap_err();
    let said = format!("{refused}");
    assert!(
        said.starts_with("line 3:") && said.contains("Name its columns again, leaving out --id"),
        "{said}"
    );
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!(done.added, 2);
    // Over a kept mapping with an id, imported with no flags at all, the advice is still one
    // that can be followed: name the columns again, without --id.
    let good = b"Id,Date,Description,Amount\nA1,02/11/2026,SHOP,-1.00\n";
    money.import(good, Some(layouts().1), "kept", NOW).unwrap();
    let said = format!("{}", money.import(file, None, "kept", NOW).unwrap_err());
    assert!(
        said.contains("Name its columns again, leaving out --id"),
        "{said}"
    );
    // Followed to the end: the account holds this layout read with --id, so it is removed
    // first, and then the same file reads with its columns named without --id.
    money.remove(Some("kept")).unwrap();
    let done = money.import(file, Some(everyday()), "kept", NOW).unwrap();
    assert_eq!(done.added, 2);
}

/// A first file whose dates read the same either way keeps its mapping unwarned; the warning
/// comes with the first file it can be about, once, and never once that layout holds a day past
/// the 12th.
#[test]
fn the_warning_waits_for_a_file_it_can_be_about() {
    let (_data, money) = made();
    let file = |day: &str| format!("Date,Description,Amount\n{day},A,-1.00\n").into_bytes();
    let same = money
        .import(&file("05/05/2026"), Some(everyday()), "everyday", NOW)
        .unwrap();
    assert!(!same.both_ways);
    let warned = money
        .import(&file("03/04/2026"), None, "everyday", NOW)
        .unwrap();
    assert!(warned.both_ways);
    let again = money
        .import(&file("04/03/2026"), None, "everyday", NOW)
        .unwrap();
    assert!(!again.both_ways);
    // A day past the 12th settles the order.
    money
        .import(&file("13/05/2026"), Some(everyday()), "settled", NOW)
        .unwrap();
    let settled = money
        .import(&file("03/04/2026"), None, "settled", NOW)
        .unwrap();
    assert!(!settled.both_ways);
}

/// A day past the 12th settles the order of the layout that read it, not of another: a new
/// layout whose dates read both ways is warned about though the old one holds such a day.
#[test]
fn a_new_layout_is_warned_about_whatever_another_layout_holds() {
    let (_data, money) = made();
    let mut november = String::from("Date,Description,Amount\n");
    for day in 1..=30 {
        november.push_str(&format!("{day:02}/11/2026,SHOP {day},-1.00\n"));
    }
    money
        .import(november.as_bytes(), Some(everyday()), "everyday", NOW)
        .unwrap();
    let two = Mapping {
        date: "Posted".into(),
        description: vec!["Payee".into()],
        ..everyday()
    };
    let mut december = String::from("Posted,Payee,Amount\n");
    for day in 1..=9 {
        december.push_str(&format!("12/{day:02}/2026,SHOP,-2.00\n"));
    }
    let done = money
        .import(december.as_bytes(), Some(two), "everyday", NOW)
        .unwrap();
    assert!(done.both_ways);
}

/// A removal unmarks the warning with the records it asked about, for one account or all:
/// the layout read again is warned about again.
#[test]
fn a_removed_account_is_warned_about_again() {
    let (_data, money) = made();
    let file = |day: &str| format!("Date,Description,Amount\n{day},A,-1.00\n").into_bytes();
    for (account, all) in [("everyday", false), ("savings", true)] {
        let first = money
            .import(&file("03/04/2026"), Some(everyday()), account, NOW)
            .unwrap();
        assert!(first.both_ways);
        money
            .remove(if all { None } else { Some(account) })
            .unwrap();
        let again = money
            .import(&file("04/03/2026"), None, account, NOW)
            .unwrap();
        assert!(again.both_ways, "{account}");
    }
}

/// A mapping changed for a layout is judged by that layout's records only: an account that
/// holds only another layout's records takes it.
#[test]
fn a_changed_mapping_is_taken_where_only_another_layout_is_held() {
    let (data, money) = made();
    let one = b"Date,Description,Amount\n02/11/2026,A,-1.00\n";
    money
        .import(one, Some(everyday()), "everyday", NOW)
        .unwrap();
    money.remove(Some("everyday")).unwrap();
    let two = Mapping {
        date: "Posted".into(),
        description: vec!["Payee".into()],
        ..everyday()
    };
    money
        .import(
            b"Posted,Payee,Amount\n20/11/2026,B,-2.00\n",
            Some(two),
            "everyday",
            NOW,
        )
        .unwrap();
    let card = Mapping {
        amount: Amount::SpendPositive("Amount".into()),
        ..everyday()
    };
    let done = money
        .import(
            b"Date,Description,Amount\n02/12/2026,C,3.00\n",
            Some(card),
            "everyday",
            NOW,
        )
        .unwrap();
    assert_eq!(done.added, 1);
    assert_eq!(amounts(data.path()), [-200, -300]);
}

/// One byte that is not UTF-8 is read as Windows-1252 alone: the rest of the file reads as it
/// did, so a payee held from an earlier export is matched, not added again.
#[test]
fn one_broken_byte_does_not_count_the_other_rows_twice() {
    let (data, money) = made();
    money
        .import(
            "Date,Description,Amount\n02/11/2026,CAF\u{c9},-5.50\n".as_bytes(),
            Some(everyday()),
            "everyday",
            NOW,
        )
        .unwrap();
    let mut next = "Date,Description,Amount\n02/11/2026,CAF\u{c9},-5.50\n03/11/2026,M"
        .as_bytes()
        .to_vec();
    next.extend(b"\xC4NUKA,-3.00\n");
    let done = money.import(&next, None, "everyday", NOW).unwrap();
    assert_eq!((done.added, done.held), (1, 1));
    assert_eq!(
        records(data.path())
            .into_iter()
            .map(|r| r.3)
            .collect::<Vec<_>>(),
        ["CAF\u{c9}", "M\u{c4}NUKA"]
    );
}

/// A quote left open in the header row joins the rows after it into the header: the file is
/// refused by the header's line, and no layout is kept.
#[test]
fn a_stray_quote_in_the_header_is_refused() {
    let (data, money) = made();
    let closed = b"Date,Description,Amount,\"Notes\n02/11/2026,COFFEE CART,-5.50,\"\n03/11/2026,FUEL,-9.00,\n";
    let never = b"Date,Description,Amount,\"\n02/11/2026,A,-1.00\n";
    for file in [&closed[..], &never[..]] {
        let refused = money
            .import(file, Some(everyday()), "everyday", NOW)
            .unwrap_err();
        let said = format!("{refused}");
        assert!(said.starts_with("line 1:"), "{said}");
    }
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// A bank's corrected row refuses the file, and the advice works: a fresh download holds the
/// corrected row only, so after the removal every file imports.
#[test]
fn the_advice_on_a_corrected_row_can_be_followed() {
    let (data, money) = made();
    let (_, ids) = layouts();
    let file = |a7: &str, days: &[u32]| {
        let mut f = String::from("Id,Date,Description,Amount\n");
        for day in days {
            let amount = if *day == 5 { a7 } else { "-1.00" };
            let id = if *day == 5 {
                "A7".into()
            } else {
                format!("T{day}")
            };
            f.push_str(&format!("{id},{day:02}/11/2026,SHOP,{amount}\n"));
        }
        f.into_bytes()
    };
    let one = |a7| file(a7, &[1, 5, 30]);
    let two = file("-6.50", &[5, 20, 30]);
    money
        .import(&one("-5.50"), Some(ids.clone()), "everyday", NOW)
        .unwrap();
    let said = format!("{}", money.import(&two, None, "everyday", NOW).unwrap_err());
    assert!(
        said.contains(
            "download the account's files from the bank again, so that none holds the old row"
        ),
        "{said}"
    );
    money.remove(Some("everyday")).unwrap();
    money.import(&one("-6.50"), None, "everyday", NOW).unwrap();
    let done = money.import(&two, None, "everyday", NOW).unwrap();
    assert_eq!((done.added, done.held), (1, 2));
    assert_eq!(amounts(data.path()), [-100, -650, -100, -100]);
}

/// What a file none of whose rows reads is refused with, whichever of the two is the cause.
const NO_ROW: &str = "no row has a date and an amount this mapping reads, so either the columns or the date format are wrong, or the file holds no transactions; nothing was kept, the mapping neither.";

/// A quiet month's file, with a summary line alone or pending rows and a total, looks the same as
/// a wrong mapping: it is refused with both said, and keeps nothing.
#[test]
fn a_file_of_no_transactions_is_refused_with_both_causes() {
    let (data, money) = made();
    let pending = Mapping {
        pending: Some(Pending {
            column: "Status".into(),
            word: "Pending".into(),
        }),
        ..everyday()
    };
    for (file, mapping) in [
        (&b"Date,Description,Amount\nTotal,,0.00\n"[..], everyday()),
        (
            b"Date,Description,Amount,Status\n02/11/2026,A,-1.00,Pending\nTotal,,-1.00,\n",
            pending,
        ),
    ] {
        let refused = money.import(file, Some(mapping), "everyday", NOW);
        assert_eq!(format!("{}", refused.unwrap_err()), NO_ROW);
    }
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// A file with no row of column names, mapped by the values of one of its rows, is refused before
/// anything is kept, and nothing of the row is said: its date cell or an amount's holds a digit
/// and no letter. A column's name that holds a digit has letters too, in whatever script.
#[test]
fn a_row_of_values_is_no_header() {
    let (data, money) = made();
    let mut let_through = Vec::new();
    for [day, words, amount] in [
        ["02/11/2026", "COFFEE CART", "-5.50"],
        ["2026-11-02", "COFFEE CART", "-5.50"],
        ["11/25/2026", "COFFEE CART", "-5.50"],
        ["Opening balance", "BALANCE", "1500.00"],
    ] {
        let mapping = Mapping {
            date: day.into(),
            amount: Amount::Signed(amount.into()),
            description: vec![words.into()],
            ..everyday()
        };
        for after in ["", "03/11/2026,TEA,-4.00\n"] {
            let file = format!("{day},{words},{amount}\n{after}");
            // An account of its own, so one let through does not stop the next.
            let account = format!("account {}", let_through.len());
            let Err(e) = money.import(file.as_bytes(), Some(mapping.clone()), &account, NOW) else {
                let_through.push(file);
                continue;
            };
            let said = format!("{e:#}");
            assert!(
                said.contains("needs a first row with the names of its columns"),
                "{said}"
            );
            assert!(
                ![day, words, amount].iter().any(|v| said.contains(v)),
                "{said}"
            );
        }
    }
    assert_eq!(let_through, Vec::<String>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
    for (n, [day, amount, words]) in [
        ["Date", "Amount", "Description"],
        ["Date", "Amount 1", "Details"],
        ["\u{65e5}\u{4ed8}1", "\u{91d1}\u{984d}2", "\u{6458}\u{8981}"],
    ]
    .into_iter()
    .enumerate()
    {
        let mapping = Mapping {
            date: day.into(),
            amount: Amount::Signed(amount.into()),
            description: vec![words.into()],
            ..everyday()
        };
        let file = format!("{day},{amount},{words}\n02/11/2026,-5.50,COFFEE CART\n");
        let done = money.import(file.as_bytes(), Some(mapping), &format!("named {n}"), NOW);
        assert_eq!(done.unwrap().added, 1, "{day}");
    }
}

/// A figure in any cell of the row in the header's place refuses it, not only in the date's or
/// the amount's: an opening balance whose amount is a dash. A real header with a bare year for a
/// name reads the same, and the refusal says so.
#[test]
fn a_figure_in_any_cell_is_no_header() {
    let (data, money) = made();
    let opening = Mapping {
        date: "Opening balance".into(),
        amount: Amount::Signed("-".into()),
        description: vec!["BALANCE".into()],
        ..everyday()
    };
    for (file, mapping) in [
        (&b"Opening balance,BALANCE,-,1500.00\n"[..], opening),
        (
            b"Date,Description,Amount,2026\n02/11/2026,A,-1.00,x\n",
            everyday(),
        ),
    ] {
        let refused = money.import(file, Some(mapping), "everyday", NOW);
        let said = format!("{:#}", refused.unwrap_err());
        assert!(
            said.contains("needs a first row with the names of its columns")
                && said.contains("a year or a number alone"),
            "{said}"
        );
        assert!(!said.contains("1500") && !said.contains("2026"), "{said}");
    }
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// Rows that end with a comma under a header that does not, and one shorter summary line: the
/// line has no date, so it says nothing of how the bank ends its rows, and it alone is refused.
#[test]
fn a_shorter_summary_line_does_not_refuse_rows_that_end_with_a_comma() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,A,-1.00,\n03/11/2026,B,-2.00,\nClosing balance,,100.00\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![4]));
    assert_eq!(amounts(data.path()), [-100, -200]);
}

/// One dated row says nothing by itself of how a bank ends its rows, so every row that is not
/// blank counts: one shifted by an unquoted comma above a footer of the usual length is refused.
#[test]
fn a_single_shifted_row_above_a_footer_is_refused() {
    let (data, money) = made();
    let file =
        b"Date,Description,Amount,Reference\n02/11/2026,RENT,1,234.00,\nClosing balance,,500.00,\n";
    let refused = money.import(file, Some(everyday()), "everyday", NOW);
    let said = format!("{}", refused.unwrap_err());
    assert!(said.starts_with(NO_ROW), "{said}");
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

/// Rows that are all pending, with no date yet, and end with a comma: every one is left out as
/// pending, and the file is read.
#[test]
fn pending_rows_with_no_date_that_end_with_a_comma_are_read() {
    let (_data, money) = made();
    let mapping = Mapping {
        pending: Some(Pending {
            column: "Status".into(),
            word: "Pending".into(),
        }),
        ..everyday()
    };
    let file = b"Date,Description,Amount,Status\n,A,-1.00,Pending,\n,B,-2.00,Pending,\n";
    let done = money.import(file, Some(mapping), "everyday", NOW).unwrap();
    assert_eq!((done.pending, done.refused.len()), (2, 0));
}

/// Every row's amount is unreadable and the last line is a footer: the refusal does not say a
/// number of cells is the cause.
#[test]
fn a_file_of_bad_amounts_does_not_blame_its_footer() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,A,5.50 CR\n03/11/2026,B,6.00 CR\nTotal\n";
    let said = format!(
        "{}",
        money
            .import(file, Some(everyday()), "everyday", NOW)
            .unwrap_err()
    );
    assert!(said.starts_with(NO_ROW), "{said}");
    assert!(!said.contains("number of cells"), "{said}");
    // The same, with a header and rows that end with a comma: no row is longer than the header
    // with its comma, so the cells are not blamed either.
    let comma = b"Date,Description,Amount,\n02/11/2026,A,5.50 CR,\n03/11/2026,B,6.00 CR,\nTotal\n";
    let said = format!(
        "{}",
        money
            .import(comma, Some(everyday()), "comma", NOW)
            .unwrap_err()
    );
    assert!(!said.contains("number of cells"), "{said}");
}

/// An empty column name would name the empty cell a header's trailing comma leaves, past the
/// last cell a row has: refused, as is a mapping with no description.
#[test]
fn an_empty_column_name_is_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,\n02/11/2026,A,-1.00\n03/11/2026,B,-2.00\n";
    let empty_date = Mapping {
        date: String::new(),
        ..everyday()
    };
    let said = format!(
        "{}",
        money
            .import(file, Some(empty_date), "everyday", NOW)
            .unwrap_err()
    );
    assert!(said.contains("the date column's name is empty"), "{said}");
    let spaces = Mapping {
        amount: Amount::Signed("  ".into()),
        ..everyday()
    };
    let said = format!(
        "{}",
        money
            .import(file, Some(spaces), "everyday", NOW)
            .unwrap_err()
    );
    assert!(said.contains("the amount column's name is empty"), "{said}");
    let none = Mapping {
        description: Vec::new(),
        ..everyday()
    };
    let said = format!(
        "{}",
        money.import(file, Some(none), "everyday", NOW).unwrap_err()
    );
    assert!(said.contains("name the description's column"), "{said}");
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
    assert_eq!(count(data.path(), "SELECT count(*) FROM money_layouts"), 0);
}

/// A column name is trimmed as the header's cells are.
#[test]
fn a_column_name_is_trimmed() {
    let (data, money) = made();
    let file = b"Date,Payee,Reference,Amount,Status\n02/11/2026,SHOP,INV 1,-1.00,Posted\n03/11/2026,CAFE,INV 2,-2.00,Pending\n";
    let spaced = Mapping {
        date: " Date ".into(),
        amount: Amount::Signed("Amount ".into()),
        description: vec!["Payee".into(), " Reference".into()],
        pending: Some(Pending {
            column: " Status".into(),
            word: "pending".into(),
        }),
        ..everyday()
    };
    let done = money.import(file, Some(spaced), "everyday", NOW).unwrap();
    assert_eq!((done.added, done.pending), (1, 1));
    assert_eq!(amounts(data.path()), [-100]);
}

/// A date format is trimmed too, and kept so: the same one with no space beside it is no other
/// mapping, and dates that would also read month first are still said.
#[test]
fn a_date_format_is_trimmed() {
    let (_data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,SHOP,-1.00\n";
    let spaced = Mapping {
        date_format: " d/m/y ".into(),
        ..everyday()
    };
    let done = money.import(file, Some(spaced), "everyday", NOW).unwrap();
    assert_eq!((done.added, done.both_ways), (1, true));
    let again = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((again.added, again.held), (0, 1));
}

/// Debit and credit naming one column would read every row as 0.
#[test]
fn one_column_cannot_be_both_debit_and_credit() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,A,5.00\n";
    let both = Mapping {
        amount: Amount::Split {
            debit: "Amount".into(),
            credit: " Amount".into(),
        },
        ..everyday()
    };
    let said = format!(
        "{}",
        money.import(file, Some(both), "everyday", NOW).unwrap_err()
    );
    assert!(
        said.contains("Amount is named as both the debit and the credit column"),
        "{said}"
    );
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

/// A figure of more than 15 digits in minor units is no amount: a reference number mapped as
/// the amount is refused by its row, and no sum comes near the end of an i64.
#[test]
fn a_figure_too_long_to_be_money_is_refused() {
    for (cell, decimals, want) in [
        ("9999999999999.99", 2, Some(999_999_999_999_999)),
        ("-9999999999999.99", 2, Some(-999_999_999_999_999)),
        ("10000000000000.00", 2, None),
        ("-10000000000000.00", 2, None),
        ("999999999999999", 0, Some(999_999_999_999_999)),
        ("1000000000000000", 0, None),
        ("-1000000000000000", 0, None),
    ] {
        assert_eq!(minor_units(cell, decimals), want, "{cell:?} in {decimals}");
    }
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,A,-1.00\n03/11/2026,REF,10000000000000.00\n04/11/2026,REF,-10000000000000.00\n05/11/2026,B,9999999999999.99\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![3, 4]));
    assert_eq!(amounts(data.path()), [-100, 999_999_999_999_999]);
}

/// One sign only, before the `$` or after it.
#[test]
fn two_signs_are_no_figure() {
    for (cell, want) in [
        ("+-5.00", None),
        ("+$-5.00", None),
        ("-$-5.00", None),
        ("--5.00", None),
        ("-+5.00", None),
        ("+5.00", Some(500)),
        ("+$5.00", Some(500)),
        ("$+5.00", Some(500)),
        ("++5.00", None),
        ("+$+5.00", None),
        ("-$+5.00", None),
        ("$-5.00", Some(-500)),
        ("-$5.00", Some(-500)),
    ] {
        assert_eq!(minor_units(cell, 2), want, "{cell:?}");
    }
}

/// A date cell with words and no digit, as a bank's closing line, is a summary line: refused by
/// its line, and the file goes on. A date with a digit that does not read still refuses it.
#[test]
fn a_summary_line_with_words_for_a_date_is_left_out() {
    let (data, money) = made();
    let file = b"Date,Description,Amount\n02/11/2026,COFFEE CART,-5.50\n03/11/2026,FUEL,-9.00\nClosing balance,,100.00\n";
    let done = money
        .import(file, Some(everyday()), "everyday", NOW)
        .unwrap();
    assert_eq!((done.added, done.refused.clone()), (2, vec![4]));
    assert_eq!(amounts(data.path()), [-550, -900]);
    let file = b"Date,Description,Amount\n02/11/2026,A,-1.00\n13/14/2026,B,-2.00\n";
    let refused = money
        .import(file, Some(everyday()), "other", NOW)
        .unwrap_err();
    assert!(refused.is::<Unreadable>(), "{refused:#}");
}

/// A Currency column is read whatever the mapping names, so two of them, case and spacing
/// aside, are refused as any column named twice is.
#[test]
fn two_currency_columns_are_refused() {
    let (data, money) = made();
    let file = b"Date,Description,Amount,Currency, CURRENCY\n02/11/2026,A,-1.00,NZD,USD\n";
    let said = format!(
        "{}",
        money
            .import(file, Some(everyday()), "everyday", NOW)
            .unwrap_err()
    );
    assert!(said.contains("names the column Currency twice"), "{said}");
    assert_eq!(amounts(data.path()), Vec::<i64>::new());
}

/// A date with the year first, read by a kept day first format, is refused with its file, and
/// nothing is kept: as a two digit year, `26/11/02` would be 26 November 2002.
#[test]
fn a_year_first_date_is_refused_by_a_day_first_format() {
    let (data, money) = made();
    for (format, kept, year_first) in [
        ("d/m/y", "03/11/2026", "26/11/02"),
        ("d-m-y", "03-11-2026", "26-11-02"),
    ] {
        let mapping = Mapping {
            date_format: format.into(),
            ..everyday()
        };
        let first = format!("Date,Description,Amount\n{kept},A,1\n");
        money
            .import(first.as_bytes(), Some(mapping), format, NOW)
            .unwrap();
        let before = records(data.path());
        let file = format!("Date,Description,Amount\n{kept},A,1\n{year_first},B,2\n");
        let done = money.import(file.as_bytes(), None, format, NOW);
        assert!(
            done.unwrap_err().is::<Unreadable>(),
            "{format} {year_first}"
        );
        assert_eq!(records(data.path()), before, "{format}");
    }
}

/// A side that does not read refuses its row whichever column it is in, with a negative figure
/// in the other or not, and only a row whose one fault is a negative side is counted as one.
#[test]
fn an_unreadable_side_is_refused_beside_a_negative_one() {
    let (_data, money) = made();
    let file = "Date,Description,Debit,Credit\n\
                02/11/2026,A,abc,-5.00\n\
                03/11/2026,B,-5.00,abc\n\
                04/11/2026,C,-,-5.00\n\
                05/11/2026,D,-5.00,-\n\
                06/11/2026,E,1.00,\n\
                07/11/2026,F,-2.00,\n\
                08/11/2026,G,,-2.00\n";
    let mapping = Mapping {
        amount: Amount::Split {
            debit: "Debit".into(),
            credit: "Credit".into(),
        },
        ..everyday()
    };
    let done = money
        .import(file.as_bytes(), Some(mapping), "split", NOW)
        .unwrap();
    assert_eq!(done.refused, [2, 3, 4, 5, 7, 8]);
    assert_eq!(done.negative_side, 2);
}
