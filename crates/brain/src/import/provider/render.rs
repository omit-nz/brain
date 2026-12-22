//! The note a conversation or a memory list becomes. Pure: the text and the path depend on the
//! input alone, never on the clock, the time zone or the machine.

use std::path::{Path, PathBuf};

use brain_note::{Frontmatter, Kind, Split};
use sha2::{Digest, Sha256};

use super::{Conversation, Provider, Who};

/// Under the note size brain reads (2 MiB), with room for the head.
const PART_BYTES: usize = 1_500_000;

/// The line in a note's frontmatter that holds the hash of its body as brain wrote it. A note
/// whose body no longer hashes to it was edited by the person and is left alone.
pub(super) const MADE: &str = "import_hash";

/// What the note for an export's own memory is called, after the provider.
const EXPORT_MEMORY: &str = "export-memory";

#[derive(Debug, PartialEq, Eq)]
pub struct Rendered {
    pub rel: PathBuf,
    /// Where the first note of its conversation goes: `rel` itself unless this is a later part.
    pub first: PathBuf,
    pub text: String,
}

#[cfg(test)]
thread_local! {
    /// How many times this thread hashed a note, so a test can say none is hashed twice.
    pub(super) static HASHED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub(super) fn sha(bytes: &[u8]) -> String {
    #[cfg(test)]
    HASHED.set(HASHED.get() + 1);
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A note's id that the same provider id always gives, so a second import never gives a copy a
/// new one and no index has to write into it.
fn id_of(seed: &str) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let bytes: [u8; 16] = digest[..16].try_into().expect("sha256 is 32 bytes");
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// A UTC day, so the same export reads the same on any machine.
fn day(secs: i64) -> Option<String> {
    let at = jiff::Timestamp::from_second(secs).ok()?;
    Some(at.to_zoned(jiff::tz::TimeZone::UTC).date().to_string())
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        "Untitled".into()
    } else {
        line
    }
}

fn note(id: &str, fields: &[(&str, &str)], me: &str, body: &str) -> anyhow::Result<String> {
    let mut fm = Frontmatter::new_with("id", id, "\n").map_err(|_| anyhow::anyhow!("id"))?;
    for (k, v) in fields {
        fm.set(k, v).map_err(|_| anyhow::anyhow!("{k}"))?;
    }
    fm.set("visibility", "private")
        .and_then(|()| fm.set("owner", me))
        .map_err(|_| anyhow::anyhow!("frontmatter"))?;
    let made = Split {
        bom: false,
        fm: Ok(Some(fm)),
        body,
    }
    .render();
    // The hash covers the whole note as written, so a line the person adds anywhere counts.
    let mut split = Split::parse(&made);
    let hash = sha(made.as_bytes());
    let Ok(Some(fm)) = split.fm.as_mut() else {
        unreachable!("just written")
    };
    fm.set(MADE, &hash)
        .map_err(|_| anyhow::anyhow!("frontmatter"))?;
    Ok(split.render())
}

/// Where part `n` of the conversation whose first note is `first` goes.
fn part_rel(first: &Path, n: usize) -> PathBuf {
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    first.with_file_name(format!("{stem}-{n}.md"))
}

/// The first note of the conversation `rel` would be a later part of, and which part, by its name
/// alone. The first note is part 1 and has no number.
pub(super) fn first_of(rel: &Path) -> Option<(PathBuf, usize)> {
    let (stem, n) = rel.file_stem()?.to_str()?.rsplit_once('-')?;
    let n = n.parse().ok().filter(|n| *n >= 2)?;
    let first = rel.with_file_name(format!("{stem}.md"));
    (part_rel(&first, n) == rel).then_some((first, n))
}

/// Cuts `text` into pieces of at most `max` bytes, at a line end when there is one.
fn pieces(text: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let mut cut = max;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if let Some(nl) = rest[..cut].rfind('\n') {
            cut = nl + 1;
        }
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out.push(rest);
    out
}

/// The notes one conversation becomes: one, or several when it is longer than a note may be.
pub fn conversation(
    provider: Provider,
    c: &Conversation,
    me: &str,
) -> anyhow::Result<Vec<Rendered>> {
    conversation_in_parts(provider, c, me, PART_BYTES)
}

pub(super) fn conversation_in_parts(
    provider: Provider,
    c: &Conversation,
    me: &str,
    max: usize,
) -> anyhow::Result<Vec<Rendered>> {
    let title = one_line(&c.title);
    let seed = format!("{}\0{}", provider.slug(), c.id);
    let digest = sha(seed.as_bytes());
    let started = c.started.and_then(day);
    let first = PathBuf::from("ai-history")
        .join(provider.slug())
        .join(format!(
            "{}-{}.md",
            started.as_deref().unwrap_or("undated"),
            &digest[..16]
        ));
    let mut turns = String::new();
    for m in &c.messages {
        let who = match m.who {
            Who::You => "You",
            Who::Assistant => provider.assistant(),
        };
        turns.push_str(&format!("**{who}**\n\n{}\n\n", m.text.trim()));
    }
    let parts = pieces(&turns, max);
    let count = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(i, part)| {
            let n = i + 1;
            let shown = if count == 1 {
                title.clone()
            } else {
                format!("{title} (part {n} of {count})")
            };
            let mut fields = vec![
                ("title", shown.as_str()),
                ("kind", Kind::History.as_str()),
                ("source", provider.slug()),
            ];
            let updated = c.updated.and_then(day);
            if let Some(d) = started.as_deref() {
                fields.push(("date", d));
            }
            if let Some(d) = updated.as_deref() {
                fields.push(("modified", d));
            }
            let body = if n == 1 {
                format!("# {shown}\n\n{part}")
            } else {
                format!("# {shown}\n\n(continued)\n\n{part}")
            };
            let (rel, id) = if n == 1 {
                (first.clone(), id_of(&seed))
            } else {
                (part_rel(&first, n), id_of(&format!("{seed}\0{n}")))
            };
            Ok(Rendered {
                rel,
                first: first.clone(),
                text: note(&id, &fields, me, &body)?,
            })
        })
        .collect()
}

