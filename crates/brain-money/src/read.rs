//! Reading one bank export: its layout found by its header row, never guessed, and each row turned
//! into a record keyed so the same row read again adds nothing.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use anyhow::{Context, bail};
use brain_platform::process::shell_word;
use jiff::civil::Date;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::currency;
use crate::store::{Money, account_label};

/// How far down a file its header row may be: banks put account lines above it.
const HEADER_WITHIN: usize = 20;

/// The date formats a mapping may name.
pub const DATE_FORMATS: [&str; 5] = ["d/m/y", "d/m/yy", "d-m-y", "y-m-d", "y/m/d"];

/// Which columns of a layout hold what, named by their header text. It is kept for one header
/// row and one account together, so another account with the same header is never read by it.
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
    /// The column and the word in it by which the bank marks a row pending, where it does.
    pub pending: Option<Pending>,
}

/// A row whose `column` reads `word` (case and spacing aside) is pending: not yet posted, so it
/// is left out, and the posted row a later export holds is the one kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub column: String,
    pub word: String,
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

/// The day `cell` names in `format`, a day first one, read with the month first, as a file in
/// that order would mean it.
fn swapped(format: &str, cell: &str) -> Option<Date> {
    let sep = if format.contains('-') { '-' } else { '/' };
    let mut parts: Vec<&str> = cell.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    parts.swap(0, 1);
    day(format, &parts.join(&sep.to_string()))
}

/// A file whose header row is no layout brain knows: nothing was read or written.
#[derive(Debug)]
pub struct Unknown;

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "brain does not know this file's layout for this account and will not guess it: name \
             its columns once with --date, --date-format, --amount (or --debit and --credit), \
             --description and --currency, and the next file with this header for this account \
             is read as it",
        )
    }
}

impl std::error::Error for Unknown {}

/// What an import did, in counts: never a figure or a description.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Imported {
    /// The account label the records went under, folded.
    pub account: String,
    /// The ISO 4217 code they were read in.
    pub currency: String,
    /// Rows under the header that were not blank.
    pub read: usize,
    pub added: usize,
    /// Already kept from an earlier import.
    pub held: usize,
    /// Rows the bank marks pending, left out.
    pub pending: usize,
    /// The file's line numbers of rows that could not be read.
    pub refused: Vec<u64>,
    /// How many of `refused` were refused for a negative figure in the debit or the credit
    /// column of a layout read by both, which brain does not guess the meaning of, and for
    /// nothing else: a row refused for its shape, currency or another side that does not read
    /// is not counted, whatever it holds.
    pub negative_side: usize,
    /// A day first layout whose every date in this file would also read month first, which the
    /// file cannot tell: the person checks one against their bank. Said once for a layout, with
    /// the first file it can be about, again after a removal of its records, never once that
    /// layout holds a day past the 12th, and never for a year first format.
    pub both_ways: bool,
}

