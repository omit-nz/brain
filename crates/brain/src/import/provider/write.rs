//! Putting the rendered notes in the vault. A note brain wrote is brought up to date; a note the
//! person has written in since, or a file brain did not write, is left as it is.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::{Split, Vault, holds_secret, kept_from_ai, rel_key, text_of};
use brain_platform::fs::{Privacy, replace_unchanged};

use super::render::{MADE, Rendered, sha};
use crate::import::{AtFile, NO_AI};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub new: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: Vec<String>,
    /// Already there, and not as brain wrote it: the person's now.
    pub kept: Vec<String>,
    /// Looks like it holds a key or password, so brain did not write it.
    pub withheld: Vec<String>,
    /// Notes brain wrote of a conversation that says `no-ai` now and that it did not write over
    /// this time, given the tag.
    pub tagged: Vec<String>,
    /// Notes of such a conversation that the person wrote in and that do not say the tag: left as
    /// theirs, and named to the person alone.
    pub left_kept: Vec<String>,
}

/// Whether `existing` is a note brain wrote and nobody has written in since.
fn ours(existing: &str) -> bool {
    let mut split = Split::parse(existing);
    let Ok(Some(fm)) = split.fm.as_mut() else {
        return false;
    };
    let Some(made) = text_of(fm.get(MADE)) else {
        return false;
    };
    // The hash line as brain wrote it, alone; anything added to it or around it is an edit.
    if !fm.holds_only(MADE, &made) {
        return false;
    }
    fm.remove(MADE);
    made == sha(split.render().as_bytes())
}

pub fn write(root: &Path, notes: &[Rendered]) -> anyhow::Result<Outcome> {
    let mut out = Outcome::default();
    for n in notes {
        let shown = rel_key(&n.rel);
        if holds_secret(&n.text) {
            out.withheld.push(shown);
            continue;
        }
        let existing = match std::fs::read(root.join(&n.rel)) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).with_context(|| AtFile(format!("reading {shown}"))),
        };
        match &existing {
            None => out.new.push(shown.clone()),
            Some(bytes) if bytes == n.text.as_bytes() => {
                out.unchanged.push(shown);
                continue;
            }
            Some(bytes) if std::str::from_utf8(bytes).is_ok_and(ours) => {
                out.updated.push(shown.clone());
            }
            Some(_) => {
                out.kept.push(shown);
                continue;
            }
        }
        replace_unchanged(
            root,
            &n.rel,
            |now| now == existing.as_deref(),
            n.text.as_bytes(),
            Privacy::Normal,
        )
        .with_context(|| AtFile(format!("writing {shown}")))?;
    }
    tag_left_parts(root, notes, &mut out)?;
    Ok(out)
}

/// `existing`, a note brain wrote, with the `no-ai` tag and its hash line made again over it, so
/// it is still brain's. None when it already has tags or its frontmatter cannot take the line.
fn with_tag(existing: &str) -> Option<String> {
    let mut split = Split::parse(existing);
    let fm = split.fm.as_mut().ok()?.as_mut()?;
    if fm.get(NO_AI.0).is_some() {
        return None;
    }
    fm.remove(MADE);
    fm.set(NO_AI.0, NO_AI.1).ok()?;
    let made = split.render();
    let mut split = Split::parse(&made);
    let fm = split.fm.as_mut().ok()?.as_mut()?;
    fm.set(MADE, &sha(made.as_bytes())).ok()?;
    Some(split.render())
}

/// For each conversation or memory that says `no-ai`, the notes brain wrote of it before and does
/// not write now, a note that holds a key or a part past where it now ends, get the tag. One the
/// person wrote in is left as theirs and named under `left_kept`, unless it says the tag already.
fn tag_left_parts(root: &Path, notes: &[Rendered], out: &mut Outcome) -> anyhow::Result<()> {
    // Each tagged conversation by its folder and stem, with the notes written of it this time.
    let mut tagged: BTreeMap<(PathBuf, &str), HashSet<&Path>> = BTreeMap::new();
    let mut left: Vec<PathBuf> = Vec::new();
    for n in notes {
        if !kept_from_ai(&Split::parse(&n.text)) {
            continue;
        }
        let (Some(stem), Some(dir)) = (n.stem.as_deref(), n.rel.parent()) else {
            // A memory note has no parts: only its own file can be the older one.
            if holds_secret(&n.text) {
                left.push(n.rel.clone());
            }
            continue;
        };
        let written = tagged.entry((dir.to_path_buf(), stem)).or_default();
        if !holds_secret(&n.text) {
            written.insert(&n.rel);
        }
    }
    for ((dir, stem), written) in tagged {
        let listed = match std::fs::read_dir(root.join(&dir)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            entries => entries.and_then(|d| d.collect::<Result<Vec<_>, _>>()),
        }
        .with_context(|| AtFile(format!("reading {}", rel_key(&dir))))?;
        left.extend(
            (listed.into_iter())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| is_part_of(name, stem))
                .map(|name| dir.join(name))
                .filter(|rel| !written.contains(rel.as_path())),
        );
    }
    left.sort();
    let vault = Vault::open(root)?;
    for rel in left {
        let shown = rel_key(&rel);
        // A link, one too large or one that cannot be read is no note brain wrote, and is held
        // back from a model as it is.
        let Ok(existing) = vault.read(&rel) else {
            continue;
        };
        if kept_from_ai(&Split::parse(&existing)) {
            continue;
        }
        let Some(text) = ours(&existing).then(|| with_tag(&existing)).flatten() else {
            if !out.kept.contains(&shown) && !out.left_kept.contains(&shown) {
                out.left_kept.push(shown);
            }
            continue;
        };
        replace_unchanged(
            root,
            &rel,
            |now| now == Some(existing.as_bytes()),
            text.as_bytes(),
            Privacy::Normal,
        )
        .with_context(|| AtFile(format!("writing {shown}")))?;
        out.tagged.push(shown);
    }
    Ok(())
}