/// The note for the memories and custom instructions a person copied from `provider`'s settings,
/// as they pasted them.
pub fn memory(provider: Provider, pasted: &str, me: &str) -> anyhow::Result<Rendered> {
    let title = format!("{} memory and instructions", provider.assistant());
    memory_note(
        provider,
        "memory",
        &title,
        "copied from its settings page",
        pasted,
        None,
        me,
    )
}

/// The note for the memory `provider`'s own export carries. Its own file and id, so a later
/// export never writes over the words the person pasted. `at` is the time the export itself
/// gives, so an older export leaves the memory a newer one wrote.
pub fn export_memory(
    provider: Provider,
    text: &str,
    at: Option<i64>,
    me: &str,
) -> anyhow::Result<Rendered> {
    let title = format!("{} memory from its export", provider.assistant());
    memory_note(
        provider,
        EXPORT_MEMORY,
        &title,
        "as its data export holds it",
        text,
        at,
        me,
    )
}

fn memory_rel(provider: Provider, name: &str) -> PathBuf {
    PathBuf::from("ai-history")
        .join(provider.slug())
        .join(format!("{}-{name}.md", provider.slug()))
}

/// Where the note for the memory `provider`'s own export carries goes.
pub fn export_memory_rel(provider: Provider) -> PathBuf {
    memory_rel(provider, EXPORT_MEMORY)
}

