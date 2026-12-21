//! Reading one bank export: its layout found by its header row, never guessed, and each row turned
//! into a record keyed so the same row read again adds nothing.

use std::collections::HashMap;
use std::fmt;

use anyhow::{Context, bail};
use jiff::civil::Date;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::currency;
use crate::store::Money;

/// How far down a file its header row may be: banks put account lines above it.
const HEADER_WITHIN: usize = 20;

/// The date formats a mapping may name.
pub const DATE_FORMATS: [&str; 5] = ["d/m/y", "d/m/yy", "d-m-y", "y-m-d", "y/m/d"];

/// Which columns of a layout hold what, named by their header text, and the account label its
/// records go under unless an import names another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    pub date: String,
    /// One of `DATE_FORMATS`.
    pub date_format: String,
    pub amount: Amount,
    /// Joined with a space, the empty ones left out.
    pub description: Vec<String>,
    /// The bank's own id for a transaction, where the export has one: the key it is kept by.
    pub id: Option<String>,
    /// The ISO 4217 code of every amount in the file, as NZD.
    pub currency: String,
    pub account: String,
}

/// How a layout gives the amount; each is read to one signed figure, money in positive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Amount {
    /// One column, money in positive.
    Signed(String),
    /// One column with spending positive, as card exports print it.
    SpendPositive(String),
    /// A debit and a credit column, each read as a positive figure.
    Split { debit: String, credit: String },
}

/// The day `cell` names in `format`, one of `DATE_FORMATS`.
pub(crate) fn day(format: &str, cell: &str) -> Option<Date> {
    let parts: Vec<&str> = cell
        .split(if format.contains('-') { '-' } else { '/' })
        .collect();
    let [a, b, c] = parts[..] else { return None };
    let (year, month, day) = if format.starts_with('y') {
        (a, b, c)
    } else {
        (c, b, a)
    };
    // At most `len` digits, and at least one.
    let number = |s: &str, len: usize| {
        let digits = (1..=len).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| s.parse::<i16>().ok()).flatten()
    };
    let year = match (format.ends_with("yy"), year.len()) {
        (true, 2) => 2000 + number(year, 2)?,
        (false, 4) => number(year, 4)?,
        _ => return None,
    };
    let (month, day) = (number(month, 2)?, number(day, 2)?);
    Date::new(year, month as i8, day as i8).ok()
}

/// A file whose header row is no layout brain knows: nothing was read or written.
#[derive(Debug)]
pub struct Unknown;

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "brain does not know this file's layout and will not guess it: name its columns once \
             with --date, --date-format, --amount, --description, --currency and --account, and \
             the next file with this header is read as it",
        )
    }
}

impl std::error::Error for Unknown {}

/// What an import did, in counts: never a figure or a description.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Imported {
    /// Rows under the header that were not blank.
    pub read: usize,
    pub added: usize,
    /// Already kept from an earlier import.
    pub held: usize,
    /// The file's line numbers of rows that could not be read.
    pub refused: Vec<u64>,
}

/// A figure in integer minor units of a currency with `decimals` places: an optional sign, an
/// optional `$`, digits with optional thousands commas, and a fraction of at most `decimals`
/// digits past which only zeros may stand. Anything else is `None`; no float is used.
pub fn minor_units(cell: &str, decimals: u32) -> Option<i64> {
    let mut s = cell.trim();
    let mut negative = false;
    if let Some(rest) = s.strip_prefix('-') {
        (negative, s) = (true, rest);
    } else if let Some(rest) = s.strip_prefix('+') {
        s = rest;
    }
    s = s.strip_prefix('$').unwrap_or(s);
    if !negative && let Some(rest) = s.strip_prefix('-') {
        (negative, s) = (true, rest);
    }
    let (whole, fraction) = match s.split_once('.') {
        Some((_, "")) => return None,
        Some(split) => split,
        None => (s, ""),
    };
    let groups: Vec<&str> = whole.split(',').collect();
    let grouped = groups.len() == 1
        || ((1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|g| g.len() == 3));
    let digits: String = groups.concat();
    let (kept, past) = fraction.split_at(fraction.len().min(decimals as usize));
    if digits.is_empty()
        || !grouped
        || !(digits.bytes().chain(kept.bytes())).all(|b| b.is_ascii_digit())
        || !past.bytes().all(|b| b == b'0')
    {
        return None;
    }
    let width = decimals as usize;
    let fraction: i64 = format!("0{kept:0<width$}").parse().ok()?;
    let value = digits
        .parse::<i64>()
        .ok()?
        .checked_mul(10_i64.checked_pow(decimals)?)?
        .checked_add(fraction)?;
    Some(if negative { -value } else { value })
}