/// A figure in integer minor units of a currency with `decimals` places: an optional sign, an
/// optional `$`, digits with optional thousands commas (the first group not led by a 0), and a
/// fraction of at most `decimals` digits past which only zeros may stand, never longer than two
/// digits or `decimals`. So `1.000`, a thousand where a point groups thousands, is no figure in
/// a currency of two decimals. Anything else is `None`; no float is used.
pub fn minor_units(cell: &str, decimals: u32) -> Option<i64> {
    // One sign only, `-` or `+`, before the `$` or after it: `Some(true)` for a minus.
    fn sign(s: &str) -> (Option<bool>, &str) {
        match s.as_bytes().first() {
            Some(b'-') => (Some(true), &s[1..]),
            Some(b'+') => (Some(false), &s[1..]),
            _ => (None, s),
        }
    }
    let (before, s) = sign(cell.trim());
    let (after, s) = sign(s.strip_prefix('$').unwrap_or(s));
    let negative = match (before, after) {
        (Some(_), Some(_)) => return None,
        (one, other) => one.or(other) == Some(true),
    };
    let (whole, fraction) = match s.split_once('.') {
        Some((_, "")) => return None,
        Some(split) => split,
        None => (s, ""),
    };
    let groups: Vec<&str> = whole.split(',').collect();
    let grouped = groups.len() == 1
        || ((1..=3).contains(&groups[0].len())
            && !groups[0].starts_with('0')
            && groups[1..].iter().all(|g| g.len() == 3));
    if fraction.len() > (decimals as usize).max(2) || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits: String = groups.concat();
    let (kept, past) = fraction.split_at(fraction.len().min(decimals as usize));
    if digits.is_empty()
        || !grouped
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || !past.bytes().all(|b| b == b'0')
    {
        return None;
    }
    // Before the padding, which is as wide as the scale.
    let scale = 10_i64.checked_pow(decimals)?;
    let width = decimals as usize;
    let fraction: i64 = format!("0{kept:0<width$}").parse().ok()?;
    let value = digits
        .parse::<i64>()
        .ok()?
        .checked_mul(scale)?
        .checked_add(fraction)?;
    if value > MOST_MINOR_UNITS {
        return None;
    }
    Some(if negative { -value } else { value })
}

/// The largest figure read, in minor units: 15 digits. A longer one is no amount (a reference
/// number mapped as the amount, say), and below it no sum of rows can come near the end of an
/// `i64`, which over 9,000 rows each at this bound would need, so totals add without a check.
pub const MOST_MINOR_UNITS: i64 = 999_999_999_999_999;

/// The description as duplicates are matched by: lower case, one space between words, and a
/// masked card number (four or more of digits, `*`, `x` and `-`, with two or more of `*` or of `x`
/// side by side) left out, since banks print it differently from one export to the next. A size,
/// as 6x330, has one `x` at a time and stays.
pub(crate) fn matched(description: &str) -> String {
    let card = |w: &str| {
        w.len() >= 4
            && (w.contains("**") || w.contains("xx"))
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
    pending: Option<(usize, String)>,
    /// A column the header names `Currency`: each row's must be the mapping's code.
    currency: Option<usize>,
    /// The header's cells up to its last that is not empty: a row has these and no more.
    width: usize,
    /// The header's cells, empty ones after its last included: a bank that ends every row with
    /// a comma ends its header with one too.
    cells: usize,
}

/// One row read: its line, day, signed amount, description and the bank's id.
struct Row {
    line: u64,
    day: Date,
    amount: i64,
    description: String,
    id: Option<String>,
}

/// What became of one row.
enum Read {
    Row(Row),
    Pending,
    Refused,
    /// Refused for a negative figure in the debit or the credit column, which is said.
    NegativeSide,
}

/// What the person is told of the rows refused for a negative figure in the debit or the credit
/// column and nothing else, `None` when there are none: never a figure or a description.
pub fn negative_sides(count: usize) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "Rows refused for a negative figure in the debit or the credit column: {count}. brain \
             reads each of those columns as a positive figure and does not guess what a negative \
             one means, so the totals leave out every such row."
        )
    })
}

/// A row with a date in another format than its mapping's: the whole file is refused.
#[derive(Debug)]
pub struct Unreadable {
    pub line: u64,
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}: its date does not read as the mapping's date format; nothing was kept, the \
             mapping neither. brain reads a date with the day before the month, or the year \
             first, only: a file with the month first cannot be imported yet",
            self.line
        )
    }
}

impl std::error::Error for Unreadable {}

