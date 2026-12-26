//! The week's note as text, and when it may replace the one already there. A pull never replaces
//! a note that holds a post's number it did not read, whatever it read elsewhere and whatever the
//! cause (Zernio still counting, no data, its quota, a busy or refused answer, a failed read, a
//! post taken down or deleted, an account gone, another account's key, a metric no longer given):
//! the frontmatter holds a mark for each cell the note holds as a number, one per post, platform,
//! account and metric, so the next pull can tell. It also says how many there are, which is all
//! that `main` and earlier builds write and read; a note with no marks goes by that count.
//! Follower counts have no mark: a pull that replaces the note replaces them too.

use std::collections::BTreeSet;
use std::path::Path;

use brain_note::Split;

use super::Key;
use super::client::redact;
use super::pull::{Ask, BUSY, Cut, Got, Pulled, Row};
use crate::import::provider::{Outcome, Rendered, id_of, note, write_keeping};

/// How much of a post's text the note shows.
const EXCERPT: usize = 60;
/// The frontmatter key that says how many cells the rows hold as numbers (a 0 among them, no
/// data not). `main` reads it as a count, so it never holds anything else.
const READ: &str = "numbers_read";
/// The key that holds the marks of those cells: what the next pull reads back.
const CELLS: &str = "cells_read";

/// An account as the note lists it, its name already redacted and on one line.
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
    pub no_slot: &'a NoSlot,
    pub undated: usize,
    pub cut: &'a Cut,
    pub read: &'a BTreeSet<String>,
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

