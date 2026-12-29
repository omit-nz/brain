//! Putting the rendered notes in the vault. A note brain wrote is brought up to date; a note the
//! person has written in since, or a file brain did not write, is left as it is.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::FileType;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use anyhow::Context;
use brain_note::{Split, holds_secret, rel_key, text_of};
use brain_platform::fs::{Privacy, checked, is_link_in, read_in, replace_unchanged, wait_at_gate};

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
    /// Already there, and kept for the caller's own reason.
    pub held: Vec<String>,
}

/// The day a note says its conversation last changed. A note keeps the day and no finer time, so
/// an export from the same day as the note replaces it, even an older one.
fn modified(text: &str) -> Option<String> {
    match Split::parse(text).fm {
        Ok(Some(fm)) => text_of(fm.get("modified")),
        _ => None,
    }
}

/// A file where a note goes, hashed once however often it is asked about.
struct There {
    /// `None` for a link: it is not brain's and may lead out of the vault, so it is not read.
    bytes: Option<Vec<u8>>,
    /// Whether it is a note as brain wrote it: nobody has written in it since.
    ours: bool,
    modified: Option<String>,
}

impl There {
    /// The file at `rel`. The way to it is checked on every read: an import can run for minutes,
    /// and another app may put a link there meanwhile.
    fn read(root: &Path, rel: &Path) -> anyhow::Result<Option<There>> {
        let reading = || format!("reading {}", rel_key(rel));
        if is_link_in(root, rel).with_context(reading)? {
            return Ok(Some(There {
                bytes: None,
                ours: false,
                modified: None,
            }));
        }
        let Some(bytes) = read_in(root, rel).with_context(reading)? else {
            return Ok(None);
        };
        let made = std::str::from_utf8(&bytes).ok().and_then(as_made);
        Ok(Some(There {
            ours: made.is_some(),
            modified: made.flatten(),
            bytes: Some(bytes),
        }))
    }

    /// Whether brain wrote it from a later export than one dated `new`. The day in a note the
    /// person has written in may be theirs, so it says nothing of the export. An export that cannot
    /// be dated never replaces a note that has a date.
    fn later_than(&self, new: Option<&str>) -> bool {
        self.ours
            && self
                .modified
                .as_deref()
                .is_some_and(|have| new.is_none_or(|new| have > new))
    }
}

/// The `modified` day of a note brain wrote and nobody has written in since; `None` for any other.
fn as_made(existing: &str) -> Option<Option<String>> {
    let mut split = Split::parse(existing);
    let Ok(Some(fm)) = split.fm.as_mut() else {
        return None;
    };
    let made = text_of(fm.get(MADE))?;
    // The hash line as brain wrote it, alone; anything added to it or around it is an edit.
    if !fm.holds_only(MADE, &made) {
        return None;
    }
    let modified = text_of(fm.get("modified"));
    fm.remove(MADE);
    (made == sha(split.render().as_bytes())).then_some(modified)
}

/// Whether an entry of a folder is a plain file. One gone since the folder was listed is not.
fn is_plain(kind: std::io::Result<FileType>, rel: &Path) -> anyhow::Result<bool> {
    match kind {
        Ok(kind) => Ok(kind.is_file()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("reading {}", rel_key(rel))),
    }
}

/// Whether a link is on the way to `folder`. A path whose every part is a name fails `checked` for
/// no other reason; one that would leave the root is not behind a link, and fails the run later.
fn behind_a_link(root: &Path, folder: &Path) -> bool {
    folder
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        && checked(root, folder).is_err()
}

/// The later parts in the folders under ai-history that `notes` go to, in order, by the first note
/// of their conversation. Only conversations are written in parts, so no other folder is listed. A
/// link on the way to any folder of `notes` is refused.
fn parts_there(root: &Path, notes: &[&Rendered]) -> anyhow::Result<HashMap<PathBuf, Vec<PathBuf>>> {
    let folders: BTreeSet<&Path> = notes.iter().filter_map(|n| n.rel.parent()).collect();
    let mut parts: HashMap<PathBuf, BTreeMap<usize, PathBuf>> = HashMap::new();
    for folder in folders {
        let dir = checked(root, folder).with_context(|| format!("reading {}", rel_key(folder)))?;
        if !folder.starts_with("ai-history") {
            continue;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("reading {}", rel_key(folder))),
        };
        for entry in entries {
            let entry = entry.with_context(|| format!("reading {}", rel_key(folder)))?;
            let rel = folder.join(entry.file_name());
            // A folder is no note, and a link may lead out of the vault.
            if let Some((first, n)) = first_of(&rel)
                && is_plain(entry.file_type(), &rel)?
            {
                parts.entry(first).or_default().insert(n, rel);
            }
        }
    }
    Ok(parts
        .into_iter()
        .map(|(first, rels)| (first, rels.into_values().collect()))
        .collect())
}

