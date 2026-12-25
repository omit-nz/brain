//! The week's note as text, and when it may replace the one already there. A pull never replaces
//! a note where a row would lose numbers, whatever the cause (Zernio still counting, no data, its
//! quota, a busy or refused answer, no answer at all, a failed read, a post taken down, an
//! account's list not read, a metric no longer given), and no other row's gain makes up for it: the
//! frontmatter says how many numbers each row holds, each filled cell counted, so the next pull can
//! tell. A row Zernio no longer lists, its account read, is gone by Zernio's word, and one of an
//! account no longer ticked by the person's: neither holds the note back.

use std::collections::BTreeMap;
use std::path::Path;

use brain_note::{Frontmatter, Split, holds_secret};

use super::Key;
use super::client::{LEFT_OUT, kept};
use super::pull::{Ask, BUSY, Cut, Got, Pulled, Row, UNREACHED};
use crate::import::provider::{Outcome, Rendered, id_of, note, sha, write_keeping};

/// How much of a post's text the note shows.
const EXCERPT: usize = 60;
/// The frontmatter key that holds how many numbers the rows hold, each filled cell (a 0 among
/// them, no data not). A note with this alone, from before `ROWS`, is judged by it.
const READ: &str = "numbers_read";
/// The key that holds the same for each row with any, as `account.row.count` apart by spaces, the
/// first two as `digest` gives them.
const ROWS: &str = "numbers_by_row";

/// A row's account and the row, as digests: short, the same at every pull, and nothing of Zernio's.
type RowId = (String, String);

fn digest(text: &str) -> String {
    sha(text.as_bytes())[..8].to_string()
}

/// How many numbers each of `rows` holds.
fn counts(rows: &[Row]) -> BTreeMap<RowId, usize> {
    let mut of = BTreeMap::new();
    for r in rows {
        let row = digest(&format!("{}\n{}\n{}", r.account_id, r.platform, r.post));
        *of.entry((digest(&r.account_id), row)).or_default() += r.got.count();
    }
    of
}

/// The counts a note's frontmatter holds, or `None` when it holds none brain can read.
fn counts_in(fm: &Frontmatter) -> Option<BTreeMap<RowId, usize>> {
    fm.words(ROWS)?
        .split(' ')
        .map(|entry| {
            let (row, n) = entry.rsplit_once('.')?;
            let (account, row) = row.split_once('.')?;
            Some(((account.into(), row.into()), n.parse().ok()?))
        })
        .collect()
}

/// A piece of the note's body.
enum Part {
    /// Words or numbers of brain's own.
    Ours(String),
    /// A text of Zernio's, which may be left out.
    Theirs(String),
}

fn ours(text: impl Into<String>) -> Part {
    Part::Ours(text.into())
}

/// The one way a text of Zernio's goes into the note: as `cell` makes it, and judged by `settle`.
fn theirs(text: &str) -> Part {
    Part::Theirs(cell(text))
}

/// `line` as text, with the parts at `out` left out.
fn written(line: &[Part], out: &[usize]) -> String {
    line.iter()
        .enumerate()
        .map(|(i, part)| match part {
            Part::Theirs(_) if out.contains(&i) => LEFT_OUT,
            Part::Ours(text) | Part::Theirs(text) => text,
        })
        .collect()
}

/// `lines` as text, and how many texts of Zernio's were left out. `holds_secret` is asked of each
/// line as it will stand, with the line under it, since a name at the end of one can take the
/// start of the next for its value. Where it says yes, the texts are put back one at a time and
/// each that brings the yes back stays out, so one text costs its own cell and two that make a
/// pair cost the second. Read from the last line up, so the line under each is settled first.
fn settle(lines: &[Vec<Part>]) -> (String, usize) {
    let mut done: Vec<String> = Vec::new();
    let mut left_out = 0;
    for line in lines.iter().rev() {
        let below = done.last().map_or("", String::as_str);
        let holds = |out: &[usize]| holds_secret(&format!("{}{below}", written(line, out)));
        let mut out = Vec::new();
        if holds(&out) {
            out = (0..line.len())
                .filter(|i| matches!(line[*i], Part::Theirs(_)))
                .collect();
            for i in out.clone() {
                let without: Vec<usize> = out.iter().copied().filter(|o| *o != i).collect();
                if !holds(&without) {
                    out = without;
                }
            }
        }
        // `kept` leaves out a text whose cut would hide what it looks like.
        left_out += (0..line.len())
            .filter(|i| match &line[*i] {
                Part::Theirs(text) => out.contains(i) || text.contains(LEFT_OUT),
                Part::Ours(_) => false,
            })
            .count();
        done.push(written(line, &out));
    }
    done.reverse();
    (done.concat(), left_out)
}