/// Text from Zernio as brain keeps it: the key taken out, on one line as `cell` makes it, and cut
/// to at most `most` characters, the `...` that says so included.
pub(super) fn clip(text: &str, most: usize, key: &Key) -> String {
    let line = cell(&redact(text, key));
    if line.chars().count() <= most {
        return line;
    }
    let cut: String = line.chars().take(most.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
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

pub(super) fn missing_line(missing: &[String]) -> String {
    format!(
        "Zernio no longer shows {} ticked account(s): {}. Run brain feed zernio connect to choose \
         again.",
        missing.len(),
        missing
            .iter()
            .map(|id| cell(id))
            .collect::<Vec<_>>()
            .join(", ")
    )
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

/// The note, with its frontmatter.
pub(super) fn render(p: &Parts) -> anyhow::Result<String> {
    let label = p.ask.week.label();
    let title = format!("Zernio posts, week {label}");
    let count = p.read.len().to_string();
    let marks = p
        .read
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    // The day search dates the note by: nothing else in it holds one.
    let monday = p.ask.week.monday.to_string();
    let fields = [
        ("title", title.as_str()),
        ("date", monday.as_str()),
        ("source", "zernio"),
        ("week", label.as_str()),
        (READ, count.as_str()),
        (CELLS, marks.as_str()),
    ];
    note(
        &id_of(&format!("zernio:{label}")),
        &fields,
        p.ask.me,
        &body(p),
    )
}

fn body(p: &Parts) -> String {
    let ask = p.ask;
    let w = ask.week;
    let mut b = format!(
        "# Zernio posts, week {}\n\n{} to {}. Read from Zernio on {}. Booked means booked through \
         Zernio, native means published in the platform's own app. Pending means Zernio was still \
         collecting the numbers; no data means it gave none.\n\n## Accounts\n\n",
        w.label(),
        w.monday,
        w.sunday(),
        ask.now.to_zoned(ask.tz.clone()).date()
    );
    for a in p.accounts {
        b.push_str(&format!(
            "- {} {}: followers {}\n",
            cell(&a.platform),
            a.name,
            shown(a.followers)
        ));
    }
    if !p.missing.is_empty() {
        b.push_str(&format!("\n{}\n", missing_line(p.missing)));
    }
    b.push_str("\n## Posts\n\n");
    if p.rows.is_empty() {
        b.push_str("No posts this week.\n");
    } else {
        b.push_str("| Date | Platform | Origin | Account | Post | Likes | Comments | Views | Reach | Saves |\n");
        b.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
        for r in p.rows {
            let all = |s: &str| -> [String; 5] { std::array::from_fn(|_| s.to_string()) };
            let cells: [String; 5] = match &r.got {
                Got::Numbers(n) => [n.likes, n.comments, n.views, n.reach, n.saves].map(shown),
                Got::Pending => all("pending"),
                Got::NoData(_) => all("no data"),
                Got::NotYet => all("not out yet"),
                Got::NotRead | Got::Failed(_) => all("not read"),
                Got::PostFailed => all("failed"),
                Got::NotOut(word) => all(word),
            };
            b.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} |\n",
                r.at.to_zoned(ask.tz.clone()).date(),
                r.platform,
                r.origin.word(),
                r.account,
                r.excerpt,
                cells.join(" | ")
            ));
        }
    }
    let listed = |pick: &dyn Fn(&Got) -> Option<String>| -> Vec<String> {
        p.rows
            .iter()
            .filter_map(|r| {
                pick(&r.got).map(|why| {
                    // Zernio's words and ids, on one line and never a link, as in the table.
                    format!(
                        "- {} {} post {}: {}",
                        r.at.to_zoned(ask.tz.clone()).date(),
                        r.platform,
                        cell(&redact(&r.post, ask.client.key)),
                        cell(&why)
                    )
                })
            })
            .collect()
    };
    let failed = listed(&|g| match g {
        Got::Failed(why) => Some(why.clone()),
        _ => None,
    });
    if !failed.is_empty() {
        b.push_str(&format!("\nNot read:\n\n{}\n", failed.join("\n")));
    }
    let said = listed(&|g| match g {
        Got::NoData(Some(why)) => Some(format!("Zernio says: {why}")),
        _ => None,
    });
    if !said.is_empty() {
        b.push_str(&format!("\nNo data:\n\n{}\n", said.join("\n")));
    }
    if let Some(at) = &p.cut.quota {
        b.push_str(&format!("\n{} to read the rest.\n", quota_says(&cell(at))));
    }
    if p.cut.busy {
        b.push_str(&format!("\n{BUSY}\n"));
    }
    if let Some(status) = p.cut.refused {
        b.push_str(&format!("\n{}\n", refused_line(status)));
    }
    if p.no_slot.posts > 0 {
        b.push_str(&format!("\n{}\n", no_slot_line(p.no_slot)));
    }
    if p.undated > 0 {
        b.push_str(&format!("\n{}\n", undated_line(p.undated)));
    }
    b
}

/// What saving a pull did.
#[derive(Debug)]
pub(crate) enum Saved {
    /// Handed to the note writer, which says whether it was new, updated, unchanged, kept as the
    /// person changed it or withheld.
    Written(Outcome),
    /// The note there holds a number this pull did not read.
    KeptFuller,
}

/// Whether `new` may replace a note that reads `old`: only when every cell the note holds as a
/// number is a number in `new` too. A row missing from Zernio's answer is not a row brain can
/// know to be gone, so no pull is taken as whole. A post that comes back under another id has
/// marks no new pull holds: a native copy counted in its own row, then matched to its booked
/// post, keeps the note until it is deleted. The writer asks this of the note as it read it, and
/// only of one nobody has written in.
fn replaces(old: &str, new: &Pulled) -> bool {
    let Some(fm) = Split::parse(old).fm.ok().flatten() else {
        return true;
    };
    if let Some(marks) = fm.words(CELLS) {
        return marks.split_whitespace().all(|mark| new.read.contains(mark));
    }
    let count = fm.words(READ).and_then(|n| n.trim().parse::<usize>().ok());
    count.is_none_or(|n| new.read.len() >= n)
}

/// Writes `rendered`, the note of `pulled`, under `root`, unless it would replace a fuller one.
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
