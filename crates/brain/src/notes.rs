//! Notes listed by date or folder, as `brain notes` and the `list_notes` tool both give them.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use anyhow::Context;
use brain_index::{Index, Listed};
use brain_note::norm::{normalise, within};
use brain_note::{Skip, Split, Vault, kept_from_ai};
use brain_platform::fs::on_disk;
use jiff::ToSpan;
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::open::gone;

/// Said at the command line when more notes match than were named.
pub const MORE: &str = "More not listed: narrow the dates or folder, or raise the limit.";
/// Said by the tool when a higher limit would name them.
pub const MORE_BY_THE_TOOL: &str =
    "More not listed: narrow the dates or folder, or raise the limit (the tool names at most 100).";
/// Said in its place when the tool can name no more, whatever the limit.
pub const MORE_THAN_THE_TOOL_NAMES: &str = "More not listed: narrow the dates or folder. The tool \
     names no more than this at once; `brain notes --limit` at the command line lists more.";

const NONE: &str = "No note brain indexes matches.";

const BY_DAY: &str =
    "Notes that state no day, or only a day still to come, are not in a list by date.";

/// What stands in a mark for the name of a note that may be tagged `no-ai`.
const UNTOLD: &str = "a note that could not be checked";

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

/// A folder asked for that holds nothing to list, whatever the reason.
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
    /// Whether another note that could be named was left out.
    pub more: bool,
    /// Matches looked at whose files are not on this computer or could not be read.
    pub unchecked: usize,
    /// Whether days were asked for, which leaves out every note that has none.
    pub by_day: bool,
}