/// Writes `notes`, where the parts of one conversation follow each other. They are judged as one:
/// when any note of it in the vault is as a later export wrote it, none of these is written.
pub fn write(root: &Path, notes: &[Rendered]) -> anyhow::Result<Outcome> {
    write_keeping(root, notes, &|_| false)
}

/// `write`, where `keep` is asked of the text already at a note's path, as read here, and a note it
/// keeps is left as it is. A note already as it should be is unchanged; one the person wrote, or
/// wrote in, is theirs; and only of one that is brain's own and untouched, and that would be written,
/// is `keep` asked, so what is said of a note it keeps is never said of theirs. The bytes `keep` was asked of are the bytes
/// the replace is pinned to, so a note that lands after the read and before the last check is never
/// replaced: the write stops instead (`replace_unchanged` has a small window of its own between
/// that check and the rename). A note whose own path is a link is left as the person's, without a
/// read, and the rest go on; a linked folder on the way stops the write, as a new or grown note
/// there always did, and so does a run whose notes are all unchanged, since brain reads nothing
/// through the folder. The key check comes before `keep`, so a note `keep` would hold is said to be
/// withheld when it holds a key; an unchanged note, the person's, or one left for a later export is
/// not. One that holds a key behind a linked folder is withheld unread, so it stops nothing.
pub fn write_keeping(
    root: &Path,
    notes: &[Rendered],
    keep: &dyn Fn(&str) -> bool,
) -> anyhow::Result<Outcome> {
    let mut out = Outcome::default();
    // Behind a link there is nothing to look at for a note that holds a key. The folders are asked
    // first, so no note is scanned here unless one is linked.
    let mut linked: BTreeSet<&Path> = notes.iter().filter_map(|n| n.rel.parent()).collect();
    linked.retain(|folder| behind_a_link(root, folder));
    let (unread, notes): (Vec<&Rendered>, Vec<&Rendered>) = notes
        .iter()
        .partition(|n| n.rel.parent().is_some_and(|f| linked.contains(f)) && holds_secret(&n.text));
    out.withheld.extend(unread.iter().map(|n| rel_key(&n.rel)));
    let parts = parts_there(root, &notes)?;
    wait_at_gate("BRAIN_TEST_PROVIDER_GATE");
    for group in notes.chunk_by(|a, b| a.first == b.first) {
        let new = modified(&group[0].text);
        let existing = group
            .iter()
            .map(|n| There::read(root, &n.rel))
            .collect::<anyhow::Result<Vec<_>>>()?;
        // A later export may have made more parts than this one does.
        let mut further = Vec::new();
        for rel in parts.get(&group[0].first).into_iter().flatten() {
            if !group.iter().any(|n| n.rel == *rel)
                && There::read(root, rel)?.is_some_and(|t| t.later_than(new.as_deref()))
            {
                further.push(rel_key(rel));
            }
        }
        let leave = !further.is_empty()
            || existing
                .iter()
                .flatten()
                .any(|t| t.later_than(new.as_deref()));
        let mut left = Vec::new();
        for (n, existing) in group.iter().zip(existing) {
            let shown = rel_key(&n.rel);
            // Before the key: only a note brain would write now can be withheld.
            match &existing {
                Some(t) if t.bytes.as_deref() == Some(n.text.as_bytes()) => {
                    out.unchanged += 1;
                    continue;
                }
                Some(t) if !t.ours => {
                    out.kept.push(shown);
                    continue;
                }
                Some(_) if leave => {
                    left.push(shown);
                    continue;
                }
                None if leave => continue,
                _ => {}
            }
            if holds_secret(&n.text) {
                out.withheld.push(shown);
                continue;
            }
            match &existing {
                None => out.new.push(shown.clone()),
                // Ours and untouched, or it was kept above: the bytes are text.
                Some(t)
                    if t.bytes
                        .as_deref()
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .is_some_and(keep) =>
                {
                    out.held.push(shown);
                    continue;
                }
                Some(_) => out.updated.push(shown.clone()),
            }
            replace_unchanged(
                root,
                &n.rel,
                |now| now == existing.as_ref().and_then(|t| t.bytes.as_deref()),
                n.text.as_bytes(),
                Privacy::Normal,
            )
            .with_context(|| format!("writing {shown}"))?;
        }
        left.append(&mut further);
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

    /// A known limit: a later export that needs fewer notes leaves the further ones as they were,
    /// those brain wrote and those the person has written in.
    #[test]
    fn a_conversation_that_shrinks_leaves_its_further_parts() {
        let dir = tempfile::tempdir().unwrap();
        let long = in_parts("first", 3, JAN_2);
        assert!(long.len() > 2);
        write(dir.path(), &long).unwrap();
        let last = &long.last().unwrap().rel;
        let mine = format!("{}mine\n", long.last().unwrap().text);
        write_atomic(dir.path(), last, mine.as_bytes(), Privacy::Normal).unwrap();
        let short = in_parts("later", 1, JAN_3);
        let out = write(dir.path(), &short).unwrap();
        assert_eq!(out.updated, [rel_key(&short[0].rel)], "{out:?}");
        let text = |rel: &Path| std::fs::read_to_string(dir.path().join(rel)).unwrap();
        assert_eq!(text(&short[0].rel), short[0].text);
        assert_eq!(text(&long[1].rel), long[1].text);
        assert_eq!(text(last), mine);
    }

    #[test]
    fn the_notes_left_are_listed_in_the_order_of_their_parts() {
        let dir = tempfile::tempdir().unwrap();
        let newer = in_parts("later", 12, JAN_3);
        assert!(newer.len() > 10);
        write(dir.path(), &newer).unwrap();
        let out = write(dir.path(), &in_parts("older", 1, JAN_2)).unwrap();
        let all: Vec<String> = newer.iter().map(|n| rel_key(&n.rel)).collect();
        assert_eq!(out.newer, all);
    }

    #[test]
    fn a_note_holding_a_key_that_would_leave_its_root_fails_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut notes = render(&format!("my key is sk-{}", "a1B2c3D4e5".repeat(5)));
        notes[0].rel = PathBuf::from("../elsewhere/plans.md");
        let said = write(dir.path(), &notes).map_err(|e| format!("{e:#}"));
        assert!(
            matches!(&said, Err(e) if e.contains("leaves its root")),
            "{said:?}"
        );
    }

    #[test]
    fn a_newer_note_is_said_to_be_newer_though_the_older_copy_holds_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let newer = render_updated("hello", 1_767_398_400);
        write(dir.path(), &newer).unwrap();
        let secret = format!("my key is sk-{}", "a1B2c3D4e5".repeat(5));
        let out = write(dir.path(), &render_updated(&secret, 1_767_312_000)).unwrap();
        assert_eq!(out.newer, [rel_key(&newer[0].rel)], "{out:?}");
        assert!(out.withheld.is_empty(), "{out:?}");
    }

    #[test]
    fn an_older_export_after_a_shrink_counts_its_identical_further_parts_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let long = in_parts("first", 3, JAN_2);
        write(dir.path(), &long).unwrap();
        write(dir.path(), &in_parts("later", 1, JAN_3)).unwrap();
        let out = write(dir.path(), &long).unwrap();
        assert_eq!(out.newer, [rel_key(&long[0].rel)], "{out:?}");
        assert_eq!(out.unchanged, long.len() - 1, "{out:?}");
    }

    #[test]
    fn an_older_exports_unwritten_part_is_not_said_to_hold_a_key() {
        let dir = tempfile::tempdir().unwrap();
        let newer = in_parts("later", 1, JAN_3);
        write(dir.path(), &newer).unwrap();
        let older = in_parts(&format!("sk-{}", "a1B2c3D4e5".repeat(5)), 3, JAN_2);
        assert!(older[1..].iter().any(|n| holds_secret(&n.text)));
        let out = write(dir.path(), &older).unwrap();
        assert_eq!(out.newer, [rel_key(&newer[0].rel)], "{out:?}");
        assert!(out.withheld.is_empty(), "{out:?}");
    }

    #[test]
    fn a_file_gone_while_its_folder_is_read_is_passed_over() {
        let rel = Path::new("ai-history/chatgpt/a-2.md");
        assert!(!is_plain(Err(ErrorKind::NotFound.into()), rel).unwrap());
        let said = is_plain(Err(ErrorKind::PermissionDenied.into()), rel).unwrap_err();
        assert!(said.to_string().contains("a-2.md"), "{said}");
    }

    #[test]
    fn a_read_does_not_leave_the_vault() {
        let above = tempfile::tempdir().unwrap();
        write_atomic(above.path(), Path::new("beside.md"), b"x", Privacy::Normal).unwrap();
        let said = |rel: &str| match There::read(&above.path().join("vault"), Path::new(rel)) {
            Ok(there) => panic!("read {rel}: {}", there.is_some()),
            Err(e) => format!("{e:#}"),
        };
        assert!(said("../beside.md").contains("leaves its root"));
        assert!(said("ai-history/..").contains("names no file"));
    }

    #[test]
    fn a_note_already_there_is_kept_or_unchanged_whatever_the_copy_holds() {
        let secret = format!("sk-{}", "a1B2c3D4e5".repeat(5));
        // An older copy with a key, where the first note is the person's and a later part is newer.
        let dir = tempfile::tempdir().unwrap();
        let newer = in_parts("later", 3, JAN_3);
        let day = "modified: 2026-01-03\n";
        edited_since(dir.path(), &newer, (day, day));
        let older = in_parts(&secret, 1, JAN_2);
        let out = write(dir.path(), &older).unwrap();
        assert_eq!(out.kept, [rel_key(&newer[0].rel)], "{out:?}");
        assert!(!out.newer.is_empty() && out.withheld.is_empty(), "{out:?}");

        // With nothing newer there: a note the person wrote in, then the very same words.
        let dir = tempfile::tempdir().unwrap();
        let day = "modified: 2026-01-02\n";
        edited_since(dir.path(), &in_parts("first", 1, JAN_2), (day, day));
        let out = write(dir.path(), &older).unwrap();
        assert_eq!((out.kept.len(), out.withheld.len()), (1, 0), "{out:?}");
        let (rel, text) = (&older[0].rel, older[0].text.as_bytes());
        write_atomic(dir.path(), rel, text, Privacy::Normal).unwrap();
        let out = write(dir.path(), &older).unwrap();
        assert_eq!((out.unchanged, out.withheld.len()), (1, 0), "{out:?}");
    }

    #[test]
    fn a_note_that_lands_after_the_read_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &render("hello")).unwrap();
        let rel = render("hello")[0].rel.clone();
        let path = dir.path().join(&rel);
        let read = std::fs::read_to_string(&path).unwrap();
        // A fuller note, written by another pull after this one read the path and decided.
        let fuller = render("hello, and a good deal more")[0].text.clone();
        let asked = std::cell::RefCell::new(Vec::new());
        let r = write_keeping(dir.path(), &render("hello again"), &|old| {
            asked.borrow_mut().push(old.to_string());
            write_atomic(dir.path(), &rel, fuller.as_bytes(), Privacy::Normal).unwrap();
            false
        });
        assert!(r.is_err(), "{r:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), fuller);
        // One read, one decision, made on what the writer read.
        assert_eq!(asked.into_inner(), [read]);
    }

    #[test]
    fn a_note_the_person_wrote_in_is_theirs_before_the_caller_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let text = format!("{}\nMine.\n", notes[0].text);
        write_atomic(dir.path(), &notes[0].rel, text.as_bytes(), Privacy::Normal).unwrap();
        let out = write_keeping(dir.path(), &render("hello again"), &|_| {
            panic!("asked of a note that is theirs")
        })
        .unwrap();
        assert_eq!(out.kept.len(), 1, "{out:?}");
    }

    #[test]
    fn a_note_already_as_it_should_be_is_not_asked_of_the_caller() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let out = write_keeping(dir.path(), &notes, &|_| {
            panic!("asked of an unchanged note")
        })
        .unwrap();
        assert_eq!(out.unchanged, 1, "{out:?}");
    }

    #[test]
    fn a_note_the_caller_keeps_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let notes = render("hello");
        write(dir.path(), &notes).unwrap();
        let path = dir.path().join(&notes[0].rel);
        let before = std::fs::read(&path).unwrap();
        let out = write_keeping(dir.path(), &render("hello again"), &|_| true).unwrap();
        assert_eq!(out.held.len(), 1, "{out:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
