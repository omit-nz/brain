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

use std::fmt;

use anyhow::Context;

pub use render::{Rendered, conversation, export_memory, memory};
pub(crate) use render::{id_of, note};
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

/// What an export holds: its conversations, and the memory text it carries, when it does.
pub struct Export {
    pub conversations: Vec<Conversation>,
    pub memory: Option<String>,
    /// The latest time the memory file gives its memory, when it gives one.
    pub memory_at: Option<i64>,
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
        memory_at: None,
        unread: 0,
    };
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
                export.conversations.extend(c);
                export.unread += unread;
            })
        } else {
            claude::memory(&f.bytes).map(|m| {
                if let Some((text, at)) = m {
                    export.memory = Some(text);
                    export.memory_at = at;
                }
            })
        };
        parsed.with_context(|| f.name.clone())?;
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