/// The cell folded for comparing a word: lower case, one space between words.
fn fold(cell: &str) -> String {
    cell.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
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
            pending: match &m.pending {
                Some(p) => Some((at(&p.column)?, p.word.clone())),
                None => None,
            },
            currency: header.iter().position(|c| fold(c) == "currency"),
            width: header
                .iter()
                .rposition(|c| !c.is_empty())
                .map_or(0, |i| i + 1),
            cells: header.len(),
        })
    }

    /// What the row at `line` is. A date in another format, a cell holding a line break, or an
    /// empty id where the mapping names an id column, refuses the whole file. `trailing` is the
    /// length the rows that count have, where they all have one: a bank that ends each row
    /// with a comma.
    fn row(
        &self,
        line: u64,
        cells: &[String],
        m: &Mapping,
        decimals: u32,
        trailing: Option<usize>,
    ) -> anyhow::Result<Read> {
        let cell = |i: usize| cells.get(i).map(String::as_str);
        if cells.iter().any(|c| c.contains(['\n', '\r'])) {
            bail!(
                "line {line}: a quote opened there is closed on a later line, or never, so rows \
                 are joined in one cell; nothing was kept, the mapping neither"
            );
        }
        // A cell past the header's last, or one short of it, is a row the header does not fit:
        // an unquoted comma would move every figure after it. Empty cells past it are a bank's
        // trailing comma when the header has as many cells, or every row of the file ends the
        // same way.
        let past = cells.len() > self.width
            && ((cells.len() > self.cells && trailing != Some(cells.len()))
                || cells[self.width..].iter().any(|c| !c.is_empty()));
        if cells.len() < self.width || past {
            return Ok(Read::Refused);
        }
        if let Some((at, word)) = &self.pending
            && cell(*at).is_some_and(|c| fold(c) == *word)
        {
            return Ok(Read::Pending);
        }
        let date = cell(self.date).unwrap_or("");
        // A date cell with no digit in it, empty or words such as Total, is a summary line:
        // that row is refused and the file goes on. One with a digit that does not read
        // refuses the file.
        let Some(day) = day(&m.date_format, date) else {
            return if date.bytes().any(|b| b.is_ascii_digit()) {
                Err(Unreadable { line }.into())
            } else {
                Ok(Read::Refused)
            };
        };
        if let Some(at) = self.currency
            && cell(at).is_some_and(|c| c.to_uppercase() != m.currency)
        {
            return Ok(Read::Refused);
        }
        if let Some(at) = self.id
            && cell(at).is_some_and(str::is_empty)
        {
            bail!(
                "line {line}: its id is empty, though the mapping names an id column, so it \
                 could not be told from the same row given an id later; nothing was kept. \
                 Name its columns again, leaving out --id: where the account already holds \
                 this layout read with --id, that is a changed mapping, refused until the \
                 account is removed"
            );
        }
        Ok(match self.figures(cells, decimals) {
            Ok((amount, description, id)) => Read::Row(Row {
                line,
                day,
                amount,
                description,
                id,
            }),
            Err(refused) => refused,
        })
    }

    /// The row's signed amount, description and id, or why it cannot be read.
    fn figures(
        &self,
        cells: &[String],
        decimals: u32,
    ) -> Result<(i64, String, Option<String>), Read> {
        let cell = |i: usize| cells.get(i).map(String::as_str).ok_or(Read::Refused);
        let figure = |i: usize| minor_units(cell(i)?, decimals).ok_or(Read::Refused);
        let amount = match self.amount {
            (at, None, spend) => figure(at)? * if spend { -1 } else { 1 },
            // An empty side is none; both empty is no figure at all. A side is a positive
            // figure: a negative debit is a reversal brain does not guess the meaning of. Both
            // sides are read before either answers, so a side that does not read refuses the
            // row whichever column it is in, and a negative side is said only when it is all
            // that is wrong.
            (credit, Some(debit), _) => {
                let side = |i| match cell(i)? {
                    "" => Ok(None),
                    _ => match figure(i)? {
                        f if f < 0 => Err(Read::NegativeSide),
                        f => Ok(Some(f)),
                    },
                };
                match (side(credit), side(debit)) {
                    (Err(Read::Refused), _) | (_, Err(Read::Refused)) | (Ok(None), Ok(None)) => {
                        return Err(Read::Refused);
                    }
                    (Err(negative), _) | (_, Err(negative)) => return Err(negative),
                    (Ok(c), Ok(d)) => c.unwrap_or(0) - d.unwrap_or(0),
                }
            }
        };
        let mut words = Vec::new();
        for &i in &self.description {
            words.extend(cell(i)?.split_whitespace());
        }
        let id = match self.id {
            Some(i) => Some(cell(i)?.to_string()),
            None => None,
        };
        Ok((amount, words.join(" "), id))
    }
}

