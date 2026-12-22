//! `brain memory add`: one memory file and its line in the folder's right index, written in one
//! step. The caller never picks or edits an index: the line goes to the `_index_*` file the
//! memory's type and topic route to, or to `MEMORY.md` when the caller says every session needs it.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_note::memory_trim::{LOAD_BYTES, LOAD_LINES, leaves_comment_open};
use brain_note::{MAX_NOTE_BYTES, Skip, Split, holds_secret};
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_new, is_link, remove, replace_unchanged};
use jiff::Timestamp;

use crate::import::left_out_by;
use crate::memory_trim;
use crate::sessions::left_out;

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

/// Writes the memory in its folder, adds its line to the index it routes to, and then trims that
/// project's `MEMORY.md` when the line went there and the person has said yes to it. Says what it
/// did.
pub fn add(dirs: &Dirs, memory: &Memory<'_>, clock: &dyn Clock) -> anyhow::Result<String> {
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
    let title = title.trim();
    // As a space, a tab reads back the same whatever unescapes the file.
    let description = &description.trim().replace('\t', " ");
    let topic = topic.map(str::trim);
    if topic.is_some_and(|t| t.is_empty() || !t.chars().all(char::is_alphanumeric)) {
        bail!("the topic is one word of letters and digits");
    }
    if title.is_empty() || title.contains(['\n', '\r', '[', ']']) {
        bail!("the title is one line, not empty, and has no square brackets");
    }
    if description.is_empty() || description.contains(char::is_control) {
        bail!("the description is one line, not empty, and has no control characters");
    }
    // The trim would take every line after it in the index for a part of the comment.
    if leaves_comment_open(title) || leaves_comment_open(description) {
        bail!("the title or the description opens a comment with `<!--` and does not close it");
    }
    if body.trim().is_empty() {
        bail!("the memory's words come on standard input, and there were none");
    }
    let dir = memory_folder(dirs, folder)?;
    let file = format!("{name}.md");
    // A JSON string is a YAML string: a name such as `2026` stays one, and a description with
    // `: ` or a leading `#` still reads back.
    let quoted_name = serde_json::to_string(name)?;
    let quoted = serde_json::to_string(description)?;
    let now = clock.now();
    // A whole second in UTC, with no fraction: `2026-12-20T09:30:05Z`.
    let stamp = Timestamp::from_second(now.as_second())?;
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
    let line = format!("- [{title}]({file}): {description} ({})\n", clock.today());
    // The file holds the description escaped, which can hide a quoted key.
    if [&memory_file, title, description, &line]
        .into_iter()
        .any(holds_secret)
    {
        bail!("the memory looks like it holds a key or password, so it is not written");
    }

    let index_name = {
        let _held = Lock::acquire(&memory_trim::lock(dirs))?;
        let indexes = read_indexes(&dir)?;
        let Index {
            name: index_name,
            text: old,
        } = if every_session {
            every_session_index(&dir, &indexes)?
        } else {
            route(&dir, &indexes, kind, topic)?
        };
        // A last line with no newline gets one before the new line.
        let joint = usize::from(!old.is_empty() && !old.ends_with('\n'));
        if every_session
            && (old.lines().count() >= LOAD_LINES || old.len() + joint + line.len() > LOAD_BYTES)
        {
            bail!(
                "{index_name}: it is over what Claude Code loads, so no line goes there; add without --every-session"
            );
        }
        let resume = match covered(&dir, &indexes, &file, description, &memory_file)? {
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
        write_pair(&dir, &file, &memory_file, resume, index_name, old, &new)?;
        index_name.clone()
    };
    let mut said = format!("memory add: wrote {file} and added its line to {index_name}");
    if !every_session {
        return Ok(said);
    }
    match memory_trim::after_add(dirs, &dir) {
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
    if dir.file_name().is_none_or(|n| n != "memory") || !dir.is_dir() {
        bail!(
            "{}: not a memory folder: brain adds to a folder named `memory`",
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

/// An index of a memory folder, as read.
struct Index {
    name: String,
    text: String,
}

/// The folder's `MEMORY.md` and its `_` files, which are the indexes and what the trim moved
/// lines into. One that is a link or cannot be read stops the add: a line pointing at the name
/// could be in it.
fn read_indexes(dir: &Path) -> anyhow::Result<Vec<Index>> {
    let mut out = Vec::new();
    for name in markdown_in(dir)? {
        if !is_index(&name) {
            continue;
        }
        let path = dir.join(&name);
        if is_link(&path) {
            bail!("{name}: the index is a link, which brain does not follow; put the file there");
        }
        let text = fs::read_to_string(&path).with_context(|| {
            format!("{name}: an index that cannot be read; repair or remove it")
        })?;
        out.push(Index { name, text });
    }
    Ok(out)
}

/// The names of the Markdown files in `dir`, in order.
fn markdown_in(dir: &Path) -> anyhow::Result<Vec<String>> {
    let reading = || format!("reading {}", dir.display());
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).with_context(reading)? {
        let name = entry.with_context(reading)?.file_name();
        out.extend(name.into_string().ok().filter(|n| n.ends_with(".md")));
    }
    out.sort();
    Ok(out)
}

/// In any case, since a file system that folds case takes `memory.md` for `MEMORY.md`.
fn is_index(name: &str) -> bool {
    name.eq_ignore_ascii_case(EVERY_SESSION) || name.starts_with('_')
}

/// The index every session loads.
fn every_session_index<'a>(dir: &Path, indexes: &'a [Index]) -> anyhow::Result<&'a Index> {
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
fn route<'a>(
    dir: &Path,
    indexes: &'a [Index],
    kind: &str,
    topic: Option<&str>,
) -> anyhow::Result<&'a Index> {
    /// An index of the type, by the rest of its name and its first line, in small letters.
    struct Fit<'a> {
        rest: String,
        first: String,
        index: &'a Index,
    }
    let routing = || indexes.iter().filter(|i| i.name.starts_with("_index_"));
    let of_kind: Vec<Fit<'_>> = routing()
        .filter_map(|index| {
            let stem = index.name.strip_prefix("_index_")?.strip_suffix(".md")?;
            let stem = stem.to_lowercase();
            let rest = stem.strip_prefix(kind)?;
            (rest.is_empty() || rest.starts_with(['_', '-'])).then(|| Fit {
                rest: rest.to_string(),
                first: index.text.lines().next().unwrap_or_default().to_lowercase(),
                index,
            })
        })
        .collect();
    let topic = topic.map(str::to_lowercase);
    let fits: Vec<&Fit<'_>> = of_kind
        .iter()
        .filter(|fit| {
            topic.as_deref().is_none_or(|t| {
                [&fit.rest, &fit.first]
                    .iter()
                    .any(|s| s.split(|c: char| !c.is_alphanumeric()).any(|w| w == t))
            })
        })
        .collect();
    let general: Vec<_> = fits.iter().filter(|fit| fit.rest.is_empty()).collect();
    match (&fits[..], &general[..]) {
        ([fit], _) => return Ok(fit.index),
        (_, [fit]) if topic.is_none() => return Ok(fit.index),
        _ => {}
    }
    let choices = |list: &[&Fit<'_>]| {
        list.iter()
            .map(|fit| {
                format!(
                    "  {} ({})",
                    fit.index.name,
                    fit.first.trim_start_matches('#').trim()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    match (fits.len(), of_kind.len()) {
        (0, 0) => bail!(
            "no index in {} is for {kind}; the indexes are:\n{}\nor add with --every-session to put the line in MEMORY.md",
            dir.display(),
            routing()
                .map(|i| format!("  {}", i.name))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        (0, _) => bail!(
            "no {kind} index fits that topic; they are:\n{}\npass --topic with a word from one of them",
            choices(&of_kind.iter().collect::<Vec<_>>())
        ),
        _ => bail!(
            "more than one {kind} index fits; pass --topic with a word that picks one:\n{}",
            choices(&fits)
        ),
    }
}

/// What stands in the way of a memory in `file` described as `description`: a link in one of the
/// folder's indexes already pointing at the file, a file of that name, or one saying the same.
/// A file of that name with the memory's own words and no line pointing at it is what a kill
/// between the two writes leaves; it is `Resume`, and the add finishes it.
enum Standing {
    Clear,
    Resume,
    Covers(String),
}

fn covered(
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
        let path = dir.join(&there);
        if is_index(&there) || is_link(&path) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if there == file && unstamped(&text) == unstamped(memory_file) {
            resume = true;
        } else if there.eq_ignore_ascii_case(file)
            || said(&text).is_some_and(|d| says_the_same(&d, description))
        {
            return Ok(Standing::Covers(there));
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
        let rest = rest.trim_start_matches([' ', '<']);
        let end = rest.find([')', '>', '#', ' ', '\t', '\n', '\r']);
        let target = &rest[..end.unwrap_or(rest.len())];
        let target = target.strip_prefix("./").unwrap_or(target);
        target.eq_ignore_ascii_case(file)
    })
}

/// Whether two descriptions are the same words, case and marks aside. Two with no words are the
/// same only as written.
fn says_the_same(a: &str, b: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let wanted = words(b);
    words(a) == wanted && (!wanted.is_empty() || a.trim() == b.trim())
}

/// A memory brain wrote, its front without the `modified` stamp, which is the time of the try,
/// and its body.
fn unstamped(text: &str) -> (String, &str) {
    let (front, body) = text.split_once("\n---\n").unwrap_or((text, ""));
    let front = front
        .lines()
        .filter(|l| !l.starts_with("  modified: "))
        .collect::<Vec<_>>()
        .join("\n");
    (front, body)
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

/// A memory's `description`, as the import reads it.
fn said(text: &str) -> Option<String> {
    Split::parse(text).fm.ok()??.words("description")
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