pub(super) fn left_out_line(left_out: usize) -> String {
    format!(
        "Left out of this pull's note: {left_out} text(s) from Zernio that look like they hold a \
         key. The numbers stay."
    )
}

/// An account as the note lists it, its platform and name already redacted, on one line and cut.
pub(super) struct Shown {
    pub platform: String,
    pub name: String,
    pub followers: Option<f64>,
}

pub(super) struct Parts<'a> {
    pub ask: &'a Ask<'a>,
    pub accounts: &'a [Shown],
    pub rows: &'a [Row],
    /// Ticked account ids Zernio no longer shows, already redacted.
    pub missing: &'a [String],
    pub unlisted: &'a [Unlisted],
    pub no_slot: &'a NoSlot,
    pub undated: usize,
    pub cut: &'a Cut,
    pub read: usize,
}

/// `text` on one line, safe in one table cell, and never read as a link or a tag: a `|` would end
/// the cell, `[[` would open a wikilink in brain's notes, and a `#` would let a caption tag the
/// whole note (`#no-ai` in a body keeps the note from every model). Square brackets become round
/// ones outright, since taking one bracket off a run only shortens it (`[[[x]]]` would still hold
/// `[[x]]`); every `#` is taken out.
pub(super) fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
        .replace('[', "(")
        .replace(']', ")")
        .replace('#', "")
}

/// The most characters of a name, platform or post id of Zernio's that the note and the terminal
/// show: the id used to ask Zernio or to match is never cut.
pub(super) const NAME_SHOWN: usize = 100;

/// Text from Zernio as the note holds it: `kept`, then as `cell` makes it.
pub(super) fn clip(text: &str, most: usize, key: &Key) -> String {
    cell(&kept(text, most, key))
}

pub(super) fn excerpt(text: Option<&str>, key: &Key) -> String {
    let line = clip(text.unwrap_or_default(), EXCERPT, key);
    if line.is_empty() {
        return "(no text)".into();
    }
    line
}

pub(super) fn shown(n: Option<f64>) -> String {
    match n {
        None => "no data".into(),
        Some(n) if n.fract() == 0.0 => format!("{n:.0}"),
        Some(n) => format!("{n:.1}"),
    }
}

/// A ticked account whose list of native posts was not read, its texts already redacted.
pub(super) struct Unlisted {
    pub platform: String,
    pub name: String,
    pub why: String,
    /// What the person can do about it.
    pub todo: &'static str,
}

fn unlisted_parts(u: &Unlisted) -> Vec<Part> {
    vec![
        ours("The native posts of "),
        theirs(&u.platform),
        ours(" "),
        theirs(&u.name),
        ours(" could not be read in this pull. "),
        theirs(&u.why),
        ours(format!(". {}.", u.todo)),
    ]
}

pub(super) fn unlisted_line(unlisted: &Unlisted) -> String {
    written(&unlisted_parts(unlisted), &[])
}

fn missing_parts(missing: &[String]) -> Vec<Part> {
    let mut parts = vec![ours(format!(
        "Zernio no longer shows {} ticked account(s): ",
        missing.len()
    ))];
    for (n, id) in missing.iter().enumerate() {
        if n > 0 {
            parts.push(ours(", "));
        }
        parts.push(theirs(id));
    }
    parts.push(ours(". Run brain feed zernio connect to choose again."));
    parts
}

pub(super) fn missing_line(missing: &[String]) -> String {
    written(&missing_parts(missing), &[])
}

pub(super) fn undated_line(undated: usize) -> String {
    format!("{undated} native posts have no publish time brain can read, so they are in no week.")
}

