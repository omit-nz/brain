//! `brain import <provider>`: read the export and the pasted memory, write the notes, say what
//! happened, and have the index read them.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::{Context, bail};
use brain_index::Index;
use brain_note::floor::{Floor, Tier, floors_enabled};
use brain_note::{Split, Vault, kept_from_ai, rel_key};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;

use crate::cli::plural;
use crate::config::Config;
use crate::daemon::{self, writer_lock};
use crate::floor_cmd;
use crate::out::terminal;

use super::{Conversation, Outcome, Provider, Rendered, conversation, memory, parse_export, write};

pub struct Made {
    pub notes: Vec<Rendered>,
    pub conversations: usize,
    pub unread: usize,
    /// What the export held that brain does not know, with how many times.
    pub unknown: BTreeMap<String, usize>,
    /// The conversations and kinds above that come of conversations tagged `no-ai`, which only the
    /// person is told of.
    tagged: usize,
    tagged_unknown: BTreeMap<String, usize>,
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
    let mut tagged = 0;
    let mut tagged_unknown: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(file) = file {
        let mut by_id: BTreeMap<String, Conversation> = BTreeMap::new();
        let export = parse_export(provider, file)?;
        // What the person pasted is the memory note; the export's own only fills in when they
        // pasted none.
        if pasted.is_none()
            && let Some(text) = &export.memory
        {
            out.push(memory(provider, text, me)?);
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
        count = by_id.len();
        for c in by_id.values() {
            let notes = conversation(provider, c, me)?;
            let kept = notes.iter().any(says_no_ai);
            tagged += usize::from(kept);
            for k in &c.unknown {
                *unknown.entry(k.clone()).or_default() += 1;
                if kept {
                    *tagged_unknown.entry(k.clone()).or_default() += 1;
                }
            }
            out.extend(notes);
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
        tagged,
        tagged_unknown,
    })
}

fn says_no_ai(note: &Rendered) -> bool {
    kept_from_ai(&Split::parse(&note.text))
}

pub fn summary(provider: Provider, made: &Made, o: &Outcome) -> String {
    let conversations = made.conversations;
    let mut lines = vec![format!(
        "{provider}: {} read; {} new, {} updated, {} unchanged",
        plural(conversations, "conversation"),
        o.new.len(),
        o.updated.len(),
        o.unchanged.len()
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
    let kept: Vec<String> = o.kept.iter().chain(&o.left_kept).cloned().collect();
    for (heading, list) in [
        ("left as you changed them:", &kept),
        (
            "not copied, they look like they hold a key or password:",
            &o.withheld,
        ),
        ("tagged no-ai, as their conversation now is:", &o.tagged),
    ] {
        if !list.is_empty() {
            lines.push(heading.into());
            lines.extend(list.iter().map(|p| format!("  {p}")));
        }
    }
    lines.join("\n")
}

/// `made` and `o` as anyone but the person is told them: with no note tagged `no-ai` named or
/// counted, whether its file says so now or the note as written did, nor one that cannot be read,
/// and nothing of a tagged conversation.
fn untagged(root: &Path, made: &mut Made, mut o: Outcome) -> Outcome {
    made.conversations -= made.tagged;
    for (kind, n) in &made.tagged_unknown {
        if let Some(all) = made.unknown.get_mut(kind) {
            *all -= n;
        }
    }
    made.unknown.retain(|_, n| *n > 0);
    let written_tagged: HashSet<String> = (made.notes.iter())
        .filter(|n| says_no_ai(n))
        .map(|n| rel_key(&n.rel))
        .collect();
    let open = |k: &String| !written_tagged.contains(k) && !brain_index::file_tagged(&root.join(k));
    for list in [
        &mut o.new,
        &mut o.updated,
        &mut o.unchanged,
        &mut o.kept,
        &mut o.withheld,
    ] {
        list.retain(open);
    }
    // Each is a note of a conversation that now says `no-ai`, whatever its file says by now.
    o.tagged.clear();
    // An untagged note the person wrote in, of a conversation that now says `no-ai`: its file
    // does not say the tag, so it is dropped whole.
    o.left_kept.clear();
    o
}

pub fn run(
    dirs: &Dirs,
    provider: Provider,
    file: Option<&Path>,
    pasted: Option<&Path>,
    person: bool,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let mut made = notes(provider, file, pasted, &config.me)?;
    let lock = Lock::try_acquire(&writer_lock(dirs))?;
    // The floor is in place before the first note, so no note of the history is ever open.
    let folder = format!("ai-history/{}", provider.slug());
    let floor = if floors_enabled() {
        let index = match lock {
            Some(_) => daemon::writer_index(dirs, &vault, SystemClock.now())?,
            None => Index::open_as_owner(&dirs.data)?,
        };
        index.check(&vault.root)?;
        let wish = Floor {
            tier: Some(Tier::Consumer),
            providers: Some(vec![provider.caller().into()]),
            ..Floor::default()
        };
        let given = floor_cmd::give(&index, &vault, &folder, wish)?;
        // Stricter than the open folder it was, so it asks nothing of the person. Accepted before
        // the notes, so an import that fails on one leaves no floor waiting for them.
        if let Some(floor) = &given {
            index
                .accept_given(&vault, &folder, floor)
                .with_context(|| {
                    format!(
                        "nothing is imported: the floor of {folder} is written and not accepted, so \
                         it reads as yours alone until you run `brain floor accept {folder}`"
                    )
                })?;
        }
        given
    } else {
        None
    };
    let mut outcome = write(&vault.root, &made.notes)?;
    if !person {
        outcome = untagged(&vault.root, &mut made, outcome);
    }
    println!("{}\n", terminal(&summary(provider, &made, &outcome)));
    let now = SystemClock.now();
    match lock {
        Some(_) => {
            let r = daemon::writer_index(dirs, &vault, now)
                .and_then(|mut ix| ix.reindex(&vault, now))?;
            daemon::forget(dirs, &r, now);
        }
        None => println!("brain's daemon will index them"),
    }
    if floor.is_some() {
        println!(
            "{folder} is read only by {}'s tools, and by you at a terminal.",
            provider.caller()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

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
    fn pasted_memory_wins_over_the_exports_and_a_bad_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            "memories.json",
            br#"[{"conversations_memory":"from the export"}]"#,
        );
        put(dir.path(), "conversations.json", b"[]");
        let pasted = put(dir.path(), "pasted.txt", b"from the person");
        let made = notes(Provider::Claude, Some(dir.path()), Some(&pasted), "me").unwrap();
        assert_eq!(made.notes.len(), 1);
        assert!(made.notes[0].text.contains("from the person"));
        assert!(!made.notes[0].text.contains("from the export"));

        let bad = put(dir.path(), "bad.txt", b"\xff\xfe");
        assert!(notes(Provider::ChatGpt, None, Some(&bad), "me").is_err());
        let empty = put(dir.path(), "empty.txt", b"  \n");
        assert!(notes(Provider::ChatGpt, None, Some(&empty), "me").is_err());
    }
}