/// Whether the file `name` is a part of the conversation whose first part is `<stem>.md`, or was
/// under another day: a stem is the conversation's first day and the hash of its id, and the day
/// moves when an export no longer holds its oldest turns.
fn is_part_of(name: &str, stem: &str) -> bool {
    let Some((day, rest)) = (stem.rsplit_once('-')).and_then(|(_, id)| name.split_once(id)) else {
        return false;
    };
    let dated = |day: &str| day == "undated" || day.parse::<jiff::civil::Date>().is_ok();
    if !day.strip_suffix('-').is_some_and(dated) {
        return false;
    }
    let Some(rest) = rest.strip_suffix(".md") else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::{Privacy, write_atomic};

    use crate::import::provider::{Conversation, Message, Provider, Who, conversation};

    fn convo(text: &str) -> Conversation {
        Conversation {
            id: "c1".into(),
            title: "Plans".into(),
            started: Some(1_767_225_600),
            updated: None,
            unknown: Vec::new(),
            messages: vec![Message {
                who: Who::You,
                text: text.into(),
            }],
        }
    }

    fn render(text: &str) -> Vec<Rendered> {
        conversation(Provider::ChatGpt, &convo(text), "me").unwrap()
    }

    #[test]
    fn a_second_import_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        let first = write(dir.path(), &notes).unwrap();
        assert_eq!(first.new.len(), 1);
        let path = dir.path().join(&notes[0].rel);
        let before = std::fs::read(&path).unwrap();
        let again = write(dir.path(), &notes).unwrap();
        assert_eq!(
            again,
            Outcome {
                unchanged: first.new.clone(),
                ..Outcome::default()
            }
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_grown_conversation_updates_the_note_brain_wrote() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &render("hello")).unwrap();
        let grown = render("hello again");
        let out = write(dir.path(), &grown).unwrap();
        assert_eq!(out.updated.len(), 1);
        let text = std::fs::read_to_string(dir.path().join(&grown[0].rel)).unwrap();
        assert!(text.contains("hello again"));
    }

    #[test]
    fn a_note_the_person_wrote_in_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let path = dir.path().join(&notes[0].rel);
        let mine = format!("{}\nmy own line\n", std::fs::read_to_string(&path).unwrap());
        write_atomic(dir.path(), &notes[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
        let out = write(dir.path(), &render("hello again")).unwrap();
        assert_eq!(out.kept.len(), 1);
        assert!(out.updated.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    }

    #[test]
    fn a_line_added_to_the_frontmatter_is_kept_too() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let path = dir.path().join(&notes[0].rel);
        let mine = std::fs::read_to_string(&path).unwrap().replacen(
            "visibility: private\n",
            "visibility: private\ntags: mine\n",
            1,
        );
        assert!(mine.contains("tags: mine"));
        write_atomic(dir.path(), &notes[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
        let out = write(dir.path(), &notes).unwrap();
        assert_eq!(out.kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    }

    fn edited(rewrite: impl Fn(&str) -> String) -> Outcome {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let path = dir.path().join(&notes[0].rel);
        let mine = rewrite(&std::fs::read_to_string(&path).unwrap());
        write_atomic(dir.path(), &notes[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
        let out = write(dir.path(), &render("hello again")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
        out
    }

    #[test]
    fn a_note_saved_with_other_line_ends_a_bom_or_a_second_hash_line_is_kept() {
        assert_eq!(edited(|t| t.replace('\n', "\r\n")).kept.len(), 1);
        assert_eq!(edited(|t| format!("\u{feff}{t}")).kept.len(), 1);
        let twice = |t: &str| {
            let line = t.lines().find(|l| l.starts_with("import_hash: ")).unwrap();
            t.replacen(line, &format!("{line}\n{line}"), 1)
        };
        assert_eq!(edited(twice).kept.len(), 1);
    }

    #[test]
    fn a_hash_line_in_the_body_is_the_persons_edit() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let path = dir.path().join(&notes[0].rel);
        let mine = format!(
            "{}import_hash: mine\n",
            std::fs::read_to_string(&path).unwrap()
        );
        write_atomic(dir.path(), &notes[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
        let out = write(dir.path(), &render("hello again")).unwrap();
        assert_eq!(out.kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    }

    #[test]
    fn a_conversation_that_says_import_hash_still_updates() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &render("see\nimport_hash: abc\nthis")).unwrap();
        let grown = render("see\nimport_hash: abc\nthis, and more");
        let out = write(dir.path(), &grown).unwrap();
        assert_eq!(out.updated.len(), 1, "{out:?}");
        let out = write(dir.path(), &grown).unwrap();
        assert_eq!(out.unchanged.len(), 1);
    }

    #[test]
    fn a_file_brain_did_not_write_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        let path = dir.path().join(&notes[0].rel);
        write_atomic(dir.path(), &notes[0].rel, b"mine\n", Privacy::Normal).unwrap();
        let out = write(dir.path(), &notes).unwrap();
        assert_eq!(out.kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
    }

    #[test]
    fn a_conversation_holding_a_key_is_not_copied() {
        let dir = tempfile::tempdir().unwrap();
        let secret = format!("my key is sk-{}", "a1B2c3D4e5".repeat(5));
        let notes = render(&secret);
        let out = write(dir.path(), &notes).unwrap();
        assert_eq!(out.withheld.len(), 1);
        assert!(!dir.path().join(&notes[0].rel).exists());
    }
}
