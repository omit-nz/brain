//! One session file to exchanges: a question the person asked and what was answered. Only the
//! words said are taken, never a tool's input or output, and a turn that looks like it holds a
//! key is left out before anything is cut from it.

use std::collections::HashMap;
use std::io::{BufRead, Read};

use brain_index::sessions::{Exchange, Parsed};
use brain_note::holds_secret;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

/// A line past this, as one holding a pasted image, is passed over.
const LINE_BYTES: u64 = 4 * 1024 * 1024;

const TITLE_CHARS: usize = 80;

/// What Claude Code puts in a user turn that nobody typed.
const WRAPPERS: [&str; 7] = [
    "task-notification",
    "command-name",
    "command-message",
    "command-args",
    "bash-input",
    "bash-stdout",
    "local-command-stdout",
];

/// What Claude Code writes where a person stopped it.
const INTERRUPTED: &str = "[Request interrupted by user";

/// The fields of a record brain reads; every other one, and every other type, is passed over.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    uuid: Option<String>,
    session_id: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    is_meta: bool,
    is_sidechain: bool,
    is_compact_summary: bool,
    message: Option<Message>,
    custom_title: Option<String>,
    ai_title: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Value,
}

/// An exchange still gathering its answer.
struct Open {
    exchange: Exchange,
    parts: Vec<String>,
}

#[derive(Default)]
struct Reading {
    /// The exchange open for the person and the one open for an agent.
    open: [Option<Open>; 2],
    out: Parsed,
    /// Each session's first folder and branch, for records that name none.
    first: HashMap<String, (Option<String>, Option<String>)>,
    /// Each session's titles by rank: first turn, the model's, the person's.
    titles: Vec<(String, [Option<String>; 3])>,
}

pub fn parse(mut lines: impl BufRead, agents: bool, nested: bool) -> std::io::Result<Parsed> {
    let mut reading = Reading::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut lines)
            .take(LINE_BYTES + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            break;
        }
        if line.len() as u64 > LINE_BYTES && !line.ends_with(b"\n") {
            lines.skip_until(b'\n')?;
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Record>(&line) else {
            continue;
        };
        reading.take(record, agents, nested);
    }
    Ok(reading.finish(nested))
}

impl Reading {
    fn titles(&mut self, session: &str) -> &mut [Option<String>; 3] {
        let at = match self.titles.iter().position(|(s, _)| s == session) {
            Some(at) => at,
            None => {
                self.titles.push((session.to_string(), Default::default()));
                self.titles.len() - 1
            }
        };
        &mut self.titles[at].1
    }

    fn take(&mut self, record: Record, agents: bool, nested: bool) {
        let Some(session) = record.session_id else {
            return;
        };
        let named = match record.kind.as_str() {
            "custom-title" => Some((2, record.custom_title)),
            "ai-title" => Some((1, record.ai_title)),
            _ => None,
        };
        if let Some((rank, title)) = named {
            // A title that looks like it holds a key is dropped, and an earlier one with it.
            self.titles(&session)[rank] = title.filter(|t| !holds_secret(t));
            return;
        }
        let user = match record.kind.as_str() {
            "user" => true,
            "assistant" => false,
            _ => return,
        };
        let first = self.first.entry(session.clone()).or_default();
        first.0 = first.0.take().or_else(|| record.cwd.clone());
        first.1 = first.1.take().or_else(|| record.git_branch.clone());
        let agent = nested || record.is_sidechain;
        if record.is_meta || record.is_compact_summary || (agent && !agents) {
            return;
        }
        let (Some(uuid), Some(at), Some(message)) = (record.uuid, record.timestamp, record.message)
        else {
            return;
        };
        let Ok(at) = at.parse::<Timestamp>() else {
            return;
        };
        let text = without(&words(&message.content), "system-reminder", true);
        let text = text.trim();
        if text.is_empty() || (user && injected(text)) {
            return;
        }
        let slot = usize::from(agent);
        if user {
            self.close(slot);
        }
        if holds_secret(text) {
            self.out.withheld += 1;
            return;
        }
        if user {
            self.open[slot] = Some(Open {
                parts: vec![text.to_string()],
                exchange: Exchange {
                    records: vec![uuid.clone()],
                    uuid,
                    session,
                    cwd: record.cwd,
                    branch: record.git_branch,
                    at,
                    agent,
                    text: String::new(),
                },
            });
        } else if let Some(open) = &mut self.open[slot] {
            open.parts.push(text.to_string());
            open.exchange.records.push(uuid);
        }
    }

