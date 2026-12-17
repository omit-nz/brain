//! Where each AI tool keeps its session files, which of them are there, and whose session each
//! is. Every file is read in place and none is written.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::is_link;
use jiff::Timestamp;
use rusqlite::OptionalExtension;
use serde_json::Value;

use super::parse::{LINE_BYTES, Lines};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    ClaudeCode,
    Codex,
    Antigravity,
}

/// One folder of one tool's session files.
pub struct TranscriptSource {
    tool: Tool,
    pub root: PathBuf,
}

impl TranscriptSource {
    pub fn claude_code(root: PathBuf) -> TranscriptSource {
        TranscriptSource {
            tool: Tool::ClaudeCode,
            root,
        }
    }
}

/// A session file, as it was when listed.
pub struct SessionFile<'a> {
    source: &'a TranscriptSource,
    pub path: PathBuf,
    /// Its size and the time it last changed, in nanoseconds.
    pub state: (u64, i64),
    /// One of an agent's, under a session's own folder.
    pub nested: bool,
}

const CLAUDE_CODE: &str = ".claude/projects";
const CODEX: &str = ".codex/sessions";
const ANTIGRAVITY: &str = ".gemini/antigravity-cli/brain";

/// The three folders, under the home folder, every consumer tool's sessions are read from.
pub const DEFAULT_ROOTS: [&str; 3] = [CLAUDE_CODE, CODEX, ANTIGRAVITY];

/// Every folder session files are read from: Claude Code's, whether or not it is there yet, and
/// Codex's and Antigravity's where they are. No variable that moves a tool's folder is read.
pub fn sources() -> anyhow::Result<Vec<TranscriptSource>> {
    let home = std::env::home_dir().context("this computer names no home folder")?;
    let mut found = vec![TranscriptSource::claude_code(home.join(CLAUDE_CODE))];
    found.extend(
        [(Tool::Codex, CODEX), (Tool::Antigravity, ANTIGRAVITY)]
            .into_iter()
            .map(|(tool, folder)| TranscriptSource {
                tool,
                root: home.join(folder),
            })
            .filter(|source| source.root.is_dir()),
    );
    Ok(found)
}

/// Every session file of `sources`. A link below a source's folder is passed over. A folder that
/// cannot be listed is put in `failed`.
///
/// Claude Code keeps `<project>/<session>.jsonl`, and with `agents` every file under
/// `<project>/<session>/` is read too. Codex keeps rollouts at any depth. Antigravity keeps
/// `<conversation>/.system_generated/logs/transcript.jsonl`.
pub fn listed<'a>(
    sources: &'a [TranscriptSource],
    agents: bool,
    failed: &mut Vec<(PathBuf, String)>,
) -> Vec<SessionFile<'a>> {
    let mut files = Vec::new();
    for source in sources {
        // Folders still to look in, with how deep each is: 0 the source's own.
        let mut folders = vec![(source.root.clone(), 0)];
        while let Some((folder, depth)) = folders.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(e) if e.kind() == ErrorKind::NotFound && depth == 0 => continue,
                Err(e) => {
                    failed.push((folder, e.to_string()));
                    continue;
                }
            };
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if is_link(&path) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let name = entry.file_name();
                let jsonl = path.extension().is_some_and(|e| e == "jsonl");
                let (enter, take) = match source.tool {
                    Tool::ClaudeCode => (depth == 0 || agents, depth > 0 && jsonl),
                    Tool::Codex => (true, jsonl),
                    Tool::Antigravity => (
                        depth == 0
                            || (depth == 1 && name == ".system_generated")
                            || (depth == 2 && name == "logs"),
                        depth == 3 && name == "transcript.jsonl",
                    ),
                };
                if meta.is_dir() {
                    if enter {
                        folders.push((path, depth + 1));
                    }
                } else if take {
                    let Some(modified) = meta
                        .modified()
                        .ok()
                        .and_then(|m| Timestamp::try_from(m).ok())
                    else {
                        continue;
                    };
                    files.push(SessionFile {
                        source,
                        path,
                        state: (meta.len(), modified.as_nanosecond() as i64),
                        nested: source.tool == Tool::ClaudeCode && depth > 1,
                    });
                }
            }
        }
    }
    files
}

