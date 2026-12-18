//! `brain memory add`: one memory file and its line in the folder's right index, written in one
//! step. The caller never picks or edits an index: the line goes to the `_index_*` file the
//! memory's type and topic route to, or to `MEMORY.md` when the caller says every session needs it.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain_note::holds_secret;
use brain_note::memory_trim::{LOAD_BYTES, LOAD_LINES};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_new, is_link, remove, replace_unchanged};
use jiff::Timestamp;

use crate::memory_trim;

const EVERY_SESSION: &str = "MEMORY.md";

pub struct Memory<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    /// The `memory` folder the memory goes in.
    pub folder: &'a Path,
    /// A word that says which of the folder's indexes, when its type has several.
    pub topic: Option<&'a str>,
    /// The line goes in `MEMORY.md`, which every session loads.
    pub every_session: bool,
    pub body: &'a str,
}

/// Writes the memory in its folder, adds its line to the index it routes to, and then trims when
/// the person has said yes to it. Says what it did.
pub fn add(dirs: &Dirs, memory: &Memory<'_>, now: Timestamp) -> anyhow::Result<String> {
    let Memory {
        kind,
        name,
        title,
        description,
        folder,
        topic,
        every_session,
        body,
    } = *memory;
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || name.eq_ignore_ascii_case("memory")
    {
        bail!(
            "the name `{name}` is not a file name: use letters, digits, `-` and `_`, from a letter or digit"
        );
    }
    let (title, description) = (title.trim(), description.trim());
    let topic = topic.map(str::trim);
    if topic.is_some_and(|t| t.is_empty() || !t.chars().all(char::is_alphanumeric)) {
        bail!("the topic is one word of letters and digits");
    }
    if title.is_empty() || title.contains(['\n', '\r', '[', ']']) {
        bail!("the title is one line, not empty, and has no square brackets");
    }
    if description.is_empty() || description.contains(['\n', '\r']) {
        bail!("the description is one line, and not empty");
    }
    if body.trim().is_empty() {
        bail!("the memory's words come on standard input, and there were none");
    }
    if is_link(folder) {
        bail!("{}: the folder is a link", folder.display());
    }
    let dir = fs::canonicalize(folder)
        .with_context(|| format!("{}: no such folder", folder.display()))?;
    if dir.file_name().is_none_or(|n| n != "memory") {
        bail!(
            "{}: not a memory folder: brain adds to a folder named `memory`",
            dir.display()
        );
    }
    let file = format!("{name}.md");
    // A JSON string is a YAML string: a description with `: ` or a leading `#` still reads back.
    let quoted = serde_json::to_string(description)?;
    let memory_file = format!(
        "---\nname: {name}\ndescription: {quoted}\nmetadata:\n  type: {kind}\n  modified: {now}\n---\n\n{}\n",
        body.trim_end()
    );
    if holds_secret(&memory_file) || holds_secret(title) {
        bail!("the memory looks like it holds a key or password, so it is not written");
    }

    let index = route(&dir, kind, topic, every_session)?;
    let index_name = index.file_name().unwrap_or_default().to_string_lossy();
    let day = now.to_zoned(jiff::tz::TimeZone::system()).date();
    let line = format!("- [{title}]({file}): {description} ({day})\n");
    {
        let _held = Lock::acquire(&memory_trim::lock(dirs))?;
        let old = fs::read_to_string(&index)
            .with_context(|| format!("{}: cannot be read", index.display()))?;
        // A last line with no newline gets one before the new line.
        let joint = usize::from(!old.is_empty() && !old.ends_with('\n'));
        if every_session
            && (old.lines().count() >= LOAD_LINES || old.len() + joint + line.len() > LOAD_BYTES)
        {
            bail!(
                "{index_name}: it is over what Claude Code loads, so no line goes there; add without --every-session"
            );
        }
        if let Some(covers) = covered(&dir, &index, name, description)? {
            bail!("{covers}: it covers this already; change that one, or give this another name");
        }
        create_new(
            &dir,
            Path::new(&file),
            memory_file.as_bytes(),
            Privacy::Normal,
        )?;
        let mut new = old.clone();
        if joint == 1 {
            new.push('\n');
        }
        new.push_str(&line);
        let added = replace_unchanged(
            &dir,
            Path::new(&*index_name),
            |now| now == Some(old.as_bytes()),
            new.as_bytes(),
            Privacy::Normal,
        );
        if let Err(e) = added {
            let undone = remove(&dir.join(&file));
            let why = format!("{index_name}: changed while it was read; nothing was added");
            return match undone {
                Ok(()) => Err(e).context(why),
                Err(u) => Err(e).context(format!("{why}; and {file} could not be removed: {u}")),
            };
        }
    }
    let mut said = format!("memory add: wrote {file} and added its line to {index_name}");
    match memory_trim::after_add(dirs) {
        Ok(Some(trimmed)) => {
            said.push('\n');
            said.push_str(&trimmed);
        }
        Ok(None) => {}
        // The memory and its line are in; a retry would be refused as covered.
        Err(e) => said.push_str(&format!("\nthe trim after it did not run: {e:#}")),
    }
    Ok(said)
}

