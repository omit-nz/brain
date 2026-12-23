//! A line of each tool's session file as the record the rest of the reading takes, so what is
//! left out for a key, tombstoned or skipped is decided in one place for all of them. Only the
//! words said are taken: never a tool's input or output, thinking, or what a tool injected.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Message, Record};

/// How one session file's lines are read, with what a line needs from those before it.
pub struct Lines(Format);

enum Format {
    ClaudeCode,
    Codex(Codex),
    Antigravity(Antigravity),
}

/// What every record of a file of Codex's or Antigravity's carries.
struct Session {
    tool: &'static str,
    id: String,
    folder: Option<String>,
    /// One an agent started, not the person.
    agent: bool,
}

struct Codex {
    session: Session,
    named: bool,
    /// Whether a message was read, after which the events say nothing new.
    said: bool,
    /// The events' messages, taken when the file holds no other: `None` a line too long to read.
    events: Vec<Option<Record>>,
}

struct Antigravity {
    session: Session,
    begun: bool,
}

impl Lines {
    pub fn claude_code() -> Lines {
        Lines(Format::ClaudeCode)
    }

    /// A Codex rollout, under `name` until its first line says its id.
    pub fn codex(name: String) -> Lines {
        Lines(Format::Codex(Codex {
            session: Session {
                tool: brain_index::sessions::CODEX,
                id: name,
                folder: None,
                agent: false,
            },
            named: false,
            said: false,
            events: Vec::new(),
        }))
    }

    /// An Antigravity transcript, in `folder` where Antigravity records one.
    pub fn antigravity(conversation: String, folder: Option<String>) -> Lines {
        Lines(Format::Antigravity(Antigravity {
            session: Session {
                tool: brain_index::sessions::ANTIGRAVITY,
                id: conversation,
                folder,
                agent: false,
            },
            begun: false,
        }))
    }

    /// The record `line` holds, if it holds one.
    pub(super) fn line(&mut self, line: &[u8], each: &mut impl FnMut(Option<Record>)) {
        if let Format::ClaudeCode = self.0 {
            if let Ok(record) = serde_json::from_slice::<Record>(line) {
                each(Some(record));
            }
            return;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        match &mut self.0 {
            Format::ClaudeCode => {}
            Format::Codex(codex) => codex.line(line, &value, each),
            Format::Antigravity(agy) => agy.line(line, &value, each),
        }
    }

    /// A line too long to read.
    pub(super) fn passed_over(&mut self, each: &mut impl FnMut(Option<Record>)) {
        match &mut self.0 {
            Format::Codex(codex) if !codex.said => codex.events.push(None),
            _ => each(None),
        }
    }

    /// What was held until the whole file was read.
    pub(super) fn end(self, each: &mut impl FnMut(Option<Record>)) {
        if let Format::Codex(codex) = self.0 {
            codex.events.into_iter().for_each(each);
        }
    }
}

impl Session {
    /// A record of `line`, `kind` being who said `text`. Its id is the line's own digest, which
    /// a copy of the session carries too, and it is never one the person is known to have typed.
    fn record(&self, line: &[u8], kind: &str, at: &Value, text: String) -> Record {
        let digest: String = Sha256::digest(line.trim_ascii_end())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Record {
            kind: kind.to_string(),
            uuid: Some(format!("{}:{digest}", self.tool)),
            session_id: Some(self.id.clone()),
            timestamp: at.as_str().map(str::to_string),
            cwd: self.folder.clone(),
            is_sidechain: self.agent,
            turn_origin: Value::from(self.tool),
            message: Some(Message {
                content: Value::from(text),
                stop_reason: None,
            }),
            ..Record::default()
        }
    }
}

impl Codex {
    fn line(&mut self, line: &[u8], value: &Value, each: &mut impl FnMut(Option<Record>)) {
        let payload = &value["payload"];
        let kind = payload["type"].as_str().unwrap_or_default();
        let at = &value["timestamp"];
        match value["type"].as_str().unwrap_or_default() {
            // A fork holds its parent's too: the first is this session's own.
            "session_meta" if !self.named => {
                self.named = true;
                if let Some(id) = payload["id"].as_str() {
                    self.session.id = id.to_string();
                }
                self.session.folder = payload["cwd"].as_str().map(str::to_string);
                self.session.agent = !payload["source"]["subagent"].is_null()
                    || payload["thread_source"] == "subagent";
            }
            "turn_context" => {
                if let Some(folder) = payload["cwd"].as_str() {
                    self.session.folder = Some(folder.to_string());
                }
            }
            "response_item" if kind == "message" => {
                let role = payload["role"].as_str().unwrap_or_default();
                if !matches!(role, "user" | "assistant") {
                    return;
                }
                let text = payload["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| {
                        matches!(
                            b["type"].as_str(),
                            Some("input_text" | "output_text" | "text")
                        )
                    })
                    .filter_map(|b| b["text"].as_str())
                    .filter(|text| role == "assistant" || !added(text))
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    return;
                }
                self.said = true;
                self.events.clear();
                each(Some(self.session.record(line, role, at, text)));
            }
            "event_msg" if !self.said => {
                let role = match kind {
                    "user_message" => "user",
                    "agent_message" => "assistant",
                    _ => return,
                };
                if let Some(text) = payload["message"].as_str() {
                    let record = self.session.record(line, role, at, text.to_string());
                    self.events.push(Some(record));
                }
            }
            _ => {}
        }
    }
}

