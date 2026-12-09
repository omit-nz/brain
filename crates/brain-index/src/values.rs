//! Prices and percentages a note states, read from its words: what two notes on one subject can
//! be checked to disagree on without a model.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    Money,
    Percent,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Value {
    pub class: Class,
    /// The currency's code; `None` for a bare `$` or "dollars", and for a percentage.
    pub currency: Option<&'static str>,
    pub hundredths: u64,
}

/// Each currency's code, the signs and words that name it, and how a person is shown it.
const CURRENCIES: [(&str, &[&str], &str); 5] = [
    ("NZD", &["nz$", "nzd"], "NZ$"),
    ("USD", &["us$", "usd"], "US$"),
    ("AUD", &["a$", "aud"], "A$"),
    ("GBP", &["£", "gbp"], "£"),
    ("EUR", &["€", "eur"], "€"),
];

const NUMBER: &str = r"(\d{1,3}(?:,\d{3})+|\d+)(?:\.(\d{1,2}))?";

fn patterns() -> &'static [regex::Regex; 3] {
    static P: std::sync::OnceLock<[regex::Regex; 3]> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let sign = r"(nz\$|us\$|a\$|\$|£|€|\b(?:nzd|usd|aud|gbp|eur)\s?)";
        let word = r"\s?(nzd|usd|aud|gbp|eur|dollars?)\b";
        [
            regex::Regex::new(&format!(r"(?i){sign}{NUMBER}")).unwrap(),
            regex::Regex::new(&format!(r"(?i)\b{NUMBER}{word}")).unwrap(),
            regex::Regex::new(&format!(r"(?i)\b{NUMBER}\s?(?:%|percent\b)")).unwrap(),
        ]
    })
}

fn currency(named: &str) -> Option<&'static str> {
    let named = named.trim().to_lowercase();
    CURRENCIES
        .iter()
        .find(|(_, names, _)| names.contains(&named.as_str()))
        .map(|(code, _, _)| *code)
}

fn hundredths(whole: &str, part: Option<regex::Match<'_>>) -> Option<u64> {
    let whole: u64 = whole.replace(',', "").parse().ok()?;
    let part = part.map_or(0, |p| {
        let p = p.as_str();
        p.parse::<u64>().unwrap_or(0) * if p.len() == 1 { 10 } else { 1 }
    });
    whole.checked_mul(100)?.checked_add(part)
}

pub(crate) fn values(text: &str) -> BTreeSet<Value> {
    let [signed, worded, percent] = patterns();
    let mut out = BTreeSet::new();
    for c in signed.captures_iter(text) {
        if let Some(h) = hundredths(&c[2], c.get(3)) {
            let currency = currency(&c[1]);
            out.insert(Value {
                class: Class::Money,
                currency,
                hundredths: h,
            });
        }
    }
    for c in worded.captures_iter(text) {
        if let Some(h) = hundredths(&c[1], c.get(2)) {
            let currency = currency(&c[3]);
            out.insert(Value {
                class: Class::Money,
                currency,
                hundredths: h,
            });
        }
    }
    for c in percent.captures_iter(text) {
        if let Some(h) = hundredths(&c[1], c.get(2)) {
            out.insert(Value {
                class: Class::Percent,
                currency: None,
                hundredths: h,
            });
        }
    }
    out
}

/// One amount, where a bare `$` is any dollar of that amount.
fn same(a: &Value, b: &Value) -> bool {
    a.class == b.class
        && a.hundredths == b.hundredths
        && (a.currency == b.currency || a.currency.is_none() || b.currency.is_none())
}

fn show(v: &Value) -> String {
    let whole = (v.hundredths / 100).to_string();
    let mut grouped = String::new();
    for (i, d) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(d);
    }
    let cents = match v.hundredths % 100 {
        0 => String::new(),
        c => format!(".{c:02}"),
    };
    match v.class {
        Class::Percent => format!("{grouped}{}%", cents.trim_end_matches('0')),
        Class::Money => {
            let sign = CURRENCIES
                .iter()
                .find(|(code, _, _)| Some(*code) == v.currency)
                .map_or("$", |(_, _, sign)| sign);
            format!("{sign}{grouped}{cents}")
        }
    }
}

/// For the first class both notes state in which the newer holds a value the older does not:
/// the older's values the newer lacks, and the newer's the older lacks.
pub(crate) fn differing(
    older: &BTreeSet<Value>,
    newer: &BTreeSet<Value>,
) -> Option<(Vec<String>, Vec<String>)> {
    [Class::Money, Class::Percent]
        .into_iter()
        .find_map(|class| {
            let of = |set: &BTreeSet<Value>| -> Vec<Value> {
                set.iter().filter(|v| v.class == class).cloned().collect()
            };
            let (o, n) = (of(older), of(newer));
            let lacking = |side: &[Value], other: &[Value]| -> Vec<String> {
                side.iter()
                    .filter(|v| !other.iter().any(|w| same(v, w)))
                    .map(show)
                    .collect()
            };
            let added = lacking(&n, &o);
            (!o.is_empty() && !added.is_empty()).then(|| (lacking(&o, &n), added))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(older: &str, newer: &str) -> Option<(Vec<String>, Vec<String>)> {
        differing(&values(older), &values(newer))
    }

    fn shown(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn money_forms_of_one_amount_agree() {
        let forms = ["NZ$1,100 a month", "$1100", "1,100 NZD", "1100 dollars"];
        for a in forms {
            assert_eq!(values(a).len(), 1, "{a}");
            for b in forms {
                assert_eq!(diff(a, b), None, "{a} against {b}");
            }
        }
    }

    #[test]
    fn two_currencies_never_agree() {
        assert_eq!(
            diff("US$40", "NZ$40"),
            Some((shown(&["US$40"]), shown(&["NZ$40"])))
        );
    }

    #[test]
    fn a_quoted_old_price_beside_a_new_one_still_differs() {
        assert_eq!(
            diff("NZ$1,500 floor", "was NZ$1,500, now NZ$1,100"),
            Some((vec![], shown(&["NZ$1,100"])))
        );
        assert_eq!(
            diff("NZ$1,480 a month", "NZ$1,100 a month"),
            Some((shown(&["NZ$1,480"]), shown(&["NZ$1,100"])))
        );
        assert_eq!(diff("was NZ$1,500, now NZ$1,100", "NZ$1,100"), None);
    }

    #[test]
    fn percentages_are_their_own_class() {
        assert_eq!(
            diff("5% of net revenue", "10% of net revenue"),
            Some((shown(&["5%"]), shown(&["10%"])))
        );
        assert_eq!(diff("5%", "NZ$5"), None);
    }

    #[test]
    fn a_bare_number_or_a_date_is_no_value() {
        assert!(values("call on 16 Dec at 12:45, 3 notes, 2026").is_empty());
    }

    #[test]
    fn cents_and_other_currencies_are_read() {
        assert_eq!(
            diff("£40.50 each", "£41 each"),
            Some((shown(&["£40.50"]), shown(&["£41"])))
        );
        assert_eq!(diff("EUR 900", "€900"), None);
        assert_eq!(diff("12.5 percent", "12.5%"), None);
    }
}