/// The index a memory of `kind` and `topic` goes to. The folder's `_index_*` files are the
/// routing table: an index is for a type when its name says so (`_index_feedback_design` is for
/// feedback), and for a topic when the topic is in the rest of its name or its first line.
fn route(
    dir: &Path,
    kind: &str,
    topic: Option<&str>,
    every_session: bool,
) -> anyhow::Result<PathBuf> {
    let every = dir.join(EVERY_SESSION);
    if every_session {
        if is_link(&every) || !every.is_file() {
            bail!("{}: no such index", every.display());
        }
        return Ok(every);
    }
    let mut indexes = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("_index_"))
            .and_then(|n| n.strip_suffix(".md"))
        else {
            continue;
        };
        if is_link(&path) {
            continue;
        }
        indexes.push((stem.to_lowercase(), path));
    }
    indexes.sort();
    // Only the indexes of this type are read: one that cannot be read stops an add for its type.
    let mut of_kind = Vec::new();
    for (stem, path) in &indexes {
        if stem == kind || stem.starts_with(&format!("{kind}_")) {
            let text = fs::read_to_string(path).with_context(|| {
                format!(
                    "{}: an index that cannot be read; repair or remove it",
                    path.display()
                )
            })?;
            let first = text.lines().next().unwrap_or_default().to_lowercase();
            of_kind.push((stem.clone(), first, path.clone()));
        }
    }
    let topic = topic.map(str::to_lowercase);
    let fits: Vec<_> = of_kind
        .iter()
        .filter(|(stem, first, _)| {
            topic.as_deref().is_none_or(|t| {
                let rest = stem.strip_prefix(kind).unwrap_or(stem);
                rest.split('_').any(|w| w == t)
                    || first.split(|c: char| !c.is_alphanumeric()).any(|w| w == t)
            })
        })
        .collect();
    if let [(_, _, path)] = fits[..] {
        return Ok(path.clone());
    }
    let choices = |list: &[&(String, String, PathBuf)]| {
        list.iter()
            .map(|(_, first, path)| {
                format!(
                    "  {} ({})",
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    first.trim_start_matches('#').trim()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let all = indexes
        .iter()
        .map(|(_, path)| {
            format!(
                "  {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let of_kind: Vec<_> = of_kind.iter().collect();
    match (fits.len(), of_kind.len()) {
        (0, 0) => bail!(
            "no index in {} is for {kind}; the indexes are:\n{}\nor add with --every-session to put the line in MEMORY.md",
            dir.display(),
            all
        ),
        (0, _) => bail!(
            "no {kind} index fits that topic; they are:\n{}\npass --topic with a word from one of them",
            choices(&of_kind)
        ),
        _ => bail!(
            "more than one {kind} index fits; pass --topic with a word that picks one:\n{}",
            choices(&fits)
        ),
    }
}

/// The file in `dir` that covers a memory called `name` described as `description`: one of that
/// name, one saying the same, or a line in any of the folder's indexes already pointing at the name.
fn covered(
    dir: &Path,
    index: &Path,
    name: &str,
    description: &str,
) -> anyhow::Result<Option<String>> {
    let file = format!("{name}.md");
    let pointing = format!("({file})");
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let wanted = words(description);
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "md") || is_link(&path) {
            continue;
        }
        let there = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if there.eq_ignore_ascii_case(&file) {
            return Ok(Some(there));
        }
        let is_index = path == index || there == EVERY_SESSION || there.starts_with("_index_");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if is_index => {
                return Err(e).with_context(|| {
                    format!("{there}: an index that cannot be read; repair or remove it")
                });
            }
            Err(_) => continue,
        };
        if is_index {
            if text.contains(&pointing) {
                return Ok(Some(format!("a line of {there} pointing at {file}")));
            }
            continue;
        }
        if said(&text).is_some_and(|d| words(&d) == wanted) {
            return Ok(Some(there));
        }
    }
    Ok(None)
}

/// A memory's `description`, from the front of the file.
fn said(text: &str) -> Option<String> {
    let front = text.strip_prefix("---\n")?;
    front
        .lines()
        .take_while(|l| *l != "---")
        .find_map(|l| l.strip_prefix("description:"))
        .map(|d| d.trim())
        .map(|d| match serde_json::from_str::<String>(d) {
            Ok(unquoted) => unquoted,
            Err(_) => d.trim_matches(['"', '\'']).to_string(),
        })
}