/// The description as duplicates are matched by: lower case, one space between words, and a
/// masked card number (four or more of digits, `*`, `x` and `-`, with a `*` or an `x`) left out,
/// since banks print it differently from one export to the next.
pub(crate) fn matched(description: &str) -> String {
    let card = |w: &str| {
        w.len() >= 4
            && w.contains(['*', 'x'])
            && w.chars().all(|c| c.is_ascii_digit() || "*x-".contains(c))
    };
    let words: Vec<String> = description
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|w| !card(w))
        .collect();
    words.join(" ")
}

/// The cells of a header row as a layout is kept under.
fn header_key(cells: &[String]) -> String {
    cells.join("\u{1f}")
}

struct Columns {
    date: usize,
    amount: (usize, Option<usize>, bool),
    description: Vec<usize>,
    id: Option<usize>,
}

/// One row read: its day, signed amount, description and the bank's id.
struct Row {
    day: Date,
    amount: i64,
    description: String,
    id: Option<String>,
}

impl Columns {
    fn find(header: &[String], m: &Mapping) -> Option<Columns> {
        let at = |name: &String| header.iter().position(|c| c == name);
        Some(Columns {
            date: at(&m.date)?,
            amount: match &m.amount {
                Amount::Signed(c) => (at(c)?, None, false),
                Amount::SpendPositive(c) => (at(c)?, None, true),
                Amount::Split { debit, credit } => (at(credit)?, Some(at(debit)?), false),
            },
            description: m.description.iter().map(at).collect::<Option<_>>()?,
            id: m.id.as_ref().map(at).map_or(Some(None), |i| i.map(Some))?,
        })
    }

    /// The row, or `None` for one that cannot be read.
    fn row(&self, cells: &[String], m: &Mapping, decimals: u32) -> Option<Row> {
        let cell = |i: usize| cells.get(i).map(String::as_str);
        let figure = |i: usize| minor_units(cell(i)?, decimals);
        let amount = match self.amount {
            (at, None, spend) => figure(at)? * if spend { -1 } else { 1 },
            // An empty side is none; both empty is no figure at all.
            (credit, Some(debit), _) => {
                let side = |i| match cell(i)? {
                    "" => Some(None),
                    _ => figure(i).map(|f| Some(f.abs())),
                };
                match (side(credit)?, side(debit)?) {
                    (None, None) => return None,
                    (c, d) => c.unwrap_or(0) - d.unwrap_or(0),
                }
            }
        };
        let mut words = Vec::new();
        for &i in &self.description {
            words.extend(cell(i)?.split_whitespace());
        }
        let id = match self.id {
            Some(i) => Some(cell(i)?).filter(|c| !c.is_empty()).map(String::from),
            None => None,
        };
        Some(Row {
            day: day(&m.date_format, cell(self.date)?)?,
            amount,
            description: words.join(" "),
            id,
        })
    }
}

/// Every record of the file, with its line number, each cell trimmed.
fn records(bytes: &[u8]) -> anyhow::Result<Vec<(u64, Vec<String>)>> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);
    let mut out = Vec::new();
    for record in reader.byte_records() {
        let record = record.context("reading the file as CSV")?;
        let line = record.position().map_or(0, |p| p.line());
        let cells = record
            .iter()
            .map(|c| String::from_utf8_lossy(c).trim().to_string())
            .collect();
        out.push((line, cells));
    }
    Ok(out)
}

/// `m` with its currency in capitals, or why it cannot be used.
fn checked(mut m: Mapping) -> anyhow::Result<Mapping> {
    if !DATE_FORMATS.contains(&m.date_format.as_str()) {
        bail!(
            "{} is not a date format: {}",
            m.date_format,
            DATE_FORMATS.join(", ")
        );
    }
    m.currency = m.currency.trim().to_uppercase();
    if currency::decimals(&m.currency).is_none() {
        bail!("{} is not an ISO 4217 currency code, as NZD", m.currency);
    }
    Ok(m)
}