    /// Ends the open exchange. What passed turn by turn is tested again joined, the way a name
    /// and its value in two records would sit.
    fn close(&mut self, slot: usize) {
        let Some(Open {
            mut exchange,
            parts,
        }) = self.open[slot].take()
        else {
            return;
        };
        exchange.text = parts.join("\n\n");
        if holds_secret(&exchange.text) || holds_secret(&parts.join("\n")) {
            self.out.withheld += 1;
            return;
        }
        self.out.exchanges.push(exchange);
    }

    fn finish(mut self, nested: bool) -> Parsed {
        self.close(0);
        self.close(1);
        for exchange in &mut self.out.exchanges {
            if let Some((cwd, branch)) = self.first.get(&exchange.session) {
                exchange.cwd = exchange.cwd.take().or_else(|| cwd.clone());
                exchange.branch = exchange.branch.take().or_else(|| branch.clone());
            }
        }
        // A nested file is an agent's: nothing in it names the person's session.
        if nested {
            return self.out;
        }
        let first_turns: Vec<(String, String)> = self
            .out
            .exchanges
            .iter()
            .filter(|e| !e.agent)
            .map(|e| {
                let turn = e.text.split("\n\n").next().unwrap_or_default();
                (e.session.clone(), turn.to_string())
            })
            .collect();
        for (session, turn) in first_turns {
            let titles = self.titles(&session);
            if titles[0].is_none() {
                titles[0] = Some(turn);
            }
        }
        for (session, titles) in self.titles {
            let best = (0u8..3)
                .rev()
                .find_map(|rank| titles[usize::from(rank)].as_ref().map(|t| (t, rank)));
            if let Some((title, rank)) = best {
                let words = title.split_whitespace().collect::<Vec<_>>().join(" ");
                let cut: String = words.chars().take(TITLE_CHARS).collect();
                if !cut.is_empty() {
                    self.out.titles.push((session, cut, rank));
                }
            }
        }
        self.out
    }
}