/// The file as text: UTF-8, or else Windows-1252, as a spreadsheet saves a CSV on Windows. A
/// UTF-16 file is refused with what to do, since its bytes read as neither.
fn text(bytes: &[u8]) -> anyhow::Result<Cow<'_, str>> {
    if bytes.starts_with(b"\xFF\xFE") || bytes.starts_with(b"\xFE\xFF") {
        bail!("this file is saved as UTF-16: save it as CSV in UTF-8 and import that");
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    // Only the bytes that are not UTF-8 are read as Windows-1252: one broken byte does not
    // change how every other payee in the file reads, which would match nothing held.
    Ok(match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => Cow::Owned(
            bytes
                .utf8_chunks()
                .flat_map(|chunk| {
                    chunk
                        .valid()
                        .chars()
                        .chain(chunk.invalid().iter().map(|&b| windows_1252(b)))
                })
                .collect(),
        ),
    })
}

/// The letter a Windows-1252 byte stands for, by the WHATWG table: 0x80 to 0x9F differ from
/// Latin-1, the five it leaves free stand for themselves.
fn windows_1252(b: u8) -> char {
    const HIGH: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039,
        0x152, 0x8D, 0x17D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
        0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0x9D, 0x17E, 0x178,
    ];
    match b {
        0x80..=0x9F => char::from_u32(HIGH[usize::from(b - 0x80)]).unwrap_or('\u{FFFD}'),
        _ => char::from(b),
    }
}

/// Every record of the file, with its line number, each cell trimmed.
fn records(bytes: &[u8]) -> anyhow::Result<Vec<(u64, Vec<String>)>> {
    let text = text(bytes)?;
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let bytes = text.as_bytes();
    // The line a record starts on, counted from its byte: the reader's own count runs one short
    // after a Windows line end, names a record after blank lines too early, and does not count
    // a carriage return alone, which an old Mac export ends its lines with.
    let (mut at, mut line) = (0, 1u64);
    let mut out = Vec::new();
    for record in reader.records() {
        let record = record.context("reading the file as CSV")?;
        let mut start = record.position().map_or(at, |p| p.byte() as usize);
        while bytes.get(start).is_some_and(|b| *b == b'\r' || *b == b'\n') {
            start += 1;
        }
        let skipped = &bytes[at.min(start)..start];
        line += skipped
            .iter()
            .enumerate()
            .filter(|&(i, b)| *b == b'\n' || (*b == b'\r' && skipped.get(i + 1) != Some(&b'\n')))
            .count() as u64;
        at = start;
        // A line break is kept, so a quote left open is seen in the cell it joined.
        let cells = record
            .iter()
            .map(|c| {
                c.trim_matches(|ch: char| ch.is_whitespace() && ch != '\n' && ch != '\r')
                    .to_string()
            })
            .collect();
        out.push((line, cells));
    }
    Ok(out)
}

/// A column name trimmed as the header's cells are. An empty one is refused: it would name an
/// empty header cell, past the last cell a row has.
fn column(what: &str, name: &mut String) -> anyhow::Result<()> {
    *name = name.trim().to_string();
    if name.is_empty() {
        bail!("the {what} column's name is empty: name it as the file's header does");
    }
    Ok(())
}