/// Whether a block of a user message is what Codex put there: the instructions file, or one
/// element wrapping the whole block, as its context blocks are written.
fn added(text: &str) -> bool {
    let text = text.trim();
    if text.starts_with("# AGENTS.md instructions") {
        return true;
    }
    let Some((name, _)) = text.strip_prefix('<').and_then(|t| t.split_once('>')) else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
        && text.ends_with(&format!("</{name}>"))
}

impl Antigravity {
    fn line(&mut self, line: &[u8], value: &Value, each: &mut impl FnMut(Option<Record>)) {
        let source = value["source"].as_str().unwrap_or_default();
        let person = source == "USER_EXPLICIT";
        let opens = !std::mem::replace(&mut self.begun, true);
        // A conversation another agent started opens with no word of the person's.
        if opens {
            self.session.agent = !person;
        }
        // An agent is briefed by a system message, a prompt nobody typed: what it says back is
        // kept with no question. One that comes later is passed over, as it comes mid answer.
        let briefing = opens && value["type"] == "SYSTEM_MESSAGE";
        // Every other row of the model's is what a tool gave back.
        if !person && !briefing && !(source == "MODEL" && value["type"] == "PLANNER_RESPONSE") {
            return;
        }
        let content = value["content"].as_str().unwrap_or_default();
        let (text, around) = match person {
            true => request(content),
            false => (content.to_string(), String::new()),
        };
        if self.session.folder.is_none() {
            self.session.folder = named_folder(&around).or_else(|| used_folder(value));
        }
        let kind = if person || briefing {
            "user"
        } else {
            "assistant"
        };
        let mut record = self.session.record(line, kind, &value["created_at"], text);
        if briefing {
            record.turn_origin = Value::from("system");
        }
        each(Some(record));
    }
}

/// What the person asked, and what Antigravity wrote around it.
fn request(content: &str) -> (String, String) {
    const OPEN: &str = "<USER_REQUEST>";
    const CLOSE: &str = "</USER_REQUEST>";
    let found = content.find(OPEN).and_then(|open| {
        let close = content
            .rfind(CLOSE)
            .filter(|close| *close >= open + OPEN.len())?;
        let asked = content[open + OPEN.len()..close].trim().to_string();
        let around = format!("{}\n{}", &content[..open], &content[close + CLOSE.len()..]);
        Some((asked, around))
    });
    found.unwrap_or_else(|| (content.to_string(), String::new()))
}

/// The folder Antigravity's note beside a request names.
fn named_folder(around: &str) -> Option<String> {
    let mut lines = around.lines().map(str::trim);
    while let Some(line) = lines.next() {
        let named = match line.strip_prefix("Command Working Directory:") {
            Some(rest) => Some(rest.trim()),
            None if line == "Active Workspaces:" => lines.next().and_then(|l| l.strip_prefix("- ")),
            None => None,
        };
        if let Some(folder) = named.filter(|f| absolute(f)) {
            return Some(folder.to_string());
        }
    }
    None
}

/// The first path a tool was given. Antigravity writes an argument as JSON of its own.
fn used_folder(value: &Value) -> Option<String> {
    let calls = value["tool_calls"].as_array()?;
    calls
        .iter()
        .flat_map(|call| [&call["args"]["Cwd"], &call["args"]["Path"]])
        .filter_map(Value::as_str)
        .map(|arg| serde_json::from_str(arg).unwrap_or_else(|_| arg.to_string()))
        .find(|path| absolute(path))
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') || Path::new(path).is_absolute()
}

#[cfg(test)]
mod tests {
    use brain_index::sessions::Parsed;
    use serde_json::json;

    use super::super::parse;
    use super::*;

    const CODEX: &str = include_str!("../../../tests/fixtures/sessions/codex-rollout.jsonl");
    const ANTIGRAVITY: &str =
        include_str!("../../../tests/fixtures/sessions/antigravity-transcript.jsonl");

    fn filled(fixture: &str) -> String {
        fixture
            .replace("__CWD__", "/work/kiln")
            .replace("__ID__", "c1")
            .replace("__AT__", "2026-11-20T01:02:03.000Z")
            .replace("__KEY__", &"q7".repeat(6))
    }

    fn read(text: &str, lines: Lines) -> Parsed {
        parse(text.as_bytes(), lines, false, false).unwrap()
    }

