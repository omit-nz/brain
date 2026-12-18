//! Notes listed by date or folder, as `brain notes` and the `list_notes` tool both give them.

use std::path::Path;

use anyhow::Context;
use brain_index::{Index, Listed};
use brain_note::norm::{normalise, within};
use brain_note::{Split, Vault, kept_from_ai};
use jiff::ToSpan;
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const NONE: &str = "No note brain indexes matches.";

const DEFAULT_LIMIT: u32 = 20;

#[derive(clap::Args, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    /// The first day to list, as 2026-12-01.
    #[arg(long)]
    pub from: Option<String>,
    /// The last day to list, as 2026-12-31.
    #[arg(long)]
    pub to: Option<String>,
    /// One month, as 2026-12, in place of from and to.
    #[arg(long)]
    pub month: Option<String>,
    /// Only notes under this folder of their notes.
    #[arg(long)]
    pub folder: Option<String>,
    /// How many to name: 20 unless given; the tool names at most 100.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
}

pub struct Page {
    pub notes: Vec<Listed>,
    /// How many match beyond those named.
    pub more: usize,
}

pub fn more_line(more: usize) -> Option<String> {
    (more > 0).then(|| format!("{more} more not listed: narrow the dates or folder, or raise the limit (the tool names at most 100)."))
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

/// Whether the file at `path` may be named to an AI. One that cannot be read cannot be judged,
/// so it is left out, as is one gone since the index.
fn may_be_named(vault: &Vault, path: &str) -> bool {
    vault
        .read(Path::new(path))
        .is_ok_and(|text| !kept_from_ai(&Split::parse(&text)))
}

/// The indexed notes `ask` matches, newest first. The file of every match is read, to hold back
/// those tagged `no-ai` from the list, from `more` and from what makes a folder exist.
pub fn list(index: &Index, vault: &Vault, today: Date, ask: &Ask) -> anyhow::Result<Page> {
    let (from, to) = days(ask)?;
    let mut all = index.listed(today)?;
    let named = |n: &Listed| may_be_named(vault, &n.path);
    if let Some(asked) = &ask.folder {
        // A rooted folder is no folder of the vault, and `/` would read as all of it.
        let folder = Some(Path::new(asked))
            .filter(|p| !p.has_root())
            .and_then(normalise);
        all.retain(|n| {
            folder.as_deref().is_some_and(|f| {
                normalise(Path::new(&n.path)).is_some_and(|p| p != f && within(&p, f))
            })
        });
        anyhow::ensure!(
            all.iter().any(named),
            "no folder {asked} holds a note brain can list"
        );
    }
    if from.is_some() || to.is_some() {
        all.retain(|n| {
            n.said.is_some_and(|said| {
                from.is_none_or(|from| said >= from) && to.is_none_or(|to| said <= to)
            })
        });
    }
    all.retain(named);
    let more = all
        .len()
        .saturating_sub(ask.limit.unwrap_or(DEFAULT_LIMIT) as usize);
    all.truncate(all.len() - more);
    Ok(Page { notes: all, more })
}