impl Money {
    /// The mapping kept against this header row, if any.
    fn kept_layout(&self, cells: &[String]) -> anyhow::Result<Option<Mapping>> {
        let kept: Option<String> = self
            .conn
            .query_row(
                "SELECT mapping FROM money_layouts WHERE header = ?1",
                [header_key(cells)],
                |r| r.get(0),
            )
            .optional()?;
        Ok(kept.map(|m| serde_json::from_str(&m)).transpose()?)
    }

    /// Reads one export: by `mapping`, which is kept against the file's header row, or else by
    /// a header row a mapping was kept against before. `account` names the account its records
    /// go under in place of the mapping's. All of it is kept, or none.
    ///
    /// A row with the bank's id is kept once per account and id. A row without one is matched
    /// on its account, day, currency, amount and `matched` description: of the rows this file
    /// holds alike, only as many as the record does not already hold are added, so exports that
    /// overlap come to the same record whatever their order, or the order of a day's rows.
    pub fn import(
        &self,
        bytes: &[u8],
        mapping: Option<Mapping>,
        account: Option<&str>,
        now_ms: i64,
    ) -> anyhow::Result<Imported> {
        self.must_be_on()?;
        let mapping = mapping.map(checked).transpose()?;
        let records = records(bytes)?;
        // The row the header is on, its mapping, and whether the mapping is new.
        let mut found = None;
        for (at, (_, cells)) in records.iter().take(HEADER_WITHIN).enumerate() {
            let (m, new) = match &mapping {
                Some(m) => (m.clone(), true),
                None => match self.kept_layout(cells)? {
                    Some(m) => (m, false),
                    None => continue,
                },
            };
            if let Some(columns) = Columns::find(cells, &m) {
                found = Some((at, m, columns, new));
                break;
            }
        }
        let Some((at, kept, columns, new)) = found else {
            if mapping.is_some() {
                bail!("no row in the first {HEADER_WITHIN} lines holds every column named");
            }
            return Err(Unknown.into());
        };
        let account = account.unwrap_or(&kept.account).trim().to_string();
        anyhow::ensure!(!account.is_empty(), "an account label cannot be blank");
        let decimals = currency::decimals(&kept.currency).context("the kept currency")?;
        let mut done = Imported::default();
        let mut rows = Vec::new();
        for (line, cells) in &records[at + 1..] {
            if cells.iter().all(String::is_empty) {
                continue;
            }
            done.read += 1;
            match columns.row(cells, &kept, decimals) {
                Some(row) => rows.push(row),
                None => done.refused.push(*line),
            }
        }
        let key = |r: &Row| (r.day, r.amount, matched(&r.description));
        self.transaction(|| {
            if new {
                self.conn.execute(
                    "INSERT INTO money_layouts(header, mapping) VALUES (?1, ?2)
                     ON CONFLICT(header) DO UPDATE SET mapping = excluded.mapping",
                    params![header_key(&records[at].1), serde_json::to_string(&kept)?],
                )?;
            }
            // How many more of each match there is room for: this file's count less the held.
            let mut room: HashMap<_, i64> = HashMap::new();
            for row in rows.iter().filter(|r| r.id.is_none()) {
                *room.entry(key(row)).or_default() += 1;
            }
            for ((day, amount, matched), n) in &mut room {
                *n -= self.conn.query_row(
                    "SELECT count(*) FROM money_transactions WHERE account = ?1 AND day = ?2
                     AND currency = ?3 AND amount = ?4 AND matched = ?5 AND bank_id IS NULL",
                    params![account, day.to_string(), kept.currency, amount, matched],
                    |r| r.get::<_, i64>(0),
                )?;
            }
            for row in &rows {
                let add = match &row.id {
                    Some(_) => true,
                    None => {
                        let n = room.get_mut(&key(row)).context("a row's match")?;
                        *n -= 1;
                        *n >= 0
                    }
                };
                let added = add
                    && self.conn.execute(
                        "INSERT OR IGNORE INTO money_transactions(account, day, currency, amount,
                         description, matched, bank_id, imported_ms)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            account,
                            row.day.to_string(),
                            kept.currency,
                            row.amount,
                            row.description,
                            matched(&row.description),
                            row.id,
                            now_ms
                        ],
                    )? == 1;
                if added {
                    done.added += 1;
                } else {
                    done.held += 1;
                }
            }
            Ok(done)
        })
    }
}