impl SessionFile<'_> {
    /// The folder of sessions the file was found under.
    pub fn root(&self) -> &Path {
        &self.source.root
    }

    /// The session the file belongs to, its own file or one of its agents'.
    pub fn session(&self) -> Option<String> {
        let below = |at: usize| {
            let rel = self.path.strip_prefix(&self.source.root).ok()?;
            rel.components().nth(at)?.as_os_str().to_str()
        };
        match self.source.tool {
            Tool::ClaudeCode => {
                let name = below(1)?;
                Some(name.strip_suffix(".jsonl").unwrap_or(name).to_string())
            }
            Tool::Antigravity => below(0).map(str::to_string),
            Tool::Codex => codex_id(&self.path).or_else(|| stem(&self.path)),
        }
    }

    /// How the file's lines are read.
    pub fn lines(&self) -> anyhow::Result<Lines> {
        Ok(match self.source.tool {
            Tool::ClaudeCode => Lines::claude_code(),
            Tool::Codex => Lines::codex(stem(&self.path).unwrap_or_default()),
            Tool::Antigravity => {
                let conversation = self.session().unwrap_or_default();
                let folder = recorded_folder(&self.source.root, &conversation)?;
                Lines::antigravity(conversation, folder)
            }
        })
    }
}

fn stem(path: &Path) -> Option<String> {
    path.file_stem()?.to_str().map(str::to_string)
}

/// The id a rollout's first line gives its session.
fn codex_id(path: &Path) -> Option<String> {
    let mut line = String::new();
    BufReader::new(fs::File::open(path).ok()?.take(LINE_BYTES))
        .read_line(&mut line)
        .ok()?;
    let first: Value = serde_json::from_str(&line).ok()?;
    first["payload"]["id"].as_str().map(str::to_string)
}

/// The folder Antigravity's own record gives a conversation, `None` where it keeps no record of
/// it. A record that cannot be read is an error: a folder guessed in its place could read past
/// one the person left out.
fn recorded_folder(root: &Path, conversation: &str) -> anyhow::Result<Option<String>> {
    let path = root.with_file_name("conversation_summaries.db");
    let read = || -> anyhow::Result<Option<String>> {
        let Some(db) = brain_index::db::open_read_only(&path)? else {
            return Ok(None);
        };
        let uris: Option<String> = db
            .query_row(
                "SELECT workspace_uris FROM conversation_summaries WHERE conversation_id = ?1",
                [conversation],
                |r| r.get(0),
            )
            .optional()?;
        let Some(uris) = uris.filter(|u| !u.is_empty()) else {
            return Ok(None);
        };
        let Some(first) = serde_json::from_str::<Vec<String>>(&uris)?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let folder = folder_of(&first).with_context(|| format!("{first} names no folder"))?;
        Ok(Some(folder))
    };
    read().with_context(|| format!("reading {}", path.display()))
}

/// The folder a `file://` URI names, percent decoded: `file:///C:/a` is `C:/a`, and one with a
/// host is that share.
fn folder_of(uri: &str) -> Option<String> {
    let mut rest = uri.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(rest.len());
    while let Some((&byte, after)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| after.split_at_checked(2))
            .flatten()
            .and_then(|(hex, left)| {
                let hex = std::str::from_utf8(hex).ok()?;
                Some((u8::from_str_radix(hex, 16).ok()?, left))
            });
        let (byte, left) = escaped.unwrap_or((byte, after));
        bytes.push(byte);
        rest = left;
    }
    let path = String::from_utf8(bytes).ok()?;
    Some(match path.strip_prefix('/') {
        Some(drive) if drive.get(1..2) == Some(":") => drive.to_string(),
        Some(_) => path,
        None => format!("//{path}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_uri_names_its_folder() {
        for (uri, folder) in [
            ("file:///work/kiln", "/work/kiln"),
            (
                "file:///work/my%20kiln/caf%C3%A9",
                "/work/my kiln/caf\u{e9}",
            ),
            ("file:///work/100%/a%zz", "/work/100%/a%zz"),
            ("file:///C:/Work/kiln", "C:/Work/kiln"),
            ("file:///c%3A/Work/kiln", "c:/Work/kiln"),
            ("file://shed/kiln", "//shed/kiln"),
        ] {
            assert_eq!(folder_of(uri).as_deref(), Some(folder), "{uri}");
        }
        assert_eq!(folder_of("untitled:one"), None);
    }
}
