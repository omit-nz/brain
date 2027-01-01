//! `brain import <provider>`: read the export and the pasted memory, write the notes, say what
//! happened, and have the index read them.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, bail};
use brain_note::{Vault, rel_key};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;

use crate::cli::plural;
use crate::config::Config;
use crate::daemon::{self, writer_lock};
use crate::out::terminal;

use super::{
    Conversation, Outcome, Provider, Rendered, conversation, export_memory, export_memory_rel,
    memory, parse_export, write,
};

pub struct Made {
    pub notes: Vec<Rendered>,
    pub conversations: usize,
    pub unread: usize,
    /// What the export held that brain does not know, with how many times.
    pub unknown: BTreeMap<String, usize>,
    /// The export's memory files that were left for another's.
    pub memories_left: Vec<String>,
}

/// Every note an export and a pasted memory file make, with how many conversations the export
/// held. A conversation in two files of one export is written once, as its later copy has it.
pub fn notes(
    provider: Provider,
    file: Option<&Path>,
    pasted: Option<&Path>,
    me: &str,
) -> anyhow::Result<Made> {
    let mut out = Vec::new();
    let mut count = 0;
    let mut unread = 0;
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut memories_left = Vec::new();
    if let Some(file) = file {
        let mut by_id: BTreeMap<String, Conversation> = BTreeMap::new();
        let export = parse_export(provider, file)?;
        // The export's memory is a note of its own, so a later export never writes over what
        // the person pasted.
        if let Some(m) = &export.memory {
            out.push(export_memory(provider, &m.text, m.at, me)?);
        }
        for c in export.conversations {
            match by_id.get(&c.id) {
                Some(have) if have.updated >= c.updated => {}
                _ => {
                    by_id.insert(c.id.clone(), c);
                }
            }
        }
        unread = export.unread;
        memories_left = export.memories_left;
        count = by_id.len();
        for k in by_id.values().flat_map(|c| &c.unknown) {
            *unknown.entry(k.clone()).or_default() += 1;
        }
        for c in by_id.values() {
            out.extend(conversation(provider, c, me)?);
        }
    }
    if let Some(pasted) = pasted {
        let bytes =
            std::fs::read(pasted).with_context(|| format!("reading {}", pasted.display()))?;
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let Ok(text) = std::str::from_utf8(bytes) else {
            bail!(
                "{} is not UTF-8 text; save it again as plain text (UTF-8)",
                pasted.display()
            );
        };
        if text.trim().is_empty() {
            bail!("{} is empty", pasted.display());
        }
        out.push(memory(provider, text, me)?);
    }
    Ok(Made {
        notes: out,
        conversations: count,
        unread,
        unknown,
        memories_left,
    })
}

/// Why a memory left as a later export wrote it may be the older one.
const OLDER_MEMORY: &str = "when its file does not say when it last changed, a memory is dated by its \
    export's latest conversation, so a newer one can look older";

pub fn summary(provider: Provider, made: &Made, o: &Outcome) -> String {
    let conversations = made.conversations;
    let memory = rel_key(&export_memory_rel(provider));
    let mut lines = vec![format!(
        "{provider}: {} read; {} new, {} updated, {} unchanged",
        plural(conversations, "conversation"),
        o.new.len(),
        o.updated.len(),
        o.unchanged
    )];
    if made.unread > 0 {
        lines.push(format!(
            "{} not read: no prompt brain could read",
            plural(made.unread, "Gemini record")
        ));
    }
    if !made.unknown.is_empty() {
        let kinds: Vec<String> = made
            .unknown
            .iter()
            .map(|(k, n)| format!("{} ({n})", k.chars().take(40).collect::<String>()))
            .collect();
        lines.push(format!(
            "left out, kinds brain does not know: {}",
            kinds.join(", ")
        ));
    }
    for (heading, list, by_day) in [
        ("left as you changed them:", &o.kept, false),
        (
            "left, as a later export wrote them or another note of the same conversation; if this export is the newer, delete them and import again:",
            &o.newer,
            true,
        ),
        (
            "left as a dated export wrote them, this export gives no date; if it is the newer, delete them and import again:",
            &o.undated,
            false,
        ),
        (
            "not copied, they look like they hold a key or password:",
            &o.withheld,
            false,
        ),
    ] {
        if !list.is_empty() {
            lines.push(heading.into());
            lines.extend(list.iter().map(|p| {
                if by_day && *p == memory {
                    format!("  {p} ({OLDER_MEMORY})")
                } else {
                    format!("  {p}")
                }
            }));
        }
    }
    if !made.memories_left.is_empty() {
        lines.push(format!(
            "memories left out, brain took another export's; to take one of these, delete {memory} \
             and import its export on its own:"
        ));
        lines.extend(made.memories_left.iter().map(|name| format!("  {name}")));
    }
    lines.join("\n")
}