fn memory_note(
    provider: Provider,
    name: &str,
    title: &str,
    from: &str,
    text: &str,
    at: Option<i64>,
    me: &str,
) -> anyhow::Result<Rendered> {
    let body = format!(
        "# {title}\n\nWhat {} keeps about this person, {from}.\n\n{}\n",
        provider.assistant(),
        text.trim()
    );
    let id = id_of(&format!("{}\0{name}", provider.slug()));
    let modified = at.and_then(day);
    let mut fields = vec![
        ("title", title),
        ("kind", Kind::Knowledge.as_str()),
        ("source", provider.slug()),
    ];
    if let Some(d) = modified.as_deref() {
        fields.push(("modified", d));
    }
    let rel = memory_rel(provider, name);
    Ok(Rendered {
        first: rel.clone(),
        rel,
        text: note(&id, &fields, me, &body)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::provider::Message;

    fn convo() -> Conversation {
        Conversation {
            id: "abc-123".into(),
            title: "Trip\nplan".into(),
            started: Some(1_767_225_600), // 2026-01-01 00:00:00 UTC
            updated: Some(1_767_312_000),
            unknown: Vec::new(),
            messages: vec![
                Message {
                    who: Who::You,
                    text: "where to?".into(),
                },
                Message {
                    who: Who::Assistant,
                    text: "Lisbon.".into(),
                },
            ],
        }
    }

    #[test]
    fn a_conversation_reads_the_same_every_time() {
        let a = conversation(Provider::ChatGpt, &convo(), "me").unwrap();
        let b = conversation(Provider::ChatGpt, &convo(), "me").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 1);
        let text = &a[0].text;
        assert!(text.contains("title: Trip plan\n"), "{text}");
        assert!(text.contains("date: 2026-01-01\n"), "{text}");
        assert!(text.contains("modified: 2026-01-02\n"), "{text}");
        assert!(text.contains("visibility: private\n"), "{text}");
        assert!(
            text.contains("**You**\n\nwhere to?\n\n**ChatGPT**\n\nLisbon.\n"),
            "{text}"
        );
        assert!(brain_note::rel_key(&a[0].rel).starts_with("ai-history/chatgpt/2026-01-01-"));
    }

    #[test]
    fn a_renamed_conversation_keeps_its_file_and_id() {
        let mut renamed = convo();
        renamed.title = "Other".into();
        let a = conversation(Provider::Claude, &convo(), "me").unwrap();
        let b = conversation(Provider::Claude, &renamed, "me").unwrap();
        assert_eq!(a[0].rel, b[0].rel);
        let id = |r: &Rendered| r.text.lines().nth(1).unwrap().to_string();
        assert_eq!(id(&a[0]), id(&b[0]));
    }

    #[test]
    fn two_providers_never_share_a_file_or_an_id() {
        let a = conversation(Provider::ChatGpt, &convo(), "me").unwrap();
        let b = conversation(Provider::Claude, &convo(), "me").unwrap();
        assert_ne!(a[0].rel, b[0].rel);
        assert_ne!(a[0].text.lines().nth(1), b[0].text.lines().nth(1));
    }

    #[test]
    fn a_long_conversation_becomes_parts_that_each_fit_a_note() {
        let mut c = convo();
        c.messages = (0..40)
            .map(|i| Message {
                who: Who::You,
                text: format!("line {i} {}", "x".repeat(100)),
            })
            .collect();
        let parts = conversation_in_parts(Provider::ChatGpt, &c, "me", 1000).unwrap();
        assert!(parts.len() > 2);
        let rels: std::collections::HashSet<_> = parts.iter().map(|p| &p.rel).collect();
        assert_eq!(rels.len(), parts.len());
        assert!(
            parts[1]
                .text
                .contains(&format!("(part 2 of {})", parts.len()))
        );
        let all: String = parts.iter().map(|p| p.text.as_str()).collect();
        for i in 0..40 {
            assert!(all.contains(&format!("line {i} ")), "lost line {i}");
        }
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        let text = "é".repeat(10);
        for part in pieces(&text, 5) {
            assert!(part.chars().all(|c| c == 'é'));
        }
    }

    #[test]
    fn the_memory_note_carries_the_pasted_words_as_they_are() {
        let m = memory(
            Provider::ChatGpt,
            "  likes short reports\n- uses NZ spelling\n",
            "me",
        )
        .unwrap();
        assert_eq!(m.rel, PathBuf::from("ai-history/chatgpt/chatgpt-memory.md"));
        assert!(
            m.text.contains("likes short reports\n- uses NZ spelling\n"),
            "{}",
            m.text
        );
        assert_eq!(
            m,
            memory(
                Provider::ChatGpt,
                "  likes short reports\n- uses NZ spelling\n",
                "me"
            )
            .unwrap()
        );
    }

    #[test]
    fn a_later_part_is_numbered_from_two() {
        let named = |n: &str| first_of(Path::new(&format!("ai-history/chatgpt/x-{n}.md")));
        for n in ["0", "1", "02", "two"] {
            assert!(named(n).is_none(), "{n}");
        }
        for n in ["2", "10"] {
            assert!(named(n).is_some(), "{n}");
        }
    }
}