/// The one place a mapping is made fit to use: every name and the date format trimmed, no name
/// empty, a description named, two columns for debit and credit, a date format brain reads and a
/// currency it knows.
fn checked(mut m: Mapping) -> anyhow::Result<Mapping> {
    column("date", &mut m.date)?;
    match &mut m.amount {
        Amount::Signed(c) | Amount::SpendPositive(c) => column("amount", c)?,
        Amount::Split { debit, credit } => {
            column("debit", debit)?;
            column("credit", credit)?;
            // Every row would read as 0.
            if debit == credit {
                bail!(
                    "{debit} is named as both the debit and the credit column: name two columns, \
                     or that one with --amount"
                );
            }
        }
    }
    if m.description.is_empty() {
        bail!("name the description's column with --description");
    }
    for name in &mut m.description {
        column("description", name)?;
    }
    if let Some(id) = &mut m.id {
        column("id", id)?;
    }
    m.date_format = m.date_format.trim().to_string();
    if !DATE_FORMATS.contains(&m.date_format.as_str()) {
        bail!(
            "{} is not a date format: {}",
            m.date_format,
            DATE_FORMATS.join(", ")
        );
    }
    if let Some(p) = &mut m.pending {
        column("pending", &mut p.column)?;
        p.word = fold(&p.word);
        if p.word.is_empty() {
            bail!("name the word that marks a row pending, as Status=Pending");
        }
    }
    m.currency = m.currency.trim().to_uppercase();
    if currency::decimals(&m.currency).is_none() {
        bail!("{} is not an ISO 4217 currency code, as NZD", m.currency);
    }
    Ok(m)
}

impl Money {
    /// The mapping kept for this header row and account, if any.
    fn kept_layout(&self, cells: &[String], account: &str) -> anyhow::Result<Option<Mapping>> {
        let kept: Option<String> = self
            .conn
            .query_row(
                "SELECT mapping FROM money_layouts WHERE header = ?1 AND account = ?2",
                params![header_key(cells), account],
                |r| r.get(0),
            )
            .optional()?;
        Ok(kept.map(|m| serde_json::from_str(&m)).transpose()?)
    }

    /// Reads one export into `account`: by `mapping`, which is kept for the file's header row
    /// and that account, or else by the mapping kept for them before. All of it is kept, or none.
    ///
    /// A row with the bank's id is kept once per account and id; the same id with another day,
    /// amount or currency refuses the file. A row without one is matched on its account, day,
    /// currency, amount and `matched` description: of the rows this file holds alike, only as
    /// many as the record does not already hold are added, so exports that overlap come to the
    /// same record whatever their order, or the order of a day's rows.
    ///
    /// A mapping that differs from the one kept, for an account that holds records read by that
    /// layout, writes nothing: the rows it would add sit beside the ones read the other way.
    pub fn import(
        &self,
        bytes: &[u8],
        mapping: Option<Mapping>,
        account: &str,
        now_ms: i64,
    ) -> anyhow::Result<Imported> {
        // The switch is looked at first, so money off is said before anything about the file, and
        // the file is read into its rows with no lock held. Then one change looks at the switch
        // again, looks up the kept mapping and everything held, once, and writes, so nothing it
        // judges can change under it.
        self.must_be_on()?;
        let account = account_label(account)?;
        let mapping = mapping.map(checked).transpose()?;
        let records = records(bytes)?;
        self.transaction(|| {
            self.must_be_on()?;
            self.import_in(&records, mapping, &account, now_ms)
        })
    }

