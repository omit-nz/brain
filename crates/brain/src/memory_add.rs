//! `brain memory add`: one memory file and its line in the memory folder's index, written in one
//! step, so an agent does not hand-write either and put the line in the wrong index.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, bail};
use brain_note::holds_secret;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_new, is_link, remove, replace_unchanged};
use jiff::Timestamp;

use crate::memory_trim;

pub struct Memory<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    /// The index to add a line to: a markdown file in the `memory` folder the memory goes in.
    pub index: &'a Path,
    pub body: &'a str,
}

/// Writes the memory beside `index`, adds its line there, and then trims when the person has said
/// yes to it. Says what it did.
pub fn add(dirs: &Dirs, memory: &Memory<'_>, now: Timestamp) -> anyhow::Result<String> {
    let Memory {
        kind,
        name,
        description,
        index,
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
    let description = description.trim();
    if description.is_empty() || description.contains(['\n', '\r']) {
        bail!("the description is one line, and not empty");
    }
    if body.trim().is_empty() {
        bail!("the memory's words come on standard input, and there were none");
    }
    if is_link(index) {
        bail!("{}: the index is a link", index.display());
    }
    let index = fs::canonicalize(index)
        .with_context(|| format!("{}: no such index; add to one that exists", index.display()))?;
    let dir = index.parent().context("the index has no folder")?;
    if dir.file_name().is_none_or(|n| n != "memory") || index.extension().is_none_or(|e| e != "md")
    {
        bail!(
            "{}: not an index brain adds to: it is a markdown file in a folder named `memory`",
            index.display()
        );
    }
    let file = format!("{name}.md");
    let index_name = index.file_name().unwrap_or_default().to_string_lossy();
    if *index_name == file {
        bail!("`{name}` is the index's own name");
    }
    let memory_file = format!(
        "---\nname: {name}\ndescription: {description}\nmetadata:\n  type: {kind}\n  modified: {now}\n---\n\n{}\n",
        body.trim_end()
    );
    if holds_secret(&memory_file) {
        bail!("the memory looks like it holds a key or password, so it is not written");
    }

    let line = format!("- [{name}]({file}) : {description}\n");
    {
        let _held = Lock::acquire(&memory_trim::lock(dirs))?;
        let old = fs::read_to_string(&index)
            .with_context(|| format!("{}: cannot be read", index.display()))?;
        if let Some(covers) = covered(dir, &index, name, description, &old)? {
            bail!("{covers}: it covers this already; change that one, or give this another name");
        }
        create_new(
            dir,
            Path::new(&file),
            memory_file.as_bytes(),
            Privacy::Normal,
        )?;
        let mut new = old.clone();
        if !new.is_empty() && !new.ends_with('\n') {
            new.push('\n');
        }
        new.push_str(&line);
        let added = replace_unchanged(
            dir,
            Path::new(&*index_name),
            |now| now == Some(old.as_bytes()),
            new.as_bytes(),
            Privacy::Normal,
        );
        if let Err(e) = added {
            remove(&dir.join(&file))?;
            return Err(e).with_context(|| {
                format!(
                    "{}: changed while it was read; nothing was written",
                    index.display()
                )
            });
        }
    }
    let mut said = format!(
        "memory add: wrote {file} and added its line to {}",
        index.display()
    );
    if let Some(trimmed) = memory_trim::after_add(dirs)? {
        said.push('\n');
        said.push_str(&trimmed);
    }
    Ok(said)
}

/// The file in `dir` that covers a memory called `name` described as `description`: one of that
/// name, one saying the same, or a line in the index already pointing at the name.
fn covered(
    dir: &Path,
    index: &Path,
    name: &str,
    description: &str,
    old: &str,
) -> anyhow::Result<Option<String>> {
    let file = format!("{name}.md");
    if old.contains(&format!("({file})")) {
        return Ok(Some(format!("a line of the index pointing at {file}")));
    }
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let wanted = words(description);
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path == index || path.extension().is_none_or(|e| e != "md") || is_link(&path) {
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
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::InvalidData || e.kind() == ErrorKind::NotFound => {
                continue;
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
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
        .map(|d| d.trim().trim_matches(['"', '\'']).to_string())
}
