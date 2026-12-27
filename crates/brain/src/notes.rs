//! Notes listed by date or folder, as `brain notes` and the `list_notes` tool both give them. The
//! index hides what the caller may not see, as it does for search, so nothing is judged here.

use std::fmt;
use std::path::Path;

use anyhow::Context;
use brain_index::{Index, Listed};
use brain_note::norm::{normalise, within};
use jiff::ToSpan;
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Said at the command line when more notes match than were named.
pub const MORE: &str = "More not listed: narrow the dates or folder, or raise the limit.";

const NONE: &str = "No note brain indexes matches.";

const BY_DAY: &str =
    "Notes that state no day, or only a day still to come, are not in a list by date.";

const DEFAULT_LIMIT: u32 = 20;

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    /// The first day to list, as 2026-12-01. Leaves out notes that state no day, or only one still
    /// to come.
    #[arg(long)]
    pub from: Option<String>,
    /// The last day to list, as 2026-12-31. Leaves out notes that state no day, or only one still
    /// to come.
    #[arg(long)]
    pub to: Option<String>,
    /// One month, as 2026-12, in place of from and to. Leaves out notes that state no day, or only
    /// one still to come.
    #[arg(long)]
    pub month: Option<String>,
    /// Only notes under this folder of their notes.
    #[arg(long, help = "Only notes under this folder of your notes")]
    pub folder: Option<String>,
    /// How many to name: 20 unless given; the tool names at most 100.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..),
          help = "How many to name: 20 unless given")]
    pub limit: Option<u32>,
}

/// A folder asked for that holds nothing the caller may be shown, whatever the reason.
#[derive(Debug)]
pub struct NoFolder(String);

impl fmt::Display for NoFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.trim().is_empty() {
            return f.write_str("no folder with an empty name holds a note brain can list");
        }
        write!(f, "no folder {} holds a note brain can list", self.0)
    }
}

impl std::error::Error for NoFolder {}

pub struct Page {
    pub notes: Vec<Listed>,
    /// Whether another note that matches was left out.
    pub more: bool,
    /// Whether days were asked for, which leaves out every note that has none.
    by_day: bool,
}

impl Page {
    /// The lines after the notes, with `more` when some are left out.
    pub fn after(&self, more: Option<&'static str>) -> Vec<String> {
        let none = self.notes.is_empty().then_some(NONE);
        let by_day = self.by_day.then_some(BY_DAY);
        let lines = [none, more, by_day].into_iter().flatten();
        lines.map(str::to_owned).collect()
    }
}

fn day(text: &str) -> anyhow::Result<Date> {
    // Only this form: the parser also takes a time, which would be dropped unsaid.
    Some(text)
        .filter(|t| t.len() == "2026-12-31".len())
        .and_then(|t| t.parse().ok())
        .with_context(|| format!("{text} is not a date: write it as 2026-12-31"))
}

/// The first and last day asked for.
fn days(ask: &Ask) -> anyhow::Result<(Option<Date>, Option<Date>)> {
    let from = ask.from.as_deref().map(day).transpose()?;
    let to = ask.to.as_deref().map(day).transpose()?;
    if let Some(month) = &ask.month {
        anyhow::ensure!(
            from.is_none() && to.is_none(),
            "give a month, or from and to, not both"
        );
        let first: Date = Some(month)
            .filter(|m| m.len() == "2026-12".len())
            .and_then(|m| format!("{m}-01").parse().ok())
            .with_context(|| format!("{month} is not a month: write it as 2026-12"))?;
        let last = first.checked_add((first.days_in_month() - 1).days())?;
        return Ok((Some(first), Some(last)));
    }
    if let (Some(from), Some(to)) = (from, to) {
        anyhow::ensure!(from <= to, "{to} is before {from}");
    }
    Ok((from, to))
}

/// The indexed notes `ask` matches, newest first, as whoever `index` answers may see them.
pub fn list(index: &Index, today: Date, ask: &Ask) -> anyhow::Result<Page> {
    let (from, to) = days(ask)?;
    let mut notes = index.listed(today)?;
    if let Some(asked) = &ask.folder {
        // No name, or a rooted one, is no folder of the vault, and both would read as all of it.
        // Judged before `normalise`, which looks a rooted path up on this computer.
        let flat = asked.replace('\\', "/");
        let folder = Some(Path::new(&flat))
            .filter(|p| !flat.is_empty() && !p.has_root())
            .and_then(normalise)
            .ok_or_else(|| NoFolder(asked.clone()))?;
        notes.retain(|n| {
            normalise(Path::new(&n.path)).is_some_and(|p| p != folder && within(&p, &folder))
        });
        if notes.is_empty() {
            return Err(NoFolder(asked.clone()).into());
        }
    }
    let by_day = from.is_some() || to.is_some();
    if by_day {
        notes.retain(|n| {
            n.said.is_some_and(|said| {
                from.is_none_or(|from| said >= from) && to.is_none_or(|to| said <= to)
            })
        });
    }
    let limit = ask.limit.unwrap_or(DEFAULT_LIMIT) as usize;
    let more = notes.len() > limit;
    notes.truncate(limit);
    Ok(Page {
        notes,
        more,
        by_day,
    })
}
