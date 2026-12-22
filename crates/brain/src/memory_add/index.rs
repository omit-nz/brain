//! What a memory folder already holds: its indexes, the one a new line goes to, and whether
//! something there covers the memory.

use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, bail};
use brain_note::norm::fold;
use brain_note::{MAX_NOTE_BYTES, Split};
use brain_platform::fs::is_link;

use super::EVERY_SESSION;

/// An index of a memory folder, as read.
pub(super) struct Index {
    pub(super) name: String,
    pub(super) text: String,
}

/// The folder's `MEMORY.md` and its `_` files, which are the indexes and what the trim moved
/// lines into. One that is a link or cannot be read stops the add: a line pointing at the name
/// could be in it.
pub(super) fn read_indexes(dir: &Path) -> anyhow::Result<Vec<Index>> {
    let mut out = Vec::new();
    for name in markdown_in(dir)? {
        if !is_index(&name) {
            continue;
        }
        let path = dir.join(&name);
        if is_link(&path) {
            bail!("{name}: the index is a link, which brain does not follow; put the file there");
        }
        let text = read(&path).with_context(|| {
            format!("{name}: an index that cannot be read; repair or remove it")
        })?;
        out.push(Index { name, text });
    }
    Ok(out)
}

/// The words of a plain file, and no link, no larger than the import takes. Reading a pipe would
/// wait for good.
pub(super) fn read(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_NOTE_BYTES {
        let why = format!("not a plain file of at most {} MiB", MAX_NOTE_BYTES >> 20);
        return Err(io::Error::other(why));
    }
    fs::read_to_string(path)
}

/// The names of the Markdown files in `dir` that are not hidden, in order. An index of a name that
/// is not UTF-8 stops the add, as one that cannot be read does; a memory of one never has the new
/// memory's name.
fn markdown_in(dir: &Path) -> anyhow::Result<Vec<String>> {
    let reading = || format!("reading {}", dir.display());
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).with_context(reading)? {
        let name = entry.with_context(reading)?.file_name();
        let shown = name.to_string_lossy();
        if stem(&shown).is_none() || shown.starts_with('.') {
            continue;
        }
        match name.to_str() {
            Some(name) => out.push(name.to_string()),
            None if is_index(&shown) => bail!("{shown}: the index's name is not UTF-8; rename it"),
            None => {}
        }
    }
    out.sort();
    Ok(out)
}

/// `name` without its `.md`, in any case.
fn stem(name: &str) -> Option<&str> {
    let (stem, end) = name.split_at_checked(name.len().checked_sub(3)?)?;
    end.eq_ignore_ascii_case(".md").then_some(stem)
}

/// In any case, since a file system that folds case takes `memory.md` for `MEMORY.md`.
fn is_index(name: &str) -> bool {
    name.eq_ignore_ascii_case(EVERY_SESSION) || name.starts_with('_')
}

/// The index every session loads.
pub(super) fn every_session_index<'a>(
    dir: &Path,
    indexes: &'a [Index],
) -> anyhow::Result<&'a Index> {
    let every = dir.join(EVERY_SESSION);
    let named = |same: fn(&str) -> bool| indexes.iter().find(|i| same(&i.name));
    named(|n| n == EVERY_SESSION)
        // Under another case only where the file system folds it, or no session would load it.
        .or_else(|| named(|n| n.eq_ignore_ascii_case(EVERY_SESSION)).filter(|_| every.is_file()))
        .with_context(|| format!("{}: no such index", every.display()))
}

