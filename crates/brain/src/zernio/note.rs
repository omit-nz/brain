//! The week's note as text, and when it may replace the one already there. A pull replaces a note
//! only when every number the note holds is a number in the pull too; a missing row has none, and a
//! number gained never pays for one lost. Whatever the cause (Zernio still counting, no data, its
//! quota, a busy or refused answer, no answer at all, a failed read, a post taken down or deleted,
//! an account gone or no longer ticked, another account's key, a metric no longer given), brain
//! cannot tell it from numbers lost, so the note stays until the person takes the new pull. The
//! frontmatter holds a mark for each filled cell, so the next pull can tell.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use brain_note::{Frontmatter, Split, holds_secret};

use super::Key;
use super::client::{LEFT_OUT, Numbers, kept};
use super::pull::{Ask, BUSY, Cut, Got, Pulled, Row, UNREACHED};
use crate::import::provider::{Outcome, Rendered, id_of, note, sha, write_keeping};

/// How much of a post's text the note shows.
const EXCERPT: usize = 60;
/// The frontmatter key that holds how many numbers the rows hold, each filled cell (a 0 among
/// them, no data not). A note with this alone is judged by it.
const READ: &str = "numbers_read";
/// The key that holds the mark of each of those cells, apart by spaces. Releases 0.14.0 and
/// 0.14.1 write and read the same key and marks.
const CELLS: &str = "cells_read";
/// The key a build before the marks held its counts under, for each row with any, as
/// `digest.count` apart by spaces: read, never written.
const ROWS: &str = "numbers_by_row";

/// The mark of one number, by its post, platform, account and metric: short, the same at every
/// pull, and nothing of Zernio's. Another way to make one would keep every note there is.
fn mark(r: &Row, metric: &str) -> String {
    let of = format!("{}\n{}\n{}\n{metric}", r.post, r.platform, r.account_id);
    id_of(&of).replace('-', "")[..16].to_string()
}

/// A mark for each number `rows` hold.
fn marks(rows: &[Row]) -> BTreeSet<String> {
    rows.iter()
        .flat_map(|r| r.got.metrics().into_iter().map(move |metric| (r, metric)))
        .map(|(r, metric)| mark(r, metric))
        .collect()
}

/// How many numbers each of `rows` holds, by a digest of its account, platform and post.
fn counts(rows: &[Row]) -> BTreeMap<String, usize> {
    let mut of = BTreeMap::new();
    for r in rows {
        let row = sha(format!("{}\n{}\n{}", r.account_id, r.platform, r.post).as_bytes());
        *of.entry(row[..8].to_string()).or_default() += r.got.count();
    }
    of
}

/// The counts by row a note's frontmatter holds, or `None` when it holds none brain can read.
fn counts_in(fm: &Frontmatter) -> Option<BTreeMap<String, usize>> {
    fm.words(ROWS)?
        .split(' ')
        .map(|entry| {
            let (row, n) = entry.rsplit_once('.')?;
            Some((row.into(), n.parse().ok()?))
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
    pub unread: &'a [Unread],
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

/// What was not read for one ticked account, its texts already redacted: its list of native posts,
/// or the numbers of some posts.
pub(super) struct Unread {
    /// The account's id, platform and name; `None` for posts on several accounts, where Zernio
    /// does not say which it means.
    pub account: Option<[String; 3]>,
    /// The posts whose numbers were not read; 0 when it is the list.
    pub posts: usize,
    pub why: String,
    /// What the person can do about it.
    pub todo: String,
}

fn unread_parts(u: &Unread) -> Vec<Part> {
    let mut parts = vec![ours(match u.posts {
        0 => "The native posts".to_string(),
        n => format!("The numbers of {n} post(s)"),
    })];
    match &u.account {
        Some([_, platform, name]) => {
            parts.extend([ours(" of "), theirs(platform), ours(" "), theirs(name)]);
        }
        None => parts.push(ours(" on several accounts")),
    }
    parts.extend([
        ours(" could not be read in this pull. "),
        theirs(&u.why),
        ours(format!(". {}.", u.todo)),
    ]);
    parts
}

pub(super) fn unread_line(unread: &Unread) -> String {
    written(&unread_parts(unread), &[])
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
    let cells = marks(p.rows).into_iter().collect::<Vec<_>>().join(" ");
    // The day search dates the note by: nothing else in it holds one.
    let monday = p.ask.week.monday.to_string();
    let fields = [
        ("title", title.as_str()),
        ("date", monday.as_str()),
        ("source", "zernio"),
        ("week", label.as_str()),
        (READ, read.as_str()),
        (CELLS, cells.as_str()),
    ];
    // A week with no numbers has none to keep.
    let fields = &fields[..fields.len() - usize::from(cells.is_empty())];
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
    said.extend(p.unread.iter().map(unread_parts));
    for parts in said {
        b.push(vec![ours("\n")]);
        b.push(parts.into_iter().chain([ours("\n")]).collect());
    }
    let mut say = |text: String| b.push(vec![ours(text)]);
    say("\n## Posts\n\n".into());
    if p.rows.is_empty() {
        let none = if p.unread.is_empty() {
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
    /// The note there holds numbers this pull does not have.
    KeptFuller,
}

/// Whether `new` may replace a note that reads `old`: only when `new` has every number `old` has a
/// mark for, but for those its row's platform does not report. A note with no marks goes by its
/// counts by row, and one with neither by its total. The writer asks it of the note as it read it,
/// and only of one nobody has written in.
fn replaces(old: &str, new: &Pulled) -> bool {
    let Some(fm) = Split::parse(old).fm.ok().flatten() else {
        return true;
    };
    if let Some(held) = fm.words(CELLS) {
        let mut now = marks(&new.rows);
        // Releases 0.14.0 and 0.14.1 marked the likes and saves of an Instagram story. No pull has
        // what `Numbers::reported_by` leaves out of a row, so a mark for it holds nothing.
        now.extend(new.rows.iter().flat_map(|r| {
            let out = Numbers::left_out_by(&r.platform, r.story);
            out.into_iter().map(move |metric| mark(r, metric))
        }));
        return held.split_whitespace().all(|mark| now.contains(mark));
    }
    let Some(held) = counts_in(&fm) else {
        let read = fm.words(READ).and_then(|n| n.trim().parse::<usize>().ok());
        return read.is_none_or(|n| new.read >= n);
    };
    let now = counts(&new.rows);
    held.iter()
        .all(|(row, n)| now.get(row).is_some_and(|read| read >= n))
}

/// Writes `rendered`, the note of `pulled`, under `root`, unless it would lose a number.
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