    fn texts(read: &Parsed) -> Vec<&str> {
        read.exchanges.iter().map(|e| e.text.as_str()).collect()
    }

    #[test]
    fn a_codex_rollout_gives_only_what_was_said() {
        let out = read(&filled(CODEX), Lines::codex("rollout-x".into()));
        assert_eq!(
            texts(&out),
            [
                "where is the celadon glaze\n\non the top shelf",
                "how do I log in to the kiln"
            ]
        );
        assert_eq!(out.withheld, 1);
        let first = &out.exchanges[0];
        assert_eq!(first.session, "c1");
        assert_eq!(first.cwd.as_deref(), Some("/work/kiln"));
        assert_eq!(first.title.as_deref(), Some("where is the celadon glaze"));
        assert!(!first.typed && !first.agent);
        assert_eq!(first.records.len(), 2);
    }

    /// A rollout with no message item is read from its events; one with both is read once.
    #[test]
    fn a_codex_rollout_of_events_alone_is_read_from_them() {
        let events: String = filled(CODEX)
            .lines()
            .filter(|l| !l.contains("\"response_item\""))
            .map(|l| format!("{l}\n"))
            .collect();
        let out = read(&events, Lines::codex("rollout-x".into()));
        assert_eq!(
            texts(&out),
            ["where is the celadon glaze\n\non the top shelf"]
        );
    }

    #[test]
    fn a_rollout_with_no_meta_takes_its_name() {
        let (_, rest) = CODEX.split_once('\n').unwrap();
        let out = read(&filled(rest), Lines::codex("rollout-x".into()));
        assert_eq!(out.exchanges[0].session, "rollout-x");
    }

    #[test]
    fn only_a_block_wrapped_whole_is_what_codex_added() {
        for text in [
            "<environment_context>\n x\n</environment_context>",
            "<turn_aborted>x</turn_aborted>",
            "# AGENTS.md instructions for /work\n\nx",
        ] {
            assert!(added(text), "{text}");
        }
        for text in [
            "what does <turn_aborted> mean",
            "<b>bold</b> and then a question",
            "<2>x</2>",
            "< a > b",
        ] {
            assert!(!added(text), "{text}");
        }
    }

    #[test]
    fn an_antigravity_transcript_gives_only_what_was_said() {
        let out = read(&filled(ANTIGRAVITY), Lines::antigravity("a1".into(), None));
        assert_eq!(
            texts(&out),
            [
                "where is the tenmoku glaze\n\non the bottom shelf",
                "how do I log in to the wheel"
            ]
        );
        assert_eq!(out.withheld, 1);
        let first = &out.exchanges[0];
        assert_eq!(first.session, "a1");
        // No folder is recorded, so the first path a tool was given stands for it.
        assert_eq!(first.cwd.as_deref(), Some("/work/kiln/shelf.md"));
        assert!(!first.typed && !first.agent);
    }

    /// Its conversation's agent is briefed by the system, so what it said back has no question.
    #[test]
    fn a_conversation_the_system_opened_is_an_agents() {
        let (_, rest) = ANTIGRAVITY.split_once('\n').unwrap();
        let briefed = json!({
            "source": "SYSTEM", "type": "SYSTEM_MESSAGE",
            "created_at": "2026-11-20T01:02:03Z", "content": "you are a subagent"
        });
        let text = format!("{briefed}\n{}", filled(rest));
        let lines = || Lines::antigravity("a1".into(), None);
        assert!(read(&text, lines()).exchanges.is_empty());
        let out = parse(text.as_bytes(), lines(), true, false).unwrap();
        assert_eq!(
            texts(&out),
            ["on the bottom shelf", "how do I log in to the wheel"]
        );
        assert!(out.exchanges.iter().all(|e| e.agent && e.title.is_none()));
    }

    #[test]
    fn a_recorded_folder_outranks_every_guess() {
        let lines = Lines::antigravity("a1".into(), Some("/work/loom".into()));
        let out = read(&filled(ANTIGRAVITY), lines);
        assert_eq!(out.exchanges[0].cwd.as_deref(), Some("/work/loom"));
    }

    #[test]
    fn a_folder_named_beside_the_request_is_taken() {
        for note in [
            "Active Workspaces:\n- /work/loom",
            "Command Working Directory: /work/loom",
        ] {
            let asked = json!({
                "source": "USER_EXPLICIT", "type": "USER_INPUT",
                "created_at": "2026-11-20T01:02:03Z",
                "content": format!(
                    "<USER_REQUEST>\nthe glaze\n</USER_REQUEST>\n\
                     <ADDITIONAL_METADATA>\n{note}\n</ADDITIONAL_METADATA>"
                ),
            });
            let out = read(&format!("{asked}\n"), Lines::antigravity("a1".into(), None));
            assert_eq!(
                out.exchanges[0].cwd.as_deref(),
                Some("/work/loom"),
                "{note}"
            );
            assert_eq!(texts(&out), ["the glaze"]);
        }
    }
}
