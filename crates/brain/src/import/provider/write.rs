//! Putting the rendered notes in the vault. A note brain wrote is brought up to date; a note the
//! person has written in since, or a file brain did not write, is left as it is.

use std::collections::{BTreeSet, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::{Split, holds_secret, rel_key, text_of};
use brain_platform::fs::{Privacy, replace_unchanged};

use super::render::{MADE, Rendered, first_of, sha};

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

/// Whether `existing` is a note as brain wrote it from a later export than one dated `new`. The day
/// in a note the person has written in may be theirs, so it says nothing of the export. An export
/// that cannot be dated never replaces a note that has a date.
fn later_than(existing: &[u8], new: Option<&str>) -> bool {
    let Ok(text) = std::str::from_utf8(existing) else {
        return false;
    };
    ours(text) && modified(text).is_some_and(|have| new.is_none_or(|new| have.as_str() > new))
}

fn is_ours(existing: &[u8]) -> bool {
    std::str::from_utf8(existing).is_ok_and(ours)
}

fn read(root: &Path, rel: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::read(root.join(rel)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", rel_key(rel))),
    }
}

/// The later parts in the folders `notes` go to, by the first note of their conversation.
fn parts_there(root: &Path, notes: &[Rendered]) -> anyhow::Result<HashMap<PathBuf, Vec<PathBuf>>> {
    let folders: BTreeSet<&Path> = notes.iter().filter_map(|n| n.rel.parent()).collect();
    let mut parts: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for folder in folders {
        let entries = match std::fs::read_dir(root.join(folder)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", rel_key(folder))),
        };
        for entry in entries {
            let rel = folder.join(entry?.file_name());
            if let Some(first) = first_of(&rel) {
                parts.entry(first).or_default().push(rel);
            }
        }
    }
    for rels in parts.values_mut() {
        rels.sort();
    }
    Ok(parts)
}

/// Writes `notes`, where the parts of one conversation follow each other. They are judged as one:
/// when any note of it in the vault is as a later export wrote it, none of these is written.
pub fn write(root: &Path, notes: &[Rendered]) -> anyhow::Result<Outcome> {
    let mut out = Outcome::default();
    let parts = parts_there(root, notes)?;
    for group in notes.chunk_by(|a, b| a.first == b.first) {
        let new = modified(&group[0].text);
        let existing = group
            .iter()
            .map(|n| read(root, &n.rel))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut leave = existing
            .iter()
            .flatten()
            .any(|bytes| later_than(bytes, new.as_deref()));
        let mut left = Vec::new();
        // A later export may have made more parts than this one does.
        for rel in parts.get(&group[0].first).into_iter().flatten() {
            if group.iter().any(|n| n.rel == *rel) {
                continue;
            }
            if let Some(bytes) = read(root, rel)?
                && later_than(&bytes, new.as_deref())
            {
                leave = true;
                left.push(rel_key(rel));
            }
        }
        for (n, existing) in group.iter().zip(existing) {
            let shown = rel_key(&n.rel);
            if holds_secret(&n.text) {
                out.withheld.push(shown);
                continue;
            }
            match &existing {
                None if leave => continue,
                None => out.new.push(shown.clone()),
                Some(bytes) if bytes == n.text.as_bytes() => {
                    out.unchanged += 1;
                    continue;
                }
                Some(bytes) if !is_ours(bytes) => {
                    out.kept.push(shown);
                    continue;
                }
                Some(_) if leave => {
                    left.push(shown);
                    continue;
                }
                Some(_) => out.updated.push(shown.clone()),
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
        if new.is_some() {
            out.newer.append(&mut left);
        } else {
            out.undated.append(&mut left);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::{Privacy, remove_any, write_atomic};

    use crate::import::provider::render::conversation_in_parts;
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

    /// The notes for a conversation of `lines` long lines that say `word`, cut small enough that
    /// one line fits a note and three do not.
    fn in_parts(word: &str, lines: usize, updated: Option<i64>) -> Vec<Rendered> {
        let line = format!("{word} {}\n", "x".repeat(200));
        let mut c = convo(&line.repeat(lines));
        c.updated = updated;
        conversation_in_parts(Provider::ChatGpt, &c, "me", 400).unwrap()
    }

    const JAN_2: Option<i64> = Some(1_767_312_000);
    const JAN_3: Option<i64> = Some(1_767_398_400);

    /// Every note in the vault, as one text.
    fn all(root: &Path) -> String {
        std::fs::read_dir(root.join("ai-history/chatgpt"))
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect()
    }

    #[test]
    fn an_older_export_in_more_parts_writes_none_beside_the_newer_note() {
        let dir = tempfile::tempdir().unwrap();
        let newer = in_parts("later", 1, JAN_3);
        let older = in_parts("older", 3, JAN_2);
        assert!(newer.len() == 1 && older.len() > 1);
        write(dir.path(), &newer).unwrap();
        let out = write(dir.path(), &older).unwrap();
        assert!(!all(dir.path()).contains("older"), "{out:?}");
        assert_eq!(out.newer, [rel_key(&newer[0].rel)]);
        assert_eq!((out.new.len(), out.updated.len()), (0, 0), "{out:?}");
    }

    #[test]
    fn an_older_export_leaves_a_newer_one_whose_first_part_is_gone_or_edited() {
        for edit in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let newer = in_parts("later", 3, JAN_3);
            write(dir.path(), &newer).unwrap();
            let first = dir.path().join(&newer[0].rel);
            if edit {
                let mine = format!("{}mine\n", std::fs::read_to_string(&first).unwrap());
                write_atomic(dir.path(), &newer[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
            } else {
                remove_any(&first).unwrap();
            }
            // One note where the newer export made several, so the later part is not among its own.
            let out = write(dir.path(), &in_parts("older", 1, JAN_2)).unwrap();
            assert!(!all(dir.path()).contains("older"), "{out:?}");
            assert_eq!((out.new.len(), out.updated.len()), (0, 0), "{out:?}");
            assert_eq!(out.kept.len(), usize::from(edit), "{out:?}");
            let rest: Vec<String> = newer[1..].iter().map(|n| rel_key(&n.rel)).collect();
            assert_eq!(out.newer, rest);
        }
    }

    /// Writes `made`, then saves its first note as the person or their editor would: a line of
    /// their own, and `modified` brought to that day.
    fn edited_since(root: &Path, made: &[Rendered], modified: (&str, &str)) -> String {
        write(root, made).unwrap();
        assert!(made[0].text.contains(modified.0));
        let mine = format!("{}mine\n", made[0].text.replacen(modified.0, modified.1, 1));
        write_atomic(root, &made[0].rel, mine.as_bytes(), Privacy::Normal).unwrap();
        mine
    }

    #[test]
    fn a_later_export_adds_its_parts_beside_a_note_the_person_wrote_in() {
        let dir = tempfile::tempdir().unwrap();
        let first = in_parts("first", 1, JAN_2);
        let days = ("modified: 2026-01-02\n", "modified: 2026-01-09\n");
        let mine = edited_since(dir.path(), &first, days);
        let grown = in_parts("grown", 3, JAN_3);
        let out = write(dir.path(), &grown).unwrap();
        let rest: Vec<String> = grown[1..].iter().map(|n| rel_key(&n.rel)).collect();
        assert_eq!(out.new, rest, "{out:?}");
        assert_eq!(out.kept, [rel_key(&first[0].rel)]);
        let kept = std::fs::read_to_string(dir.path().join(&first[0].rel)).unwrap();
        assert_eq!(kept, mine);
    }

    /// A known limit: the day in a note the person wrote in may be theirs, so it cannot say that
    /// an export is older. Their note is kept, and the export's other parts are written beside it.
    #[test]
    fn an_older_export_adds_its_parts_beside_a_note_the_person_wrote_in_too() {
        let dir = tempfile::tempdir().unwrap();
        let newer = in_parts("later", 1, JAN_3);
        let day = "modified: 2026-01-03\n";
        let mine = edited_since(dir.path(), &newer, (day, day));
        let older = in_parts("older", 3, JAN_2);
        let out = write(dir.path(), &older).unwrap();
        assert_eq!(out.new.len(), older.len() - 1, "{out:?}");
        assert_eq!(out.kept, [rel_key(&newer[0].rel)]);
        let kept = std::fs::read_to_string(dir.path().join(&newer[0].rel)).unwrap();
        assert_eq!(kept, mine);
    }

    #[test]
    fn an_undated_export_in_more_parts_writes_none_beside_a_dated_note() {
        let dir = tempfile::tempdir().unwrap();
        let dated = in_parts("dated", 1, JAN_3);
        write(dir.path(), &dated).unwrap();
        let out = write(dir.path(), &in_parts("undated", 3, None)).unwrap();
        assert!(!all(dir.path()).contains("undated"), "{out:?}");
        assert_eq!(out.undated, [rel_key(&dated[0].rel)]);
        assert!(out.new.is_empty(), "{out:?}");
    }

    #[test]
    fn a_later_export_in_more_parts_is_written_whole_over_an_older_note() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &in_parts("older", 1, JAN_2)).unwrap();
        let newer = in_parts("later", 3, JAN_3);
        let out = write(dir.path(), &newer).unwrap();
        assert!(!all(dir.path()).contains("older"), "{out:?}");
        assert_eq!(out.updated.len(), 1, "{out:?}");
        assert_eq!(out.new.len(), newer.len() - 1, "{out:?}");
    }
}
