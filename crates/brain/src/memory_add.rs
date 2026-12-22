//! `brain memory add`: one memory file and its line in the folder's right index, written in one
//! step. The caller never picks or edits an index: the line goes to the `_index_*` file the
//! memory's type and topic route to, or to `MEMORY.md` when the caller says every session needs it.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_note::memory_trim::{LOAD_BYTES, LOAD_LINES, append, eol_of, leaves_comment_open};
use brain_note::norm::fold;
use brain_note::{MAX_NOTE_BYTES, Skip, holds_secret};
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Lock, Privacy, create_dir_private, create_new, is_link, remove, replace_unchanged, wait_at_gate,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::import::left_out_by;
use crate::memory_trim;
use crate::sessions::left_out;

mod index;

use index::{Index, Standing, covered, every_session_index, read, read_indexes, route};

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
}

/// Writes the memory in its folder, adds its line to the index it routes to, and then trims that
/// project's `MEMORY.md` when the line went there and the person has said yes to it. Says what it
/// did. `words` gives what the memory says, and is asked only once all the rest is right.
pub fn add(
    dirs: &Dirs,
    memory: &Memory<'_>,
    words: impl FnOnce() -> anyhow::Result<String>,
    clock: &dyn Clock,
) -> anyhow::Result<String> {
    let Memory {
        kind,
        name,
        title,
        description,
        folder,
        topic,
        every_session,
    } = *memory;
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!(
            "the name `{name}` is not a file name: use letters, digits, `-` and `_`, from a letter or digit"
        );
    }
    if name.eq_ignore_ascii_case("memory") {
        bail!("the name `{name}` is the index's own; give the memory another");
    }
    if is_device(name) {
        bail!("the name `{name}` is one Windows keeps for a device; give the memory another");
    }
    // As a space, a tab reads back the same whatever unescapes the file.
    let one_line = |text: &str| text.trim().replace('\t', " ");
    let (title, description) = (&one_line(title), &one_line(description));
    let topic = topic.map(|t| fold(t.trim()));
    if topic
        .as_ref()
        .is_some_and(|t| t.is_empty() || !t.chars().all(char::is_alphanumeric))
    {
        bail!("the topic is one word of letters and digits");
    }
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    // A backslash at the end would take the bracket that closes the link's text.
    if title.is_empty()
        || title.contains(['[', ']'])
        || title.contains(breaks)
        || title.ends_with('\\')
    {
        bail!(
            "the title is one line, not empty, has no square brackets or control characters, and does not end in a backslash"
        );
    }
    if description.is_empty() || description.contains(breaks) {
        bail!("the description is one line, not empty, and has no control characters");
    }
    // The trim would take every line after it in the index for a part of the comment.
    if leaves_comment_open(title) || leaves_comment_open(description) {
        bail!("the title or the description opens a comment with `<!--` and does not close it");
    }
    let file = format!("{name}.md");
    // A whole second in UTC, with no fraction: `2026-12-20T09:30:05Z`.
    let stamp = Timestamp::from_second(clock.now().as_second())?;
    // The day the import and the trim read out of the stamp.
    let day = stamp.to_zoned(TimeZone::UTC).date();
    let line = format!("- [{title}]({file}): {description} ({day})");
    let no_key = |texts: &[&str]| {
        ensure!(
            !texts.iter().any(|t| holds_secret(t)),
            "the memory looks like it holds a key or password, so it is not written"
        );
        Ok(())
    };
    // As given, since the file holds the description escaped, which can hide a quoted key.
    no_key(&[title, description])?;
    ensure!(
        !holds_secret(&line),
        "the index line made of the title and the description reads as if it held a key or password, so nothing is written; reword the title or the description"
    );
    memory_folder(dirs, folder)?;
    let body = words()?;
    if body.trim().is_empty() {
        bail!("the memory's words come on standard input, and there were none");
    }
    // A JSON string is a YAML string: a name such as `2026` stays one, and a description with
    // `: ` or a leading `#` still reads back.
    let quoted_name = serde_json::to_string(name)?;
    let quoted = serde_json::to_string(description)?;
    // The trim takes a line with no day for newer than this one, and would move this one first.
    let pinned = if every_session {
        "  pinned: true\n"
    } else {
        ""
    };
    let memory_file = format!(
        "---\nname: {quoted_name}\ndescription: {quoted}\nmetadata:\n  type: {kind}\n{pinned}  modified: {stamp}\n---\n\n{}\n",
        body.trim_end()
    );
    // The import skips a memory over this.
    ensure!(
        memory_file.len() as u64 <= MAX_NOTE_BYTES,
        "a memory is at most {} MiB, with the lines brain puts before it",
        MAX_NOTE_BYTES >> 20
    );
    no_key(&[&memory_file])?;

    create_dir_private(&dirs.data)?;
    // Held until the trim at the end is done, or an add in between would find the index too long.
    let held = Lock::acquire(&memory_trim::lock(dirs))?;
    wait_at_gate("BRAIN_TEST_ADD_LOCK_GATE");
    // Again, since the wait for the words and the lock can be long.
    let dir = memory_folder(dirs, folder)?;
    let indexes = read_indexes(&dir)?;
    let Index {
        name: index_name,
        text: old,
    } = if every_session {
        every_session_index(&dir, &indexes)?
    } else {
        route(&dir, &indexes, kind, topic.as_deref())?
    };
    let mut new = old.clone();
    append(&mut new, &line, eol_of(old));
    if every_session && (old.lines().count() >= LOAD_LINES || new.len() > LOAD_BYTES) {
        bail!(
            "{index_name}: it is over what Claude Code loads, so no line goes there; add without --every-session"
        );
    }
    // Past this no add would read the index, and every one in the folder would stop at it.
    ensure!(
        new.len() as u64 <= MAX_NOTE_BYTES,
        "{index_name}: the line would take it over {} MiB, past which brain reads no index; shorten it first",
        MAX_NOTE_BYTES >> 20
    );
    let resume = match covered(&dir, &indexes, &file, description, &memory_file)? {
        Standing::Covers(covers) => {
            bail!("{covers}: it covers this already; change that one, or give this another name")
        }
        Standing::Resume => true,
        Standing::Clear => false,
    };
    write_pair(&dir, &file, &memory_file, resume, index_name, old, &new)?;
    let mut said = if resume {
        format!(
            "memory add: {file} was there from an add cut short; added its line to {index_name}"
        )
    } else {
        format!("memory add: wrote {file} and added its line to {index_name}")
    };
    if !every_session {
        return Ok(said);
    }
    wait_at_gate("BRAIN_TEST_ADD_WRITTEN_GATE");
    match memory_trim::after_add(dirs, &dir, &held) {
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

/// Whether Windows keeps `name` for a device, in any case and whatever its extension. Refused on
/// every system, since a memory folder may be synced to one.
fn is_device(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let port = name.strip_prefix("com").or(name.strip_prefix("lpt"));
    matches!(&*name, "con" | "prn" | "aux" | "nul")
        || port.is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
}

/// The real path of `folder`, once it is a memory folder brain may write in: no link, named
/// `memory`, and in a project that is no link and that the person did not leave out.
fn memory_folder(dirs: &Dirs, folder: &Path) -> anyhow::Result<PathBuf> {
    // After a link, `..` leads up from where the link goes, past every check of the path as given.
    ensure!(
        !folder.components().any(|c| c == Component::ParentDir),
        "{}: the folder has `..` in its path; give the path without it",
        folder.display()
    );
    // Its parts put together again, since a path that ends in `/` or `/.` leads through a link.
    let given: PathBuf = std::path::absolute(folder)
        .with_context(|| format!("{}: no such folder", folder.display()))?
        .components()
        .collect();
    if is_link(&given) {
        bail!("{}: the folder is a link", folder.display());
    }
    let dir = fs::canonicalize(&given)
        .with_context(|| format!("{}: no such folder", folder.display()))?;
    if !is_memory_path(&dir) || !dir.is_dir() {
        bail!(
            "{}: not a memory folder: brain adds to a folder named `memory` in a project's folder",
            dir.display()
        );
    }
    // By the name it was given under and, where that is a link, the one it leads to.
    let project = |path: &Path| {
        let name = path.parent().and_then(Path::file_name).unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let projects = dir.ancestors().nth(2).unwrap_or(&dir);
    let skips = left_out(dirs)?;
    if let Some(skip) = left_out_by(projects, &project(&given), &dir, &skips) {
        bail!(
            "{}: {}; brain adds no memory there",
            project(&given),
            Skip::LeftOut(skip.clone()).describe()
        );
    }
    if given.parent().is_some_and(is_link) {
        bail!("{}: the project's folder is a link", folder.display());
    }
    Ok(dir)
}

/// Whether `dir` is named `memory` and is in a folder with a name, as a project's is.
fn is_memory_path(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n == "memory")
        && dir.parent().is_some_and(|p| p.file_name().is_some())
}

/// Writes the memory file, then the index with the new line in it. The index is replaced only if
/// it is still `old`; if it is not, or the replace fails, the file this call made is removed
/// again, unless something changed it since. `resumed` is true when the file is already there from an add that was cut short.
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
    wait_at_gate("BRAIN_TEST_ADD_PAIR_GATE");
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
    let path = dir.join(file);
    let undone = read(&path).and_then(|now| {
        if now == memory_file {
            remove(&path)
        } else {
            Err(io::Error::other("it changed since brain wrote it"))
        }
    });
    match undone {
        Err(u) if u.kind() != ErrorKind::NotFound => {
            Err(e).context(format!("{why}; and {file} could not be removed: {u}"))
        }
        _ => Err(e).context(why),
    }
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

    #[test]
    fn a_memory_folder_is_in_a_folder_with_a_name() {
        assert!(is_memory_path(Path::new("/projects/-kiln/memory")));
        assert!(!is_memory_path(Path::new("/projects/-kiln/notes")));
        assert!(!is_memory_path(Path::new("/memory")));
    }
}
