//! Putting the rendered notes in the vault. A note brain wrote is brought up to date; a note the
//! person has written in since, or a file brain did not write, is left as it is.

use std::path::Path;

use anyhow::Context;
use brain_note::{Split, holds_secret, rel_key, text_of};
use brain_platform::fs::{Privacy, replace_unchanged};

use super::render::{MADE, Rendered, sha};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub new: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: usize,
    /// Already there, and not as brain wrote it: the person's now.
    pub kept: Vec<String>,
    /// Looks like it holds a key or password, so brain did not write it.
    pub withheld: Vec<String>,
    /// As brain wrote it from a later copy of the conversation than this export holds.
    pub newer: Vec<String>,
    /// As brain wrote it from a dated export, and this export gives no date to say it is newer.
    pub undated: Vec<String>,
}

/// The day a note says its conversation last changed. A note keeps the day and no finer time, so
/// an export from the same day as the note replaces it, even an older one.
fn modified(text: &str) -> Option<String> {
    match Split::parse(text).fm {
        Ok(Some(fm)) => text_of(fm.get("modified")),
        _ => None,
    }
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
            Err(e) => return Err(e).with_context(|| format!("reading {shown}")),
        };
        match &existing {
            None => out.new.push(shown.clone()),
            Some(bytes) if bytes == n.text.as_bytes() => {
                out.unchanged += 1;
                continue;
            }
            Some(bytes) if std::str::from_utf8(bytes).is_ok_and(ours) => {
                let have = std::str::from_utf8(bytes).ok().and_then(modified);
                match (have, modified(&n.text)) {
                    (Some(have), Some(new)) if have > new => {
                        out.newer.push(shown);
                        continue;
                    }
                    // An export that cannot be dated never replaces a note that has a date.
                    (Some(_), None) => {
                        out.undated.push(shown);
                        continue;
                    }
                    _ => out.updated.push(shown.clone()),
                }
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
        .with_context(|| format!("writing {shown}"))?;
    }
    Ok(out)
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

    fn render_updated(text: &str, updated: i64) -> Vec<Rendered> {
        let mut c = convo(text);
        c.updated = Some(updated);
        conversation(Provider::ChatGpt, &c, "me").unwrap()
    }

    #[test]
    fn an_older_export_after_a_newer_one_leaves_the_newer_note() {
        let dir = tempfile::tempdir().unwrap();
        // 2026-01-03 and 2026-01-02, UTC.
        let newer = render_updated("hello, and the later answer", 1_767_398_400);
        write(dir.path(), &newer).unwrap();
        let path = dir.path().join(&newer[0].rel);
        let before = std::fs::read_to_string(&path).unwrap();
        let out = write(dir.path(), &render_updated("hello", 1_767_312_000)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(out.updated.is_empty(), "{out:?}");
        assert_eq!(out.newer.len(), 1, "{out:?}");
    }

    #[test]
    fn a_conversation_that_grew_the_same_day_updates_its_note() {
        let dir = tempfile::tempdir().unwrap();
        // Both 2026-01-02, UTC, an hour apart.
        write(dir.path(), &render_updated("hello", 1_767_312_000)).unwrap();
        let grown = render_updated("hello, and the later answer", 1_767_315_600);
        let out = write(dir.path(), &grown).unwrap();
        assert_eq!(out.updated.len(), 1, "{out:?}");
        let text = std::fs::read_to_string(dir.path().join(&grown[0].rel)).unwrap();
        assert!(text.contains("the later answer"), "{text}");
    }

    #[test]
    fn an_export_from_the_same_day_as_the_note_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        // Both 2026-01-02, UTC: the note brain wrote is an hour later than the export imported
        // after it, but a note keeps only the day, so the day alone cannot say which is newer.
        write(
            dir.path(),
            &render_updated("hello, and the later answer", 1_767_315_600),
        )
        .unwrap();
        let older = render_updated("hello", 1_767_312_000);
        let out = write(dir.path(), &older).unwrap();
        assert_eq!(out.updated.len(), 1, "{out:?}");
        let text = std::fs::read_to_string(dir.path().join(&older[0].rel)).unwrap();
        assert!(!text.contains("the later answer"), "{text}");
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
                unchanged: 1,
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
        assert_eq!(out.unchanged, 1);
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
