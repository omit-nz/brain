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
    // A whole second in UTC, with no fraction: `2026-12-20T09:30:05Z`.
    let stamp = Timestamp::from_second(now.as_second())?;
    let memory_file = format!(
        "---\nname: {name}\ndescription: {quoted}\nmetadata:\n  type: {kind}\n  modified: {stamp}\n---\n\n{}\n",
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
        let resume = match covered(&dir, &index, name, description, &memory_file)? {
            Standing::Covers(covers) => {
                bail!(
                    "{covers}: it covers this already; change that one, or give this another name"
                )
            }
            Standing::Resume => true,
            Standing::Clear => false,
        };
        let mut new = old.clone();
        if joint == 1 {
            new.push('\n');
        }
        new.push_str(&line);
        write_pair(&dir, &file, &memory_file, resume, &index_name, &old, &new)?;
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
    // Only the indexes of this type are read here for their first line; `covered` reads them all.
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

/// What stands in the way of a memory called `name` described as `description`: a line in one of
/// the folder's indexes already pointing at the name, a file of that name, or one saying the same.
/// A file of that name with the memory's own words and no line pointing at it is what a kill
/// between the two writes leaves; it is `Resume`, and the add finishes it.
enum Standing {
    Clear,
    Resume,
    Covers(String),
}

fn covered(
    dir: &Path,
    index: &Path,
    name: &str,
    description: &str,
    memory_file: &str,
) -> anyhow::Result<Standing> {
    let file = format!("{name}.md");
    let pointing = format!("({file})");
    let mut texts = Vec::new();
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
        // The `_` files are the indexes and what the trim moved lines into: a line may be in any.
        let is_index = path == index || there == EVERY_SESSION || there.starts_with('_');
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if is_index => {
                return Err(e).with_context(|| {
                    format!("{there}: an index that cannot be read; repair or remove it")
                });
            }
            Err(_) => continue,
        };
        if is_index && text.contains(&pointing) {
            return Ok(Standing::Covers(format!(
                "a line of {there} pointing at {file}"
            )));
        }
        if !is_index {
            texts.push((there, text));
        }
    }
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let wanted = words(description);
    let mut resume = false;
    for (there, text) in &texts {
        if *there == file && unstamped(text) == unstamped(memory_file) {
            resume = true;
        } else if there.eq_ignore_ascii_case(&file)
            || said(text).is_some_and(|d| words(&d) == wanted)
        {
            return Ok(Standing::Covers(there.clone()));
        }
    }
    Ok(if resume {
        Standing::Resume
    } else {
        Standing::Clear
    })
}

/// A memory without its `modified` stamp, which is the time of the try.
fn unstamped(text: &str) -> String {
    text.lines()
        .filter(|l| !l.starts_with("  modified: "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Writes the memory file, then the index with the new line in it. The index is replaced only if
/// it is still `old`; if it is not, or the replace fails, the file this call made is removed
/// again. `resumed` is true when the file is already there from an add that was cut short.
fn write_pair(
    dir: &Path,
    file: &str,
    memory_file: &str,
    resumed: bool,
    index_name: &str,
    old: &str,
    new: &str,
) -> anyhow::Result<()> {
    if !resumed {
        create_new(
            dir,
            Path::new(file),
            memory_file.as_bytes(),
            Privacy::Normal,
        )?;
    }
    let added = replace_unchanged(
        dir,
        Path::new(index_name),
        |now| now == Some(old.as_bytes()),
        new.as_bytes(),
        Privacy::Normal,
    );
    let Err(e) = added else {
        return Ok(());
    };
    let why = format!("{index_name}: not replaced, so nothing was added");
    // A file left by an earlier cut short add stays: the next try finishes it.
    if resumed {
        return Err(e).context(why);
    }
    match remove(&dir.join(file)) {
        Ok(()) => Err(e).context(why),
        Err(u) => Err(e).context(format!("{why}; and {file} could not be removed: {u}")),
    }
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

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy as Mode, write_atomic};

    use super::*;

    fn put(root: &Path, name: &str, text: &str) {
        write_atomic(root, Path::new(name), text.as_bytes(), Mode::Normal).unwrap();
    }

    /// A memory folder with an index.
    fn folder() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("memory");
        put(root.path(), "memory/MEMORY.md", "- [a](a.md): a\n");
        (root, dir)
    }

    #[test]
    fn an_index_changed_since_it_was_read_is_left_alone_and_the_new_file_goes() {
        let (_root, dir) = folder();
        // A session saved the index after brain read it.
        put(_root.path(), "memory/MEMORY.md", "- [b](b.md): b\n");
        let e = write_pair(
            &dir,
            "new.md",
            "words\n",
            false,
            "MEMORY.md",
            "- [a](a.md): a\n",
            "- [a](a.md): a\n- [new](new.md): n\n",
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("nothing was added"), "{e:#}");
        assert_eq!(
            fs::read_to_string(dir.join("MEMORY.md")).unwrap(),
            "- [b](b.md): b\n"
        );
        assert!(!dir.join("new.md").exists());
    }

    #[test]
    fn a_file_from_a_cut_short_add_stays_when_the_index_changed_again() {
        let (_root, dir) = folder();
        put(_root.path(), "memory/new.md", "words\n");
        put(_root.path(), "memory/MEMORY.md", "- [b](b.md): b\n");
        write_pair(
            &dir,
            "new.md",
            "words\n",
            true,
            "MEMORY.md",
            "- [a](a.md): a\n",
            "x",
        )
        .unwrap_err();
        assert_eq!(fs::read_to_string(dir.join("new.md")).unwrap(), "words\n");
    }
}