/// Booked posts that went out, or failed to, on a platform with no time in Zernio.
#[derive(Default)]
pub(super) struct NoSlot {
    pub posts: usize,
    /// Some of those posts have a time on another platform.
    pub some_timed: bool,
}

pub(super) fn no_slot_line(no_slot: &NoSlot) -> String {
    let n = no_slot.posts;
    if no_slot.some_timed {
        format!(
            "Some platforms of {n} booked posts have no time in Zernio, so they are in no week's note."
        )
    } else {
        format!("{n} booked posts have no time in Zernio, so they are in no week's note.")
    }
}

/// When to try again, with no stop at the end, so each place can end it as it needs.
pub(crate) fn quota_says(at: &str) -> String {
    format!("Zernio's quota is used up; try again after {at}")
}

pub(super) fn refused_line(status: u16) -> String {
    format!(
        "Zernio refused to give numbers ({status}); this key or plan may not include analytics, \
         so no more were asked."
    )
}

/// The note, with its frontmatter, and how many texts of Zernio's it leaves out.
pub(super) fn render(p: &Parts) -> anyhow::Result<(String, usize)> {
    let label = p.ask.week.label();
    let title = format!("Zernio posts, week {label}");
    let read = p.read.to_string();
    let by_row: Vec<String> = counts(p.rows)
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|((account, row), n)| format!("{account}.{row}.{n}"))
        .collect();
    let by_row = by_row.join(" ");
    // The day search dates the note by: nothing else in it holds one.
    let monday = p.ask.week.monday.to_string();
    let fields = [
        ("title", title.as_str()),
        ("date", monday.as_str()),
        ("source", "zernio"),
        ("week", label.as_str()),
        (READ, read.as_str()),
        (ROWS, by_row.as_str()),
    ];
    // A week with no numbers has none to keep.
    let fields = &fields[..fields.len() - usize::from(by_row.is_empty())];
    let (body, left_out) = settle(&body(p));
    let text = note(&id_of(&format!("zernio:{label}")), fields, p.ask.me, &body)?;
    Ok((text, left_out))
}