/// The index a memory of `kind` and `topic` goes to. The folder's `_index_*` files are the
/// routing table: an index is for a type when its name says so (`_index_feedback_design` is for
/// feedback), and for a topic when the topic is in the rest of its name or its first line. With
/// no topic, the type's general index (`_index_feedback`) goes before the others.
pub(super) fn route<'a>(
    dir: &Path,
    indexes: &'a [Index],
    kind: &str,
    topic: Option<&str>,
) -> anyhow::Result<&'a Index> {
    /// An index of the type, by the rest of its name, folded, and its first line.
    struct Fit<'a> {
        rest: String,
        first: &'a str,
        index: &'a Index,
    }
    let routing: Vec<(String, &Index)> = indexes
        .iter()
        .filter_map(|i| Some((fold(stem(&i.name)?).strip_prefix("_index_")?.to_string(), i)))
        .collect();
    let of_kind: Vec<Fit<'_>> = routing
        .iter()
        .filter_map(|(stem, index)| {
            let rest = stem.strip_prefix(kind)?;
            (rest.is_empty() || rest.starts_with(['_', '-'])).then(|| Fit {
                rest: rest.to_string(),
                first: index.text.lines().next().unwrap_or_default(),
                index,
            })
        })
        .collect();
    let fits: Vec<&Fit<'_>> = of_kind
        .iter()
        .filter(|fit| {
            topic.is_none_or(|t| {
                [&fit.rest, &fold(fit.first)]
                    .iter()
                    .any(|s| s.split(|c: char| !c.is_alphanumeric()).any(|w| w == t))
            })
        })
        .collect();
    let mut generals = of_kind.iter().filter(|fit| fit.rest.is_empty());
    let general = generals.next().filter(|_| generals.next().is_none());
    match (&fits[..], general) {
        ([fit], _) => return Ok(fit.index),
        (_, Some(fit)) if topic.is_none() => return Ok(fit.index),
        _ => {}
    }
    let choices = |list: &[&Fit<'_>]| {
        let mut out = String::new();
        for fit in list {
            let mark = |c: char| c.is_whitespace() || matches!(c, '\u{feff}' | '#');
            let first = fit.first.trim_start_matches(mark).trim_end();
            out.push_str(&format!("\n  {}", fit.index.name));
            if !first.is_empty() {
                out.push_str(&format!(" ({first})"));
            }
        }
        // No topic need pick the general one.
        if let Some(fit) = general {
            out.push_str(&format!("\nor leave --topic out for {}", fit.index.name));
        }
        out
    };
    match (fits.len(), of_kind.len()) {
        (0, 0) => {
            let names: String = routing
                .iter()
                .map(|(_, i)| format!("\n  {}", i.name))
                .collect();
            let there = if names.is_empty() {
                "it has no `_index_` file".to_string()
            } else {
                format!("the indexes are:{names}")
            };
            bail!(
                "no index in {} is for {kind}; {there}\nor add with --every-session to put the line in MEMORY.md",
                dir.display()
            )
        }
        (0, _) => bail!(
            "no {kind} index fits that topic; pass --topic with a word from one of them:{}",
            choices(&of_kind.iter().collect::<Vec<_>>())
        ),
        _ => bail!(
            "more than one {kind} index fits; pass --topic with a word that picks one:{}",
            choices(&fits)
        ),
    }
}

/// What stands in the way of a memory in `file` described as `description`: a link in one of the
/// folder's indexes already pointing at the file, anything of that name, or a file saying the same.
/// A file of that name with the memory's own words and no line pointing at it is what a kill
/// between the two writes leaves; it is `Resume`, and the add finishes it.
pub(super) enum Standing {
    Clear,
    Resume,
    Covers(String),
}

pub(super) fn covered(
    dir: &Path,
    indexes: &[Index],
    file: &str,
    description: &str,
    memory_file: &str,
) -> anyhow::Result<Standing> {
    if let Some(index) = indexes.iter().find(|i| links_to(&i.text, file)) {
        return Ok(Standing::Covers(format!(
            "a line of {} pointing at {file}",
            index.name
        )));
    }
    let mut resume = false;
    for there in markdown_in(dir)? {
        if is_index(&there) {
            continue;
        }
        let path = dir.join(&there);
        // The name is taken whatever has it: a folder, a link, or a file brain cannot read.
        let text = read(&path).ok();
        match text {
            Some(text)
                if there == file
                    && unstamped(&text).is_some_and(|t| Some(t) == unstamped(memory_file)) =>
            {
                resume = true;
            }
            _ if there.eq_ignore_ascii_case(file) => return Ok(Standing::Covers(there)),
            Some(text) if said(&text).is_some_and(|d| says_the_same(&d, description)) => {
                return Ok(Standing::Covers(there));
            }
            _ => {}
        }
    }
    Ok(if resume {
        Standing::Resume
    } else {
        Standing::Clear
    })
}

/// Whether a Markdown link in `text` leads to `file`, in any case, since a file system may fold
/// it. A name only written in brackets is no link.
fn links_to(text: &str, file: &str) -> bool {
    text.split("](").skip(1).any(|rest| {
        let rest = rest.trim_start_matches([' ', '\t', '<']);
        let end = rest.find([')', '>', '#', '?', ' ', '\t', '\n', '\r']);
        let target = &rest[..end.unwrap_or(rest.len())];
        let target = target.strip_prefix("./").unwrap_or(target);
        target.eq_ignore_ascii_case(file)
    })
}

/// Whether two descriptions are the same words, case and marks aside. Two with no words are the
/// same only as written.
fn says_the_same(a: &str, b: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        fold(text)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let wanted = words(b);
    words(a) == wanted && (!wanted.is_empty() || a.trim() == b.trim())
}

/// A memory brain wrote, without its `modified` stamp, which is the time of the try: its front
/// before and after that line, and its body. `None` for a file with no such line.
fn unstamped(text: &str) -> Option<(&str, &str, &str)> {
    let (front, body) = text.split_once("\n---\n")?;
    let (before, stamp) = front.split_once("\n  modified: ")?;
    let after = stamp.split_once('\n').map_or("", |(_, after)| after);
    Some((before, after, body))
}

/// A memory's `description`, as the import reads it.
fn said(text: &str) -> Option<String> {
    Split::parse(text).fm.ok()??.words("description")
}