    fn import_in(
        &self,
        records: &[(u64, Vec<String>)],
        mapping: Option<Mapping>,
        account: &str,
        now_ms: i64,
    ) -> anyhow::Result<Imported> {
        // The row the header is on, its mapping, and the mapping kept for it before, if any.
        let mut found = None;
        for (at, (_, cells)) in records.iter().take(HEADER_WITHIN).enumerate() {
            let (m, before) = match &mapping {
                Some(m) => (m.clone(), None),
                None => match self.kept_layout(cells, account)? {
                    Some(m) => (m.clone(), Some(m)),
                    None => continue,
                },
            };
            if let Some(columns) = Columns::find(cells, &m) {
                found = Some((at, m, columns, before));
                break;
            }
        }
        let Some((at, kept, mut columns, before)) = found else {
            if mapping.is_some() {
                bail!("no row in the first {HEADER_WITHIN} records holds every column named");
            }
            return Err(Unknown.into());
        };
        let (header_line, header_cells) = &records[at];
        // A cell with a digit and no letter, of any script, holds a value, not a name: the row is
        // refused, since a kept header outlives its records.
        let value = |c: &String| c.contains(char::is_numeric) && !c.contains(char::is_alphabetic);
        if header_cells.iter().any(value) {
            bail!(
                "line {header_line}: the row holding the columns named has a cell of figures and \
                 no letters, so it reads as a row of values, not of names (a column named by a \
                 year or a number alone reads so too); the file needs a first row with the names \
                 of its columns; nothing was kept, the mapping neither"
            );
        }
        // A quote left open in the header joins the rows after it into the header.
        if header_cells.iter().any(|c| c.contains(['\n', '\r'])) {
            bail!(
                "line {header_line}: a quote opened in the header is closed on a later line, or \
                 never, so rows are joined in one cell; nothing was kept, the mapping neither"
            );
        }
        let header = header_key(header_cells);
        let new = mapping.is_some();
        let before = if new {
            self.kept_layout(header_cells, account)?
        } else {
            before
        };
        if let Some(twice) = kept_columns(&kept)
            .into_iter()
            .find(|name| header_cells.iter().filter(|c| c == name).count() > 1)
        {
            bail!(
                "the header names the column {twice} twice, so brain cannot tell which to read; \
                 nothing was kept"
            );
        }
        // A Currency column is read whether the mapping names it or not, so two are refused too.
        if header_cells
            .iter()
            .filter(|c| fold(c) == "currency")
            .count()
            > 1
        {
            bail!(
                "the header names the column Currency twice, so brain cannot tell which to read; \
                 nothing was kept"
            );
        }
        let decimals = currency::decimals(&kept.currency).context("the kept currency")?;
        let mut done = Imported {
            account: account.to_string(),
            currency: kept.currency.clone(),
            ..Imported::default()
        };
        let data: Vec<_> = records[at + 1..]
            .iter()
            .filter(|(_, cells)| !cells.iter().all(String::is_empty))
            .collect();
        // A summary line, with no digit where its date would be, says nothing of how the bank ends
        // its rows, here as below. One dated row alone may be shifted, so with fewer than two every
        // row counts.
        let dated = |c: &[String]| {
            (c.get(columns.date)).is_some_and(|d| d.contains(|d: char| d.is_ascii_digit()))
        };
        let every = data.iter().filter(|(_, c)| dated(c)).count() < 2;
        let mut lengths = (data.iter())
            .filter(|(_, c)| every || dated(c))
            .map(|(_, c)| c.len());
        let trailing = lengths.next().filter(|len| lengths.all(|l| l == *len));
        // The header's own trailing commas count only where no dated row stops short of them: a
        // row that does is from a bank that does not end its rows so, and a longer one is shifted.
        if data.iter().any(|(_, c)| {
            // The lower bound comes first: a shorter row may have no date cell to index. A
            // row whose date does not read, a summary line, says nothing of the bank's rows.
            c.len() >= columns.width
                && c.len() < columns.cells
                && day(&kept.date_format, &c[columns.date]).is_some()
        }) {
            columns.cells = columns.width;
        }
        let mut rows = Vec::new();
        for (line, cells) in &data {
            done.read += 1;
            match columns.row(*line, cells, &kept, decimals, trailing)? {
                Read::Row(row) => rows.push(row),
                Read::Pending => done.pending += 1,
                Read::Refused => done.refused.push(*line),
                Read::NegativeSide => {
                    done.refused.push(*line);
                    done.negative_side += 1;
                }
            }
        }
        if rows.is_empty() && !done.refused.is_empty() {
            // Said only where a row was longer than the header, its own trailing commas counted,
            // and empty past its last named column: a trailing comma with no common length is
            // then the likely cause, not the amounts.
            let ends = data.iter().any(|(_, c)| {
                c.len() > columns.cells && c[columns.width..].iter().all(String::is_empty)
            });
            let odd = data.windows(2).find(|w| w[0].1.len() != w[1].1.len());
            let because = odd.filter(|_| ends).map_or(String::new(), |w| {
                format!(
                    " Line {} has another number of cells than line {}, so no common end of row \
                     could be found.",
                    w[1].0, w[0].0
                )
            });
            let negative =
                negative_sides(done.negative_side).map_or(String::new(), |s| format!(" {s}"));
            bail!(
                "no row has a date and an amount this mapping reads, so either the columns or the \
                 date format are wrong, or the file holds no transactions; nothing was kept, the \
                 mapping neither.{because}{negative}"
            );
        }
        // One id is one transaction, so an id twice in one file is no id.
        let mut ids: HashMap<&str, u64> = HashMap::new();
        for row in &rows {
            if let Some(id) = &row.id
                && let Some(first) = ids.insert(id, row.line)
            {
                bail!(
                    "lines {first} and {}: the same id twice in one file, so its column may not \
                     be the bank's transaction id; nothing was kept. Name this file's columns \
                     again, leaving out --id, or naming as --id the column that names each \
                     transaction once",
                    row.line
                );
            }
        }
        // Whether every date would also read month first: said once for a layout, and only while
        // that layout holds no day past the 12th that would settle it.
        let date = columns.date;
        let both_ways = kept.date_format.starts_with('d') && !rows.is_empty() && {
            let cells: HashMap<u64, &str> = records
                .iter()
                .map(|(line, cells)| (*line, cells.get(date).map_or("", String::as_str)))
                .collect();
            let other = |r: &Row| swapped(&kept.date_format, cells[&r.line]);
            rows.iter().all(|r| other(r).is_some()) && rows.iter().any(|r| other(r) != Some(r.day))
        };
        let key = |r: &Row| (r.day, r.amount, matched(&r.description));
        let (quoted, typed) = (format!("\"{account}\""), shell_word(account));
        if let Some(before) = &before
            && *before != kept
            && self.holds(account, &header)?
        {
            bail!(
                "{quoted} already holds records read by another mapping of this layout, so these \
                 would sit beside them; nothing was kept. To read them again another way, remove \
                 that account first (brain money remove --account={typed}), which removes \
                 everything it holds, and import its files again"
            );
        }
        // A row read by another layout may differ in its words, sign or id from the same
        // transaction read by this one, so it is matched by nothing: no file is read over a day
        // the account holds from another layout, whichever was first.
        if let (Some(first), Some(last)) = (
            rows.iter().map(|r| r.day).min(),
            rows.iter().map(|r| r.day).max(),
        ) && let Some((from, to, days)) = self.other_layout(account, &header, first, last)?
        {
            let held = if days == 1 {
                format!("on {from}")
            } else {
                format!("on {days} days from {from} to {to}")
            };
            bail!(
                "{quoted} holds records read by another layout {held}, inside this file's days, \
                 so its rows would be counted twice; nothing was kept. Import only files whose \
                 days do not overlap the days held from another layout; a day held in part needs \
                 a look against the bank. To start over in one layout, remove the account (brain \
                 money remove --account={typed}) and import the new layout's files first, then \
                 older files whose days do not overlap them"
            );
        }
        if new {
            self.conn.execute(
                "INSERT INTO money_layouts(header, account, mapping) VALUES (?1, ?2, ?3)
                 ON CONFLICT(header, account) DO UPDATE SET mapping = excluded.mapping",
                params![header, account, serde_json::to_string(&kept)?],
            )?;
        }
        // A layout marked warned holds records of its own, which removal unmarks and a changed
        // mapping cannot be taken over, so the mark is read as it stands now.
        let warned: bool = self.conn.query_row(
            "SELECT warned FROM money_layouts WHERE header = ?1 AND account = ?2",
            params![header, account],
            |r| r.get(0),
        )?;
        if both_ways && !warned && !self.past_the_12th(account, &header)? {
            done.both_ways = true;
            self.conn.execute(
                "UPDATE money_layouts SET warned = 1 WHERE header = ?1 AND account = ?2",
                params![header, account],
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
                Some(id) => {
                    let held: Option<(String, String, i64)> = self
                        .conn
                        .query_row(
                            "SELECT day, currency, amount FROM money_transactions
                             WHERE account = ?1 AND bank_id = ?2",
                            params![account, id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    let this = (row.day.to_string(), kept.currency.clone(), row.amount);
                    match held {
                        Some(held) if held != this => bail!(clash(row.line)),
                        Some(_) => false,
                        None => true,
                    }
                }
                None => {
                    let n = room.get_mut(&key(row)).context("a row's match")?;
                    *n -= 1;
                    *n >= 0
                }
            };
            if add {
                // A row that cannot be written fails the import, which then keeps nothing.
                let written = self.conn.execute(
                    "INSERT INTO money_transactions(account, day, currency, amount,
                     description, matched, bank_id, layout, imported_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        account,
                        row.day.to_string(),
                        kept.currency,
                        row.amount,
                        row.description,
                        matched(&row.description),
                        row.id,
                        header,
                        now_ms
                    ],
                );
                if let Err(e) = written {
                    bail!(
                        "line {}: this row could not be written; nothing was kept: {e}",
                        row.line
                    );
                }
                done.added += 1;
            } else {
                done.held += 1;
            }
        }
        Ok(done)
    }

    /// The first and last day, and how many days, `account` holds a record read by a layout
    /// other than `header` on from `first` to `last`, if any.
    fn other_layout(
        &self,
        account: &str,
        header: &str,
        first: Date,
        last: Date,
    ) -> anyhow::Result<Option<(String, String, i64)>> {
        let held: (Option<String>, Option<String>, i64) = self.conn.query_row(
            "SELECT min(day), max(day), count(DISTINCT day) FROM money_transactions
             WHERE account = ?1 AND layout <> ?2 AND day >= ?3 AND day <= ?4",
            params![account, header, first.to_string(), last.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(match held {
            (Some(from), Some(to), days) => Some((from, to, days)),
            _ => None,
        })
    }

    /// Whether `account` holds a record read by the layout `header` on a day past the 12th,
    /// which settles that layout's order of day and month; another layout's says nothing of it.
    fn past_the_12th(&self, account: &str, header: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM money_transactions WHERE account = ?1 AND layout = ?2
             AND CAST(substr(day, 9, 2) AS INTEGER) > 12)",
            params![account, header],
            |r| r.get(0),
        )?)
    }

    /// Whether `account` holds a record read by the layout `header`.
    fn holds(&self, account: &str, header: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM money_transactions WHERE account = ?1 AND layout = ?2)",
            params![account, header],
            |r| r.get(0),
        )?)
    }
}

/// Why a row's id refuses the file: never its figure.
fn clash(line: u64) -> String {
    format!(
        "line {line}: its id is the id of a held transaction with another day, amount or \
         currency; nothing was kept. If the bank corrected the row, download the account's \
         files from the bank again, so that none holds the old row, then remove the account \
         and import those"
    )
}

/// Every column a mapping names.
fn kept_columns(m: &Mapping) -> Vec<&String> {
    let mut names = vec![&m.date];
    match &m.amount {
        Amount::Signed(c) | Amount::SpendPositive(c) => names.push(c),
        Amount::Split { debit, credit } => names.extend([debit, credit]),
    }
    names.extend(&m.description);
    names.extend(&m.id);
    names.extend(m.pending.as_ref().map(|p| &p.column));
    names
}