/// The lines of the note under its frontmatter, each text of Zernio's a part of its own.
fn body(p: &Parts) -> Vec<Vec<Part>> {
    let ask = p.ask;
    let w = ask.week;
    let mut b = vec![vec![ours(format!(
        "# Zernio posts, week {}\n\n{} to {}. Read from Zernio on {}. Booked means booked through \
         Zernio, native means published in the platform's own app. Pending means Zernio was still \
         collecting the numbers; no data means it gave none.\n\n## Accounts\n\n",
        w.label(),
        w.monday,
        w.sunday(),
        ask.now.to_zoned(ask.tz.clone()).date()
    ))]];
    for a in p.accounts {
        // A comma, not a colon: `@topsecret: followers` would read as a name given a value.
        b.push(vec![
            ours("- "),
            theirs(&a.platform),
            ours(" "),
            theirs(&a.name),
            ours(format!(", followers {}\n", shown(a.followers))),
        ]);
    }
    let mut said = Vec::new();
    if !p.missing.is_empty() {
        said.push(missing_parts(p.missing));
    }
    said.extend(p.unlisted.iter().map(unlisted_parts));
    for parts in said {
        b.push(vec![ours("\n")]);
        b.push(parts.into_iter().chain([ours("\n")]).collect());
    }
    let mut say = |text: String| b.push(vec![ours(text)]);
    say("\n## Posts\n\n".into());
    if p.rows.is_empty() {
        let none = if p.unlisted.is_empty() {
            "No posts this week.\n"
        } else {
            "No posts this week in what was read.\n"
        };
        say(none.into());
    } else {
        say("| Date | Platform | Origin | Account | Post | Likes | Comments | Views | Reach | Saves |\n|---|---|---|---|---|---|---|---|---|---|\n".into());
        for r in p.rows {
            let all = |s: &str| -> [String; 5] { std::array::from_fn(|_| s.to_string()) };
            let cells: [String; 5] = match &r.got {
                Got::Numbers(n) => [n.likes, n.comments, n.views, n.reach, n.saves].map(shown),
                Got::Pending(_) => all("pending"),
                Got::NoData(_) => all("no data"),
                Got::NotYet => all("not out yet"),
                Got::NotRead | Got::Failed(_) => all("not read"),
                Got::PostFailed => all("failed"),
                Got::NotOut(word) => all(word),
            };
            b.push(vec![
                ours(format!("| {} | ", r.at.to_zoned(ask.tz.clone()).date())),
                theirs(&r.platform),
                ours(format!(" | {} | ", r.origin.word())),
                theirs(&r.account),
                ours(" | "),
                theirs(&r.excerpt),
                ours(format!(" | {} |\n", cells.join(" | "))),
            ]);
        }
    }
    // The rows `pick` gives a reason for, under `heading`: `says` is brain's own lead to it.
    let mut list = |heading: &str, says: &str, pick: &dyn Fn(&Got) -> Option<String>| {
        let mut heading = Some(ours(format!("\n{heading}:\n\n")));
        for r in p.rows {
            let Some(why) = pick(&r.got) else {
                continue;
            };
            b.extend(heading.take().map(|h| vec![h]));
            b.push(vec![
                ours(format!("- {} ", r.at.to_zoned(ask.tz.clone()).date())),
                theirs(&r.platform),
                ours(" post "),
                theirs(&clip(&r.post, NAME_SHOWN, ask.client.key)),
                ours(format!(": {says}")),
                theirs(&why),
                ours("\n"),
            ]);
        }
    };
    list("Not read", "", &|g| match g {
        Got::Failed(why) => Some(why.clone()),
        _ => None,
    });
    list("Pending", "Zernio says: ", &|g| match g {
        Got::Pending(why) => why.clone(),
        _ => None,
    });
    list("No data", "Zernio says: ", &|g| match g {
        Got::NoData(why) => why.clone(),
        _ => None,
    });
    if let Some(at) = &p.cut.quota {
        b.push(vec![
            ours(format!("\n{}", quota_says(""))),
            theirs(at),
            ours(" to read the rest.\n"),
        ]);
    }
    let mut say = |text: &str| b.push(vec![ours(format!("\n{text}\n"))]);
    if p.cut.busy {
        say(BUSY);
    }
    if p.cut.unreached {
        say(UNREACHED);
    }
    if let Some(status) = p.cut.refused {
        say(&refused_line(status));
    }
    if p.no_slot.posts > 0 {
        say(&no_slot_line(p.no_slot));
    }
    if p.undated > 0 {
        say(&undated_line(p.undated));
    }
    b
}

/// What saving a pull did.
#[derive(Debug)]
pub(crate) enum Saved {
    /// Handed to the note writer, which says whether it was new, updated, unchanged, kept as the
    /// person changed it or withheld.
    Written(Outcome),
    /// The note there holds numbers this pull did not read.
    KeptFuller,
}

/// Whether `new` may replace a note that reads `old`: only when no row `old` counts loses any
/// number. A row not in `new` is lost only when its account is ticked and was not read; else the
/// post is gone from the week, or the account was unticked. A note from before rows were counted
/// goes by its total. The writer asks it of the note as it read it; a file that says nothing of its
/// numbers goes on, and the writer keeps any file brain did not write as it is.
fn replaces(old: &str, new: &Pulled) -> bool {
    let Some(fm) = Split::parse(old).fm.ok().flatten() else {
        return true;
    };
    let Some(held) = counts_in(&fm) else {
        let read = fm.words(READ).and_then(|n| n.trim().parse::<usize>().ok());
        return read.is_none_or(|n| new.read >= n);
    };
    let now = counts(&new.rows);
    let unread: Vec<String> = new.unread.iter().map(|id| digest(id)).collect();
    held.iter().all(|(row, n)| match now.get(row) {
        Some(read) => read >= n,
        None => !unread.contains(&row.0),
    })
}

/// Writes `rendered`, the note of `pulled`, under `root`, unless a row would lose numbers.
/// The writer reads the note once and asks `replaces` of those bytes; a file that is not text is
/// kept as the person's.
pub(crate) fn save(root: &Path, rendered: &Rendered, pulled: &Pulled) -> anyhow::Result<Saved> {
    let o = write_keeping(root, std::slice::from_ref(rendered), &|old| {
        !replaces(old, pulled)
    })?;
    if !o.held.is_empty() {
        return Ok(Saved::KeptFuller);
    }
    Ok(Saved::Written(o))
}