impl Page {
    /// The lines after the notes, with `more` when some are left out. It has no number: counting
    /// what is left would mean reading it, and counting it unread would count the notes tagged
    /// `no-ai`. The line on days is the same whatever was left out, for the same reason.
    pub fn after(&self, more: Option<&str>) -> Vec<String> {
        let none = (self.notes.is_empty() && self.unchecked == 0).then(|| NONE.to_owned());
        let more = more.map(str::to_owned);
        let unchecked = match self.unchecked {
            0 => None,
            1 => Some(
                "1 not checked: its file is not on this computer or could not be read, so it is \
                 left out."
                    .to_owned(),
            ),
            n => Some(format!(
                "{n} not checked: their files are not on this computer or could not be read, so \
                 they are left out."
            )),
        };
        let by_day = self.by_day.then(|| BY_DAY.to_owned());
        [none, more, unchecked, by_day]
            .into_iter()
            .flatten()
            .collect()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Named,
    /// Its file reads and is tagged `no-ai`.
    Tagged,
    /// A link, or gone or changed since the index, so the row says nothing of the file.
    Stale,
    /// Its file is not on this computer or could not be read, so whether it is tagged is not known.
    Unchecked,
}

impl Seen {
    /// Whether the list leaves the note out and says nothing of it.
    fn held(self) -> bool {
        matches!(self, Seen::Tagged | Seen::Stale)
    }
}

/// Whether a note may be named to an AI. A file that is not on disk is not opened, since opening
/// it would fetch it. One that is there and cannot be read cannot be judged, so it is left out and
/// said to be; `gone` tells it from one that is not there any more. Text that is not the `indexed`
/// one says nothing of the row, whose title may be a tagged note's, so that is held too.
fn seen(
    on_disk: impl FnOnce() -> bool,
    read: impl FnOnce() -> Result<String, Skip>,
    gone: impl FnOnce() -> bool,
    indexed: impl FnOnce(&str) -> bool,
) -> Seen {
    if !on_disk() {
        return Seen::Unchecked;
    }
    match read() {
        Ok(text) if kept_from_ai(&Split::parse(&text)) => Seen::Tagged,
        Ok(text) if !indexed(&text) => Seen::Stale,
        Ok(_) => Seen::Named,
        Err(Skip::Link) => Seen::Stale,
        Err(_) if gone() => Seen::Stale,
        Err(_) => Seen::Unchecked,
    }
}

/// `on_disk`, or in a debug build no for the file a test names as evicted, which no test can
/// make one on macOS. A path through a link is not followed to see: the read refuses it unopened.
fn here(vault: &Vault, path: &Path) -> bool {
    let Ok(path) = vault.unlinked(path) else {
        return true;
    };
    let faked = cfg!(debug_assertions)
        && std::env::var_os("BRAIN_TEST_EVICTED")
            .is_some_and(|name| !name.is_empty() && path.ends_with(name));
    !faked && on_disk(&path)
}

/// The first `limit` of `rows` that may be named, whether one more may, and how many on the way
/// could not be checked. Nothing past that one more is judged.
fn pick<T>(rows: Vec<T>, limit: usize, mut judge: impl FnMut(&T) -> Seen) -> (Vec<T>, bool, usize) {
    let mut named = Vec::new();
    let mut unchecked = 0;
    for row in rows {
        match judge(&row) {
            Seen::Named if named.len() == limit => return (named, true, unchecked),
            Seen::Named => named.push(row),
            Seen::Unchecked => unchecked += 1,
            Seen::Tagged | Seen::Stale => {}
        }
    }
    (named, false, unchecked)
}

/// What `pick` gives of the `rows` that are of the days asked for, or `None` when no row at all may
/// be named or checked. The rows of other days are judged only when those asked for do not tell,
/// and no row twice.
fn pick_asked<T>(
    rows: Vec<T>,
    asked: impl Fn(&T) -> bool,
    limit: usize,
    mut judge: impl FnMut(&T) -> Seen,
) -> Option<(Vec<T>, bool, usize)> {
    let (rows, others): (Vec<T>, Vec<T>) = rows.into_iter().partition(asked);
    let picked = pick(rows, limit, &mut judge);
    let tells = !picked.0.is_empty() || picked.2 > 0;
    (tells || others.iter().any(|row| !judge(row).held())).then_some(picked)
}

/// The indexed notes `ask` matches, newest first. Only the files of the notes named are read,
/// with those passed over on the way, the one that shows there are more and those that overtake
/// one named.
pub fn list(index: &Index, vault: &Vault, today: Date, ask: &Ask) -> anyhow::Result<Page> {
    let (from, to) = days(ask)?;
    let every = index.listed(today)?;
    let mut all: Vec<&Listed> = every.iter().collect();
    let judge = |n: &Listed| {
        let path = Path::new(&n.path);
        seen(
            || here(vault, path),
            || vault.read(path),
            || gone(vault, path),
            |text| n.is_of(text),
        )
    };
    if let Some(asked) = &ask.folder {
        // No name, or a rooted one, is no folder of the vault, and both would read as all of it.
        // Judged with the separators `normalise` reads, and before it, since it looks a rooted
        // path up on this computer.
        let flat = asked.replace('\\', "/");
        let folder = Some(Path::new(&flat))
            .filter(|p| !flat.is_empty() && !p.has_root())
            .and_then(normalise);
        all.retain(|n| {
            folder.as_deref().is_some_and(|f| {
                normalise(Path::new(&n.path)).is_some_and(|p| p != f && within(&p, f))
            })
        });
    }
    let by_day = from.is_some() || to.is_some();
    let asked = |n: &Listed| {
        !by_day
            || n.said.is_some_and(|said| {
                from.is_none_or(|from| said >= from) && to.is_none_or(|to| said <= to)
            })
    };
    let limit = ask.limit.unwrap_or(DEFAULT_LIMIT) as usize;
    let (named, more, unchecked) = match &ask.folder {
        Some(folder) => pick_asked(all, |n| asked(n), limit, |n| judge(n))
            .ok_or_else(|| NoFolder(folder.clone()))?,
        None => {
            all.retain(|n| asked(n));
            pick(all, limit, |n| judge(n))
        }
    };
    let mut notes: Vec<Listed> = named.into_iter().cloned().collect();
    // A mark names the note that overtakes, so one tagged `no-ai` leaves none, and one whose tag
    // cannot be told is marked without its name.
    let at: HashMap<&str, &Listed> = every.iter().map(|n| (n.path.as_str(), n)).collect();
    for note in &mut notes {
        note.overtaken_by =
            note.overtaken_by
                .take()
                .and_then(|by| match judge(at.get(by.as_str())?) {
                    Seen::Named => Some(by),
                    Seen::Tagged => None,
                    Seen::Stale | Seen::Unchecked => Some(UNTOLD.to_owned()),
                });
    }
    Ok(Page {
        notes,
        more,
        unchecked,
        by_day,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_on_disk_is_never_read() {
        let read = || panic!("an evicted file was opened");
        let seen = seen(|| false, read, || false, |_| true);
        assert_eq!(seen, Seen::Unchecked);
    }

    #[test]
    fn a_file_that_is_there_and_cannot_be_read_is_unchecked() {
        let locked = || Err(Skip::Unreadable("locked".into()));
        let judged = |gone| seen(|| true, locked, || gone, |_| true);
        assert_eq!(judged(false), Seen::Unchecked);
        assert_eq!(judged(true), Seen::Stale);
        assert_eq!(
            seen(|| true, || Err(Skip::Link), || false, |_| true),
            Seen::Stale,
            "a link"
        );
    }

    #[test]
    fn only_the_rows_named_and_one_more_that_could_be_are_judged() {
        use Seen::{Named, Tagged, Unchecked};
        let rows = [Tagged, Named, Unchecked, Named, Tagged, Named, Named];
        let mut judged = 0;
        let (named, more, unchecked) = pick(rows.to_vec(), 2, |row| {
            judged += 1;
            *row
        });
        assert_eq!((named.len(), more, unchecked, judged), (2, true, 1, 6));
    }

    #[test]
    fn a_folder_is_judged_past_the_days_asked_only_when_they_do_not_tell() {
        use Seen::{Named, Tagged, Unchecked};
        // Each row's day is asked for or not, then how it is judged.
        let judged = |rows: &[(bool, Seen)]| {
            let mut judged = 0;
            let picked = pick_asked(
                rows.to_vec(),
                |row| row.0,
                5,
                |row| {
                    judged += 1;
                    row.1
                },
            );
            (picked.map(|(named, ..)| named.len()), judged)
        };
        let told = [
            (false, Named),
            (true, Named),
            (true, Tagged),
            (false, Named),
        ];
        assert_eq!(judged(&told), (Some(1), 2));
        assert_eq!(judged(&[(true, Unchecked), (false, Named)]), (Some(0), 1));
        let past = [
            (true, Tagged),
            (false, Tagged),
            (false, Named),
            (false, Named),
        ];
        assert_eq!(judged(&past), (Some(0), 3));
        assert_eq!(judged(&[(true, Tagged), (false, Tagged)]), (None, 2));
        assert_eq!(judged(&[]), (None, 0));
    }

    #[test]
    fn rows_left_that_cannot_be_named_are_not_more() {
        use Seen::{Named, Tagged, Unchecked};
        let (named, more, unchecked) = pick(vec![Named, Tagged, Unchecked], 1, |row| *row);
        assert_eq!((named.len(), more, unchecked), (1, false, 1));
    }
}