/// The words of a message: its string, or its text blocks. Never a tool's input or result,
/// thinking, or an image.
fn words(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `text` without every `<name>` element; one left open takes the rest with it when `rest` says
/// so, and is otherwise words that mention it.
fn without(text: &str, name: &str, rest: bool) -> String {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = String::new();
    let mut left = text;
    let mut from = 0;
    while let Some(found) = left[from..].find(&open).map(|i| i + from) {
        // `<name` must end there: `<command-name-x` is another word.
        let tag = left[found + open.len()..].starts_with(['>', ' ', '\n']);
        if !tag {
            from = found + open.len();
            continue;
        }
        match left[found..].find(&close) {
            Some(end) => {
                out.push_str(&left[..found]);
                left = &left[found + end + close.len()..];
                from = 0;
            }
            None if rest => {
                out.push_str(&left[..found]);
                return out;
            }
            None => break,
        }
    }
    out.push_str(left);
    out
}

/// Whether a user turn is only what Claude Code put there.
fn injected(text: &str) -> bool {
    if text.starts_with(INTERRUPTED) && text.ends_with(']') {
        return true;
    }
    let left = WRAPPERS
        .iter()
        .fold(text.to_string(), |left, name| without(&left, name, false));
    left.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use brain_index::sessions::Exchange;
    use serde_json::{Value, json};

    use super::*;

    const AT: &str = "2026-11-20T01:02:03.000Z";

    fn record(kind: &str, uuid: &str, content: Value) -> Value {
        json!({
            "type": kind, "uuid": uuid, "sessionId": "s1", "timestamp": AT,
            "cwd": "/work/kiln", "gitBranch": "main", "isSidechain": false,
            "message": {"role": kind, "content": content}
        })
    }

    fn user(uuid: &str, text: &str) -> Value {
        record("user", uuid, json!(text))
    }

    fn said(uuid: &str, text: &str) -> Value {
        record("assistant", uuid, json!([{"type": "text", "text": text}]))
    }

    fn with(mut record: Value, key: &str, value: Value) -> Value {
        record[key] = value;
        record
    }

    fn file(records: &[Value]) -> String {
        records.iter().map(|r| format!("{r}\n")).collect()
    }

    fn read(records: &[Value]) -> Parsed {
        parse(file(records).as_bytes(), false, false).unwrap()
    }

    fn texts(read: &Parsed) -> Vec<&str> {
        read.exchanges.iter().map(|e| e.text.as_str()).collect()
    }

    /// A value only the rule's keyword form takes, built here so none sits in the source.
    fn key() -> String {
        "q7".repeat(6)
    }

    #[test]
    fn only_user_and_assistant_text_is_indexed() {
        let assistant = record(
            "assistant",
            "a1",
            json!([
                {"type": "thinking", "thinking": "private thought"},
                {"type": "text", "text": "on the top shelf"},
                {"type": "tool_use", "name": "Bash", "input": {"command": "tool input"}},
                {"type": "server_tool_use", "input": "server input"},
            ]),
        );
        let question = record(
            "user",
            "u1",
            json!([
                {"type": "text", "text": "where is the glaze?"},
                {"type": "image", "source": "image bytes"},
                {"type": "tool_result", "content": "tool output"},
            ]),
        );
        let mut other = user("x1", "attached words");
        other["type"] = json!("attachment");
        let mut system = user("x2", "system words");
        system["type"] = json!("system");
        let out = read(&[question, other, system, assistant]);
        assert_eq!(texts(&out), ["where is the glaze?\n\non the top shelf"]);
        let first = Exchange {
            uuid: "u1".into(),
            records: vec!["u1".into(), "a1".into()],
            session: "s1".into(),
            cwd: Some("/work/kiln".into()),
            branch: Some("main".into()),
            at: AT.parse().unwrap(),
            agent: false,
            text: texts(&out)[0].to_string(),
        };
        assert_eq!(out.exchanges, [first]);
        assert_eq!(out.withheld, 0);
    }

    #[test]
    fn a_meta_or_sidechain_record_is_skipped_by_default() {
        let records = [
            user("u1", "a real question"),
            with(
                user("m1", "a message from another session"),
                "isMeta",
                json!(true),
            ),
            with(
                user("c1", "the conversation so far"),
                "isCompactSummary",
                json!(true),
            ),
            with(
                user("s1", "an agent's briefing"),
                "isSidechain",
                json!(true),
            ),
            with(said("s2", "an agent's reply"), "isSidechain", json!(true)),
            said("a1", "the real answer"),
        ];
        let out = read(&records);
        assert_eq!(texts(&out), ["a real question\n\nthe real answer"]);
        let all = parse(file(&records).as_bytes(), true, false).unwrap();
        let mut got: Vec<_> = all
            .exchanges
            .iter()
            .map(|e| (e.agent, e.text.as_str()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                (false, "a real question\n\nthe real answer"),
                (true, "an agent's briefing\n\nan agent's reply"),
            ]
        );
    }

    #[test]
    fn a_tool_result_does_not_end_an_exchange() {
        let result = record(
            "user",
            "t1",
            json!([{"type": "tool_result", "content": "ok"}]),
        );
        let out = read(&[
            user("u1", "fire it"),
            said("a1", "starting"),
            result,
            said("a2", "done"),
        ]);
        assert_eq!(texts(&out), ["fire it\n\nstarting\n\ndone"]);
    }

    #[test]
    fn a_system_reminder_inside_a_turn_is_dropped() {
        let out = read(&[
            user(
                "u1",
                "keep <system-reminder>not this\n</system-reminder>that",
            ),
            said("a1", "yes<system-reminder>nor this</system-reminder>"),
            user("u2", "and <system-reminder>left open, all the rest"),
            user("u3", "<system-reminder>only this</system-reminder>"),
            said("a2", "more"),
            user("u4", "the <system-reminders> element"),
        ]);
        assert_eq!(
            texts(&out),
            [
                "keep that\n\nyes",
                "and\n\nmore",
                "the <system-reminders> element"
            ]
        );
    }

    #[test]
    fn an_injected_wrapper_is_not_a_turn() {
        let wrapped = [
            "<command-name>/brain</command-name>\n<command-message>brain</command-message> \
             <command-args></command-args>",
            "<task-notification>\n<status>done</status>\n</task-notification>",
            "<bash-input>ls</bash-input>",
            "<bash-stdout>a b</bash-stdout><local-command-stdout>c</local-command-stdout>",
            "[Request interrupted by user]",
            "[Request interrupted by user for tool use]",
        ];
        let mut records = vec![user("u1", "the question")];
        records.extend(
            wrapped
                .iter()
                .enumerate()
                .map(|(i, w)| user(&format!("w{i}"), w)),
        );
        records.push(said("a1", "the answer"));
        records.push(user("u2", "what does <bash-input> mean here"));
        let out = read(&records);
        assert_eq!(
            texts(&out),
            [
                "the question\n\nthe answer",
                "what does <bash-input> mean here"
            ]
        );
    }

    #[test]
    fn a_turn_that_looks_like_a_key_is_never_stored() {
        // The key straddles where a title is cut.
        let straddling = format!("{} password={}", "a".repeat(66), key());
        let out = read(&[
            user("u1", &straddling),
            user("u2", "a clean question"),
            said("a1", &format!("it is password={}", key())),
            said("a2", "a clean answer"),
        ]);
        assert_eq!(texts(&out), ["a clean question\n\na clean answer"]);
        assert_eq!(out.withheld, 2);
        assert_eq!(out.titles, [("s1".into(), "a clean question".into(), 0)]);
    }

    #[test]
    fn a_withheld_question_takes_its_answer_with_it() {
        let out = read(&[
            user("u1", "first"),
            said("a1", "one"),
            user("u2", &format!("use password={}", key())),
            said("a2", "an answer that speaks of it"),
            user("u3", "third"),
        ]);
        assert_eq!(texts(&out), ["first\n\none", "third"]);
        assert_eq!(out.withheld, 1);
    }

    #[test]
    fn a_key_split_over_two_records_is_never_stored() {
        let out = read(&[
            user("u1", "what do I type?"),
            said("a1", "the password:"),
            said("a2", &key()),
        ]);
        assert!(out.exchanges.is_empty(), "{:?}", texts(&out));
        assert_eq!(out.withheld, 1);
        assert!(out.titles.is_empty(), "{:?}", out.titles);
    }

    #[test]
    fn a_malformed_line_skips_that_line_only() {
        let mut text = file(&[user("u1", "before")]);
        text.push_str("{not json\n\n[1,2]\n{\"type\":\"user\"}\n");
        text.push_str(&file(&[said("a1", "after")]));
        let out = parse(text.as_bytes(), false, false).unwrap();
        assert_eq!(texts(&out), ["before\n\nafter"]);
    }

    #[test]
    fn an_oversized_line_is_dropped_and_the_rest_read() {
        let huge = "word ".repeat(1024 * 1024);
        let out = read(&[user("u1", "before"), said("a1", &huge), said("a2", "after")]);
        assert_eq!(texts(&out), ["before\n\nafter"]);
        // No part of a line past the cap is read as a record, though its tail could pass for one.
        let tail = format!(
            "{}{}\n",
            " ".repeat(LINE_BYTES as usize + 1),
            user("u9", "tail")
        );
        let text = tail + &file(&[user("u1", "next line")]);
        let out = parse(text.as_bytes(), false, false).unwrap();
        assert_eq!(texts(&out), ["next line"]);
    }

    #[test]
    fn the_named_title_wins_over_the_made_one() {
        let made = |t: &str| json!({"type": "ai-title", "aiTitle": t, "sessionId": "s1"});
        let named = |t: &str| json!({"type": "custom-title", "customTitle": t, "sessionId": "s1"});
        let title = |records: &[Value]| read(records).titles;
        let one = |text: &str, rank: u8| vec![("s1".to_string(), text.to_string(), rank)];
        let q = user("u1", &format!("first   line\n{}", "é".repeat(100)));
        let cut = format!("first line {}", "é".repeat(69));
        assert_eq!(title(std::slice::from_ref(&q)), one(&cut, 0));
        assert_eq!(title(&[q.clone(), made("old"), made("new")]), one("new", 1));
        assert_eq!(
            title(&[q.clone(), named("mine"), made("new"), named("mine now")]),
            one("mine now", 2)
        );
        // A title that looks like it holds a key gives way to none of it.
        let keyed = format!("password={}", key());
        assert_eq!(
            title(&[q.clone(), named(&keyed), made("new")]),
            one("new", 1)
        );
    }

    #[test]
    fn the_first_folder_and_branch_fill_the_rest() {
        let mut bare = user("u1", "asked before any folder was named");
        bare.as_object_mut().unwrap().remove("cwd");
        bare.as_object_mut().unwrap().remove("gitBranch");
        let out = read(&[bare, said("a1", "answered")]);
        assert_eq!(out.exchanges[0].cwd.as_deref(), Some("/work/kiln"));
        assert_eq!(out.exchanges[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_nested_file_is_all_agent() {
        let records = [user("u1", "look at the shelf"), said("a1", "looked")];
        let out = parse(file(&records).as_bytes(), true, true).unwrap();
        assert_eq!(out.exchanges.len(), 1);
        assert!(out.exchanges[0].agent);
        assert!(out.titles.is_empty(), "{:?}", out.titles);
        let unticked = parse(file(&records).as_bytes(), false, true).unwrap();
        assert!(unticked.exchanges.is_empty());
        // Nothing in it names the person's session, whether said or titled.
        let named = json!({"type": "custom-title", "customTitle": "Briefing", "sessionId": "s1"});
        let out = parse(file(&[named, records[0].clone()]).as_bytes(), true, true).unwrap();
        assert!(out.titles.is_empty(), "{:?}", out.titles);
        let mut aside = records[0].clone();
        aside["isSidechain"] = json!(true);
        let out = parse(file(&[aside]).as_bytes(), true, false).unwrap();
        assert!(out.titles.is_empty(), "{:?}", out.titles);
    }
}
