//! Notes from what an AI provider holds about a person: its data export, and the saved memories
//! the person copies out of its settings page. The same input gives the same files, byte for
//! byte, so a second import finds nothing to write. No network, no model.

mod chatgpt;
mod claude;
mod gemini;
mod read;
mod render;
mod run;
mod write;

use std::collections::HashMap;
use std::fmt;

use anyhow::Context;

use render::export_memory_rel;
pub use render::{Rendered, conversation, export_memory, memory};
pub(crate) use render::{id_of, note, sha};
pub use run::run;
pub use write::Outcome;
pub(crate) use write::{write, write_keeping};

/// Who provided the export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    ChatGpt,
    Claude,
    Gemini,
}

impl Provider {
    /// The folder name and file prefix.
    pub fn slug(self) -> &'static str {
        match self {
            Provider::ChatGpt => "chatgpt",
            Provider::Claude => "claude",
            Provider::Gemini => "gemini",
        }
    }

    /// What the provider calls its assistant, as a note names who spoke.
    pub fn assistant(self) -> &'static str {
        match self {
            Provider::ChatGpt => "ChatGPT",
            Provider::Claude => "Claude",
            Provider::Gemini => "Gemini",
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.assistant())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    You,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub who: Who,
    pub text: String,
}

/// One conversation as a provider's export holds it. Times are seconds since 1970, UTC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    /// The provider's own id for it; what the note's name and id come from.
    pub id: String,
    pub title: String,
    pub started: Option<i64>,
    pub updated: Option<i64>,
    pub messages: Vec<Message>,
    /// Kinds of message part or role the export held that brain does not know, one entry for each
    /// part left out, so the summary can say what was not read.
    pub unknown: Vec<String>,
}

/// The memory text an export carries.
pub struct Memory {
    pub text: String,
    /// When the memory file says it last changed, else the time of the latest conversation in the
    /// same export. With neither the note has no date, and then it never replaces one that has.
    pub at: Option<i64>,
}

/// What an export holds: its conversations, and the memory it carries, when it does.
pub struct Export {
    pub conversations: Vec<Conversation>,
    /// The latest, when a folder of several exports holds several.
    pub memory: Option<Memory>,
    /// The memory files whose words differ from `memory`'s and were left for it.
    pub memories_left: Vec<String>,
    /// Records of Gemini's activity that hold no prompt brain could read.
    pub unread: usize,
}

/// Everything in the export at `path`.
fn parse_export(provider: Provider, path: &std::path::Path) -> anyhow::Result<Export> {
    let is_conversations = match provider {
        Provider::ChatGpt => chatgpt::is_conversations,
        Provider::Claude => claude::is_conversations,
        Provider::Gemini => gemini::is_activity,
    };
    let found = read::files(path, |n| {
        is_conversations(n) || claude_memory(provider, n) || gemini_html(provider, n)
    })?;
    if found.iter().any(|f| gemini_html(provider, &f.name))
        && !found.iter().any(|f| is_conversations(&f.name))
    {
        anyhow::bail!(
            "{} holds Gemini activity as HTML only; export it again from Google Takeout with My Activity set to JSON",
            path.display()
        );
    }
    let mut export = Export {
        conversations: Vec::new(),
        memory: None,
        memories_left: Vec::new(),
        unread: 0,
    };
    // An export's files sit in one folder, so the folder tells apart several unzipped side by side.
    let mut memories: Vec<(String, Memory)> = Vec::new();
    let mut latest: HashMap<String, Option<i64>> = HashMap::new();
    for f in found {
        if gemini_html(provider, &f.name) {
            continue;
        }
        let parsed = if is_conversations(&f.name) {
            match provider {
                Provider::ChatGpt => chatgpt::parse(&f.bytes).map(|c| (c, 0)),
                Provider::Claude => claude::parse(&f.bytes).map(|c| (c, 0)),
                Provider::Gemini => gemini::parse_counting(&f.bytes),
            }
            .map(|(c, unread)| {
                let last = c.iter().filter_map(|c| c.updated.max(c.started)).max();
                let at = latest.entry(read::folder(&f.name).into()).or_default();
                *at = last.max(*at);
                export.conversations.extend(c);
                export.unread += unread;
            })
        } else {
            claude::memory(&f.bytes).map(|m| {
                if let Some((text, at)) = m {
                    memories.push((f.name.clone(), Memory { text, at }));
                }
            })
        };
        parsed.with_context(|| f.name.clone())?;
    }
    for (name, m) in &mut memories {
        m.at = m.at.or(latest.get(read::folder(name)).copied().flatten());
    }
    // A stable sort, so of equal times the one read last is taken. No date sorts first.
    memories.sort_by_key(|(_, m)| m.at);
    if let Some((_, taken)) = memories.pop() {
        export.memories_left = memories
            .into_iter()
            .filter(|(_, m)| m.text != taken.text)
            .map(|(name, _)| name)
            .collect();
        export.memory = Some(taken);
    }
    if export.conversations.is_empty() && export.memory.is_none() {
        anyhow::bail!("{} holds no {provider} conversations", path.display());
    }
    Ok(export)
}

fn claude_memory(provider: Provider, name: &str) -> bool {
    provider == Provider::Claude && claude::is_memories(name)
}

fn gemini_html(provider: Provider, name: &str) -> bool {
    provider == Provider::Gemini && gemini::is_html_activity(name)
}
