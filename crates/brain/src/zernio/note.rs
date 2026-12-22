//! The week's note as text, and when it may replace the one already there. A pull Zernio cut short
//! (its quota, a busy answer, a failed read, a ticked account gone) never replaces a note that
//! holds more numbers: the frontmatter says how many rows hold numbers and whether the pull was
//! complete, so the next pull can tell.

use std::path::Path;

use brain_note::Split;

use super::client::Account;
use super::pull::{Ask, BUSY, Cut, Got, Pulled, Row};
use crate::import::provider::{Outcome, id_of, note, write};

/// How much of a post's text the note shows.
const EXCERPT: usize = 60;
/// The frontmatter key that holds how many rows hold numbers.
const READ: &str = "numbers_read";
const COMPLETE: &str = "complete";

pub(super) struct Parts<'a> {
    pub ask: &'a Ask<'a>,
    pub accounts: &'a [Account],
    pub rows: &'a [Row],
    pub missing: &'a [String],
    pub no_slot: usize,
    pub undated: usize,
    pub cut: &'a Cut,
    pub complete: bool,
    pub read: usize,
}

/// `text` on one line, safe in one table cell, and never read as a link: a `|` would end the cell
/// and `[[` would open a wikilink in brain's notes. Square brackets become round ones outright,
/// since taking one bracket off a run only shortens it (`[[[x]]]` would still hold `[[x]]`).
pub(super) fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
        .replace('[', "(")
        .replace(']', ")")
}

pub(super) fn excerpt(text: Option<&str>) -> String {
    let line = cell(text.unwrap_or_default());
    if line.is_empty() {
        return "(no text)".into();
    }
    let cut: String = line.chars().take(EXCERPT).collect();
    if cut.len() < line.len() {
        format!("{cut}...")
    } else {
        cut
    }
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

/// The note, with its frontmatter.
pub(super) fn render(p: &Parts) -> anyhow::Result<String> {
    let label = p.ask.week.label();
    let title = format!("Zernio posts, week {label}");
    let read = p.read.to_string();
    let fields = [
        ("title", title.as_str()),
        ("source", "zernio"),
        ("week", label.as_str()),
        (READ, read.as_str()),
        (COMPLETE, if p.complete { "yes" } else { "no" }),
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
            cell(&a.name()),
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
                        r.at,
                        r.platform,
                        cell(&r.post),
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
        b.push_str(&format!(
            "\nZernio's quota ran out during this pull; try again after {} to read the rest.\n",
            cell(at)
        ));
    }
    if p.cut.busy {
        b.push_str(&format!("\n{BUSY}\n"));
    }
    if p.no_slot > 0 {
        b.push_str(&format!(
            "\n{} booked posts have no time in Zernio, so they are in no week.\n",
            p.no_slot
        ));
    }
    if p.undated > 0 {
        b.push_str(&format!("\n{}\n", undated_line(p.undated)));
    }
    b
}

/// What saving a pull did.
#[derive(Debug)]
pub(crate) enum Saved {
    Written(Outcome),
    /// The note there holds more numbers than this pull, which was not complete.
    KeptFuller,
    Nothing,
}

/// Whether `new` may replace a note that reads `old`. A complete pull may; one cut short only
/// when it holds more numbers than the note there says it does. A note that says nothing of its
/// numbers was not written by a pull that counted them, so a pull cut short keeps it.
fn replaces(old: Option<&str>, new: &Pulled) -> bool {
    let Some(old) = old else {
        return true;
    };
    if new.complete {
        return true;
    }
    let split = Split::parse(old);
    let read = split
        .fm
        .ok()
        .flatten()
        .and_then(|fm| fm.words(READ))
        .and_then(|n| n.trim().parse::<usize>().ok());
    read.is_some_and(|n| new.read > n)
}

/// Writes the note of `pulled` under `root`, unless it would replace a fuller one.
pub(crate) fn save(root: &Path, pulled: &Pulled) -> anyhow::Result<Saved> {
    let Some(rendered) = &pulled.note else {
        return Ok(Saved::Nothing);
    };
    let old = match std::fs::read_to_string(root.join(&rendered.rel)) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // Not text, or not readable: the writer below keeps what it cannot read as its own.
        Err(_) => None,
    };
    if !replaces(old.as_deref(), pulled) {
        return Ok(Saved::KeptFuller);
    }
    Ok(Saved::Written(write(root, std::slice::from_ref(rendered))?))
}