pub fn run(
    dirs: &Dirs,
    provider: Provider,
    file: Option<&Path>,
    pasted: Option<&Path>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    // No note is written for a folder whose upgrade may be refused.
    crate::sessions::left_out(dirs)?;
    let made = notes(provider, file, pasted, &config.me)?;
    let lock = Lock::try_acquire(&writer_lock(dirs))?;
    let outcome = write(&vault.root, &made.notes)?;
    println!("{}\n", terminal(&summary(provider, &made, &outcome)));
    let now = SystemClock.now();
    match lock {
        Some(_) => {
            let r = daemon::writer_index(dirs, &vault, now)
                .and_then(|mut ix| ix.reindex(&vault, now))?;
            daemon::forget(dirs, &r, now);
        }
        None => println!("{}", daemon::who_indexes(dirs)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, create_dir_private, remove_any, write_atomic};

    use super::*;

    fn put(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        write_atomic(dir, Path::new(name), bytes, Privacy::Normal).unwrap();
        dir.join(name)
    }

    fn convo(id: &str, updated: i64, text: &str) -> String {
        format!(
            r#"[{{"conversation_id":"{id}","title":"t","create_time":1767225600,"update_time":{updated},
            "current_node":"a","mapping":{{"a":{{"parent":null,"message":{{"author":{{"role":"user"}},
            "recipient":"all","content":{{"content_type":"text","parts":["{text}"]}}}}}}}}}}]"#
        )
    }

    #[test]
    fn a_conversation_in_two_files_is_written_once_as_its_later_copy_has_it() {
        let dir = tempfile::tempdir().unwrap();
        // The later copy sits in the file that sorts first, so only the update time decides.
        put(
            dir.path(),
            "conversations-000.json",
            convo("c", 200, "newer").as_bytes(),
        );
        put(
            dir.path(),
            "conversations-001.json",
            convo("c", 100, "older").as_bytes(),
        );
        let made = notes(Provider::ChatGpt, Some(dir.path()), None, "me").unwrap();
        assert_eq!(made.conversations, 1);
        assert_eq!(made.notes.len(), 1);
        assert!(made.notes[0].text.contains("newer"));
    }

    #[test]
    fn pasted_memory_and_the_exports_are_two_notes_and_a_bad_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            "memories.json",
            br#"[{"conversations_memory":"from the export"}]"#,
        );
        put(dir.path(), "conversations.json", b"[]");
        let pasted = put(dir.path(), "pasted.txt", b"from the person");
        let made = notes(Provider::Claude, Some(dir.path()), Some(&pasted), "me").unwrap();
        assert_eq!(made.notes.len(), 2);
        let named = |name: &str| {
            let n = made.notes.iter().find(|n| n.rel.ends_with(name)).unwrap();
            n.text.as_str()
        };
        assert!(named("claude-memory.md").contains("from the person"));
        assert!(!named("claude-memory.md").contains("from the export"));
        assert!(named("claude-export-memory.md").contains("from the export"));

        let bad = put(dir.path(), "bad.txt", b"\xff\xfe");
        assert!(notes(Provider::ChatGpt, None, Some(&bad), "me").is_err());
        let empty = put(dir.path(), "empty.txt", b"  \n");
        assert!(notes(Provider::ChatGpt, None, Some(&empty), "me").is_err());
    }

    #[test]
    fn a_later_import_without_memory_keeps_the_pasted_words() {
        let dir = tempfile::tempdir().unwrap();
        let vault = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            "memories.json",
            br#"[{"conversations_memory":"from the export"}]"#,
        );
        put(dir.path(), "conversations.json", b"[]");
        let pasted = put(dir.path(), "pasted.txt", b"from the person");
        let first = notes(Provider::Claude, Some(dir.path()), Some(&pasted), "me").unwrap();
        write(vault.path(), &first.notes).unwrap();
        let again = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        write(vault.path(), &again.notes).unwrap();
        let folder = vault.path().join("ai-history/claude");
        let all: String = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        assert!(all.contains("from the person"), "{all}");
        assert!(all.contains("from the export"), "{all}");
    }

    fn claude_export(dir: &Path, updated: &str, memory: &str) -> std::path::PathBuf {
        let conversations = format!(
            r#"[{{"uuid":"u","name":"n","created_at":"2026-01-01T00:00:00Z",
            "updated_at":"{updated}","chat_messages":[{{"uuid":"m","sender":"human","text":"hi"}}]}}]"#
        );
        put(dir, "conversations.json", conversations.as_bytes());
        let memories = format!(r#"[{{"conversations_memory":"{memory}"}}]"#);
        put(dir, "memories.json", memories.as_bytes());
        dir.to_path_buf()
    }

    #[test]
    fn an_older_export_leaves_the_memory_a_newer_one_wrote() {
        let vault = tempfile::tempdir().unwrap();
        let (newer, older) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let newer = claude_export(newer.path(), "2026-01-03T00:00:00Z", "the newer memory");
        let older = claude_export(older.path(), "2026-01-02T00:00:00Z", "the older memory");
        let first = notes(Provider::Claude, Some(&newer), None, "me").unwrap();
        // The same export renders the same bytes.
        let again = notes(Provider::Claude, Some(&newer), None, "me").unwrap();
        assert_eq!(first.notes, again.notes);
        write(vault.path(), &first.notes).unwrap();
        let out = write(
            vault.path(),
            &notes(Provider::Claude, Some(&older), None, "me")
                .unwrap()
                .notes,
        )
        .unwrap();
        let memory = std::fs::read_to_string(
            vault
                .path()
                .join("ai-history/claude/claude-export-memory.md"),
        )
        .unwrap();
        assert!(memory.contains("the newer memory"), "{memory}");
        assert!(memory.contains("modified: 2026-01-03\n"), "{memory}");
        assert_eq!(out.newer.len(), 2, "{out:?}");
    }

    #[test]
    fn an_undated_export_leaves_the_memory_a_dated_one_wrote() {
        let vault = tempfile::tempdir().unwrap();
        let (dated, undated) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dated = claude_export(dated.path(), "2026-01-03T00:00:00Z", "the dated memory");
        write(
            vault.path(),
            &notes(Provider::Claude, Some(&dated), None, "me")
                .unwrap()
                .notes,
        )
        .unwrap();
        // No time on the memory and no conversation to date it by.
        put(undated.path(), "conversations.json", b"[]");
        put(
            undated.path(),
            "memories.json",
            br#"[{"conversations_memory":"the undated memory"}]"#,
        );
        let made = notes(Provider::Claude, Some(undated.path()), None, "me").unwrap();
        let out = write(vault.path(), &made.notes).unwrap();
        let memory = std::fs::read_to_string(
            vault
                .path()
                .join("ai-history/claude/claude-export-memory.md"),
        )
        .unwrap();
        assert!(memory.contains("the dated memory"), "{memory}");
        let said = summary(Provider::Claude, &made, &out);
        assert!(
            said.contains(
                "this export gives no date; if it is the newer, delete them and import again:\n  ai-history/claude/claude-export-memory.md"
            ),
            "{said}"
        );
        // Nothing dated this memory, so nothing is said of how one is dated.
        assert!(said.ends_with("claude-export-memory.md"), "{said}");
    }

    #[test]
    fn the_memory_files_own_time_dates_the_memory() {
        let dir = tempfile::tempdir().unwrap();
        claude_export(dir.path(), "2026-01-03T00:00:00Z", "m");
        put(
            dir.path(),
            "memories.json",
            br#"[{"conversations_memory":"m","updated_at":"2026-01-05T00:00:00Z"}]"#,
        );
        let made = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        let memory = made
            .notes
            .iter()
            .find(|n| n.rel.ends_with("claude-export-memory.md"))
            .unwrap();
        assert!(
            memory.text.contains("modified: 2026-01-05\n"),
            "{}",
            memory.text
        );
    }

    /// A folder two exports were unzipped into, side by side.
    fn side_by_side(names: [&str; 2]) -> (tempfile::TempDir, [std::path::PathBuf; 2]) {
        let dir = tempfile::tempdir().unwrap();
        let folders = names.map(|n| dir.path().join(n));
        for f in &folders {
            create_dir_private(f).unwrap();
        }
        (dir, folders)
    }

    fn the_memory(made: &Made) -> &str {
        let mut of = made
            .notes
            .iter()
            .filter(|n| n.rel.ends_with("claude-export-memory.md"));
        let one = of.next().unwrap();
        assert!(of.next().is_none());
        &one.text
    }

    #[test]
    fn of_two_exports_the_memory_with_the_later_time_is_kept() {
        // The later memory sits in the folder that sorts first, and beside the older conversation.
        let (dir, [a, b]) = side_by_side(["a", "b"]);
        claude_export(&a, "2026-01-01T00:00:00Z", "x");
        claude_export(&b, "2026-01-02T00:00:00Z", "x");
        for (folder, day, text) in [
            (&a, "05", "the newer memory"),
            (&b, "03", "the older memory"),
        ] {
            let m = format!(
                r#"[{{"conversations_memory":"{text}","updated_at":"2026-01-{day}T00:00:00Z"}}]"#
            );
            put(folder, "memories.json", m.as_bytes());
        }
        let made = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        let memory = the_memory(&made);
        assert!(memory.contains("the newer memory"), "{memory}");
        assert!(memory.contains("modified: 2026-01-05\n"), "{memory}");
    }

    #[test]
    fn a_memory_is_dated_by_its_own_exports_conversations_alone() {
        let (dir, [a, b]) = side_by_side(["a", "b"]);
        claude_export(&a, "2026-01-02T00:00:00Z", "the memory");
        claude_export(&b, "2026-01-09T00:00:00Z", "");
        let made = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        let memory = the_memory(&made);
        assert!(memory.contains("the memory"), "{memory}");
        assert!(memory.contains("modified: 2026-01-02\n"), "{memory}");
    }

    #[test]
    fn a_memory_left_out_for_another_exports_is_listed() {
        // The newer memory gives no date and its conversations are gone, so the dated one wins.
        // A third folder holds the very words that are taken.
        let (dir, [a, b]) = side_by_side(["a", "b"]);
        let c = dir.path().join("c");
        create_dir_private(&c).unwrap();
        claude_export(&a, "2026-01-02T00:00:00Z", "the older memory");
        claude_export(&c, "2026-01-01T00:00:00Z", "the older memory");
        put(&b, "conversations.json", b"[]");
        put(
            &b,
            "memories.json",
            br#"[{"conversations_memory":"the newer memory"}]"#,
        );
        let made = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        assert!(the_memory(&made).contains("the older memory"));
        let said = summary(Provider::Claude, &made, &Outcome::default());
        let listed = "memories left out, brain took another export's; to take one of these, delete \
                      ai-history/claude/claude-export-memory.md and import its export on its own:\n  \
                      b/memories.json";
        assert!(said.ends_with(listed), "{said}");
    }

    /// The person deleted the export's latest conversation and the memory changed, so the later
    /// export dates its memory earlier: brain cannot tell, so it says how to take the new words.
    #[test]
    fn a_memory_left_as_it_is_says_how_to_take_this_exports() {
        let vault = tempfile::tempdir().unwrap();
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        claude_export(first.path(), "2026-01-03T00:00:00Z", "the old words");
        claude_export(second.path(), "2026-01-02T00:00:00Z", "the new words");
        // The day it was created is a date in the file, but not the day it last changed.
        put(
            second.path(),
            "memories.json",
            br#"[{"conversations_memory":"the new words","created_at":"2025-12-01T00:00:00Z"}]"#,
        );
        let first = notes(Provider::Claude, Some(first.path()), None, "me").unwrap();
        write(vault.path(), &first.notes).unwrap();
        let second = notes(Provider::Claude, Some(second.path()), None, "me").unwrap();
        let out = write(vault.path(), &second.notes).unwrap();
        let said = summary(Provider::Claude, &second, &out);
        assert_eq!(said.matches("import again").count(), 1, "{said}");
        let why = "claude-export-memory.md (when its file does not say when it last changed,";
        assert!(said.contains(why), "{said}");

        let note = vault
            .path()
            .join("ai-history/claude/claude-export-memory.md");
        remove_any(&note).unwrap();
        write(vault.path(), &second.notes).unwrap();
        let memory = std::fs::read_to_string(&note).unwrap();
        assert!(memory.contains("the new words"), "{memory}");
    }

    /// The day a memory was first kept is the same in every export of the account.
    #[test]
    fn the_day_a_memory_was_first_kept_does_not_date_it() {
        // The newer export sits in the folder that sorts first, so a tie would pick the other.
        let (dir, [a, b]) = side_by_side(["a", "b"]);
        claude_export(&a, "2026-01-09T00:00:00Z", "x");
        claude_export(&b, "2026-01-05T00:00:00Z", "x");
        for (folder, text) in [(&a, "the newer memory"), (&b, "the older memory")] {
            let m = format!(
                r#"[{{"conversations_memory":"{text}","created_at":"2025-12-01T00:00:00Z"}}]"#
            );
            put(folder, "memories.json", m.as_bytes());
        }
        let made = notes(Provider::Claude, Some(dir.path()), None, "me").unwrap();
        let memory = the_memory(&made);
        assert!(memory.contains("the newer memory"), "{memory}");
        assert!(memory.contains("modified: 2026-01-09\n"), "{memory}");

        let vault = tempfile::tempdir().unwrap();
        write(vault.path(), &made.notes).unwrap();
        let older = notes(Provider::Claude, Some(&b), None, "me").unwrap();
        write(vault.path(), &older.notes).unwrap();
        let note = vault
            .path()
            .join("ai-history/claude/claude-export-memory.md");
        let kept = std::fs::read_to_string(note).unwrap();
        assert!(kept.contains("the newer memory"), "{kept}");
    }

    /// A Gemini conversation is dated by its latest activity, so the export made after the person
    /// deleted that activity reads as the older one: brain cannot tell, so it says the way out.
    #[test]
    fn a_conversation_left_as_it_is_says_how_to_take_this_exports() {
        let vault = tempfile::tempdir().unwrap();
        let export = |turns: &[(&str, &str)]| {
            let records: Vec<_> = turns
                .iter()
                .map(|(day, words)| {
                    serde_json::json!({
                        "header": "Gemini Apps", "title": format!("Prompted {words}"),
                        "time": format!("2026-01-{day}T00:00:00.000Z"),
                        "products": ["Gemini Apps"],
                        "details": [{"name": "x", "url": "https://gemini.google.com/app/abc"}],
                        "safeHtmlItem": [{"html": "<p>Yes.</p>"}]
                    })
                })
                .collect();
            let dir = tempfile::tempdir().unwrap();
            let text = serde_json::Value::from(records).to_string();
            put(dir.path(), "MyActivity.json", text.as_bytes());
            notes(Provider::Gemini, Some(dir.path()), None, "me").unwrap()
        };
        let first = export(&[("05", "the deleted turn"), ("01", "the first turn")]);
        write(vault.path(), &first.notes).unwrap();
        let second = export(&[("01", "the first turn")]);
        let out = write(vault.path(), &second.notes).unwrap();
        assert_eq!(out.newer.len(), 1, "{out:?}");
        let said = summary(Provider::Gemini, &second, &out);
        let heading = "left, as a later export wrote them or another note of the same \
            conversation; if this export is the newer, delete them and import again:";
        assert!(said.contains(heading), "{said}");

        let note = vault.path().join(&out.newer[0]);
        remove_any(&note).unwrap();
        write(vault.path(), &second.notes).unwrap();
        let text = std::fs::read_to_string(&note).unwrap();
        assert!(text.contains("the first turn"), "{text}");
        assert!(!text.contains("the deleted turn"), "{text}");
    }
}
