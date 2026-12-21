//! Reading one bank export: its layout found by its header row, never guessed, and each row turned
//! into a record keyed so the same row read again adds nothing.

use std::collections::HashMap;
use std::fmt;

use anyhow::{Context, bail};
use jiff::civil::Date;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    /// One signed column, money in positive.
    pub amount: String,
    /// Joined with a space, the empty ones left out.
    pub description: Vec<String>,
    /// One of `DATE_FORMATS`.
    pub date_format: String,
    pub account: String,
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
             with --date, --amount, --description, --date-format and --account, and the next \
             file with this header is read as it",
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
    /// Already kept from an earlier import, or twice in this one.
    pub held: usize,
    /// The file's line numbers of rows that could not be read.
    pub refused: Vec<u64>,
}

/// A figure in integer cents: an optional sign, an optional `$`, digits with optional thousands
/// commas, and up to two decimals. Anything else is `None`; no float is used.
pub fn cents(cell: &str) -> Option<i64> {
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
        Some((whole, fraction)) if (1..=2).contains(&fraction.len()) => (whole, fraction),
        Some(_) => return None,
        None => (s, ""),
    };
    let groups: Vec<&str> = whole.split(',').collect();
    let grouped = groups.len() == 1
        || ((1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|g| g.len() == 3));
    let digits: String = groups.concat();
    if digits.is_empty()
        || !grouped
        || !digits
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = digits.parse().ok()?;
    let fraction: i64 = format!("{fraction:0<2}").parse().ok()?;
    let value = whole.checked_mul(100)?.checked_add(fraction)?;
    Some(if negative { -value } else { value })
}

/// The cells of a header row as a layout is kept under.
fn header_key(cells: &[String]) -> String {
    cells.join("\u{1f}")
}

struct Columns {
    date: usize,
    amount: usize,
    description: Vec<usize>,
}

impl Columns {
    fn find(header: &[String], m: &Mapping) -> Option<Columns> {
        let at = |name: &String| header.iter().position(|c| c == name);
        Some(Columns {
            date: at(&m.date)?,
            amount: at(&m.amount)?,
            description: m.description.iter().map(at).collect::<Option<_>>()?,
        })
    }

    /// `(day, cents, description)`, or `None` for a row that cannot be read.
    fn row(&self, cells: &[String], format: &str) -> Option<(Date, i64, String)> {
        let cell = |i: usize| cells.get(i).map(String::as_str);
        let (day, amount) = (day(format, cell(self.date)?)?, cents(cell(self.amount)?)?);
        let mut words = Vec::new();
        for &i in &self.description {
            words.extend(cell(i)?.split_whitespace());
        }
        Some((day, amount, words.join(" ")))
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
    pub fn import(
        &self,
        bytes: &[u8],
        mapping: Option<Mapping>,
        account: Option<&str>,
        now_ms: i64,
    ) -> anyhow::Result<Imported> {
        self.must_be_on()?;
        if let Some(m) = &mapping
            && !DATE_FORMATS.contains(&m.date_format.as_str())
        {
            bail!(
                "{} is not a date format: {}",
                m.date_format,
                DATE_FORMATS.join(", ")
            );
        }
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
        let header = &records[at].1;
        let account = account.unwrap_or(&kept.account).trim().to_string();
        anyhow::ensure!(!account.is_empty(), "an account label cannot be blank");
        let source: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.transaction(|| {
            if new {
                self.conn.execute(
                    "INSERT INTO money_layouts(header, mapping) VALUES (?1, ?2)
                     ON CONFLICT(header) DO UPDATE SET mapping = excluded.mapping",
                    params![header_key(header), serde_json::to_string(&kept)?],
                )?;
            }
            let mut done = Imported::default();
            let mut seen: HashMap<(Date, i64, String), i64> = HashMap::new();
            for (line, cells) in &records[at + 1..] {
                if cells.iter().all(String::is_empty) {
                    continue;
                }
                done.read += 1;
                let Some((day, amount, description)) = columns.row(cells, &kept.date_format) else {
                    done.refused.push(*line);
                    continue;
                };
                let nth = seen.entry((day, amount, description.clone())).or_default();
                *nth += 1;
                let added = self.conn.execute(
                    "INSERT OR IGNORE INTO money_transactions
                     (account, day, cents, description, nth, source, imported_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        account,
                        day.to_string(),
                        amount,
                        description,
                        *nth,
                        source,
                        now_ms
                    ],
                )?;
                if added == 1 {
                    done.added += 1;
                } else {
                    done.held += 1;
                }
            }
            Ok(done)
        })
    }
}
