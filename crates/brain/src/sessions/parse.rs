//! One session file to exchanges: a question the person asked and what was answered, or what was
//! said back to a prompt nobody typed. Only the words said are taken, never a tool's input or
//! output, and a turn that looks like it holds a key is left out before anything is cut from it.

mod format;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, Read};

use brain_index::sessions::{Exchange, Parsed};
use brain_note::{holds_secret, holds_secret_as_written};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

pub use format::Lines;

/// A line past this, as one holding a pasted image, is passed over.
pub const LINE_BYTES: u64 = 4 * 1024 * 1024;

const TITLE_CHARS: usize = 80;

/// What Claude Code puts in a user turn that nobody typed.
const WRAPPERS: [&str; 8] = [
    "task-notification",
    "command-name",
    "command-message",
    "command-args",
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "local-command-stdout",
];

/// How another session's message opens, in records old enough to name no origin.
const PEER: [&str; 3] = [
    "<teammate-message ",
    "<teammate-message>",
    "Another Claude session sent a message:",
];

/// What Claude Code writes where a person stopped it.
const INTERRUPTED: &str = "[Request interrupted by user";

/// Where a turn came from, when it was nobody typing.
const UNTYPED: [&str; 4] = ["peer", "scheduled", "system", "task_notification"];

/// Where a turn the person sent came from, and how they sent it. Lists of what counts, so an
/// origin or a source added later is nobody's until it is added here.
const HUMAN: &str = "human";
const SENT: [&str; 3] = ["typed", "queued", "suggestion_accepted"];
const TERMINAL: &str = "cli";

/// How an assistant's record says its turn is over.
const ENDED: [&str; 2] = ["end_turn", "stop_sequence"];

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
    // Read as whatever they hold: one in a shape not known here leaves the turn untyped, where
    // a typed field would drop the record and its words.
    turn_origin: Value,
    turn_position: Value,
    prompt_source: Value,
    entrypoint: Value,
    message: Option<Message>,
    custom_title: Option<String>,
    ai_title: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Value,
    #[serde(default)]
    stop_reason: Option<String>,
}

/// An exchange still gathering what is said.
struct Open {
    exchange: Exchange,
    parts: Vec<String>,
    /// Whether its first part is a question the person typed.
    asked: bool,
}

/// What the next thing an assistant says belongs to.
#[derive(Default)]
enum Slot {
    /// Nothing: no prompt yet, or the question was left out and its answer goes with it.
    #[default]
    Nothing,
    /// A prompt nobody typed: the first reply starts an exchange with no question.
    Unasked,
    Open(Box<Open>),
}

#[derive(Default)]
struct Reading {
    /// The person's and an agent's: where replies go, and whether the turn has ended.
    open: [Slot; 2],
    ended: [bool; 2],
    out: Parsed,
    /// Each session's first folder and branch, for records that name none.
    first: HashMap<String, (Option<String>, Option<String>)>,
    /// The sessions whose first question has been met.
    begun: HashSet<String>,
    /// Each session's names: the model's, the person's.
    titles: Vec<(String, [Option<String>; 2])>,
}

pub fn parse(
    lines: impl BufRead,
    format: Lines,
    agents: bool,
    nested: bool,
) -> std::io::Result<Parsed> {
    let mut reading = Reading::default();
    reading.out.agents = agents;
    records(lines, format, |record| match record {
        Some(record) => reading.take(record, agents, nested),
        None => reading.passed_over(),
    })?;
    Ok(reading.finish(nested))
}

/// The ids of the user and assistant records that `taken` takes, by when each was said and in
/// what folder, added to `ids`.
pub fn record_ids(
    lines: impl BufRead,
    format: Lines,
    taken: impl Fn(Option<Timestamp>, Option<&str>) -> bool,
    ids: &mut BTreeSet<String>,
) -> std::io::Result<()> {
    let mut folder: Option<String> = None;
    records(lines, format, |record| {
        let Some(record) = record else {
            return;
        };
        folder = folder.take().or_else(|| record.cwd.clone());
        if !matches!(record.kind.as_str(), "user" | "assistant") {
            return;
        }
        let at = record.timestamp.and_then(|at| at.parse().ok());
        if let Some(uuid) = record.uuid
            && taken(at, record.cwd.as_deref().or(folder.as_deref()))
        {
            ids.insert(uuid);
        }
    })
}

/// Each record of a session file in turn; `None` for a line too long to read.
fn records(
    mut lines: impl BufRead,
    mut format: Lines,
    mut each: impl FnMut(Option<Record>),
) -> std::io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut lines)
            .take(LINE_BYTES + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            format.end(&mut each);
            return Ok(());
        }
        if line.len() as u64 > LINE_BYTES && !line.ends_with(b"\n") {
            lines.skip_until(b'\n')?;
            format.passed_over(&mut each);
            continue;
        }
        format.line(&line, &mut each);
    }
}

impl Reading {
    /// A line passed over may have been a question, so what follows is not the answer to the one
    /// before it. A question already left out keeps its answer out.
    fn passed_over(&mut self) {
        for slot in 0..self.open.len() {
            if matches!(self.open[slot], Slot::Open(_)) {
                self.close(slot);
                self.open[slot] = Slot::Unasked;
            }
        }
    }

    fn titles(&mut self, session: &str) -> &mut [Option<String>; 2] {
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
            "custom-title" => Some((1, record.custom_title)),
            "ai-title" => Some((0, record.ai_title)),
            _ => None,
        };
        if let Some((by, title)) = named {
            // A title that looks like it holds a key is dropped, and an earlier one with it.
            self.titles(&session)[by] = title.and_then(|t| title_of(&t));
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
        if agent && !agents {
            return;
        }
        let (Some(uuid), Some(at), Some(message)) = (record.uuid, record.timestamp, record.message)
        else {
            return;
        };
        let Ok(at) = at.parse::<Timestamp>() else {
            return;
        };
        // Before anything is left out: a session said this whether or not its words are kept.
        let heard = self.out.heard.entry(session.clone()).or_insert(at);
        *heard = at.max(*heard);
        let slot = usize::from(agent);
        // Said whether or not the record holds words.
        if let Some(reason) = message.stop_reason.as_deref().filter(|_| !user) {
            self.ended[slot] = ENDED.contains(&reason);
        }
        let added = record.is_meta || record.is_compact_summary;
        if added && !user {
            return;
        }
        let text = without(&words(&message.content), "system-reminder", true);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let mut typed = false;
        if user {
            let origin = record.turn_origin.as_str();
            let origin = origin.or_else(|| record.turn_origin["kind"].as_str());
            let nobody = match origin {
                Some(origin) => UNTYPED.contains(&origin),
                None => PEER.iter().any(|opening| text.starts_with(opening)),
            };
            let added = added || injected(text);
            // What is added in the middle of an answer starts nothing.
            if nobody || (added && self.ended[slot]) {
                self.close(slot);
                self.open[slot] = Slot::Unasked;
                return;
            }
            if added {
                return;
            }
            self.close(slot);
            self.ended[slot] = false;
            let human = match origin {
                Some(origin) => origin == HUMAN,
                None => {
                    let is = |field: &Value, known: &[&str]| {
                        field.is_null() || field.as_str().is_some_and(|s| known.contains(&s))
                    };
                    is(&record.prompt_source, &SENT) && is(&record.entrypoint, &[TERMINAL])
                }
            };
            // The prompt a session starts with is pasted by what started it as often as typed.
            let first = !agent && self.begun.insert(session.clone());
            // Which prompt of its session the turn is, counted from 1; one given on the command
            // line is 0.
            let position = &record.turn_position;
            let launch = match position.get("promptIndex") {
                Some(index) if !index.is_null() => index.as_u64().is_none_or(|i| i <= 1),
                _ => first || !(position.is_null() || position.is_object()),
            };
            typed = human && !agent && !launch;
        }
        // One turn is read as written. A name and a value a blank line apart are left to the
        // joined exchange, which then goes whole: dropping only this turn would keep a later one
        // that repeats the value.
        if holds_secret_as_written(text) {
            self.out.withheld += 1;
            return;
        }
        match &mut self.open[slot] {
            Slot::Open(open) if !user => {
                open.parts.push(text.to_string());
                open.exchange.until = open.exchange.until.max(at);
                open.exchange.records.push(uuid);
            }
            Slot::Nothing if !user => {}
            // A typed question, or the first reply to a prompt nobody typed.
            slot => {
                *slot = Slot::Open(Box::new(Open {
                    parts: vec![text.to_string()],
                    asked: user,
                    exchange: Exchange {
                        records: vec![uuid.clone()],
                        uuid,
                        session,
                        cwd: record.cwd,
                        branch: record.git_branch,
                        at,
                        until: at,
                        agent,
                        typed,
                        text: String::new(),
                        title: None,
                    },
                }));
            }
        }
    }

    /// Ends the open exchange. What passed turn by turn is tested again joined, the way a name
    /// and its value in two records would sit.
    fn close(&mut self, slot: usize) {
        let Slot::Open(open) = std::mem::take(&mut self.open[slot]) else {
            return;
        };
        let Open {
            mut exchange,
            parts,
            asked,
        } = *open;
        exchange.text = parts.join("\n\n");
        if holds_secret(&exchange.text) {
            self.out.withheld += 1;
            return;
        }
        if asked && !exchange.agent {
            exchange.title = title_of(&parts[0]);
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
        for (session, [model, person]) in self.titles {
            let rank = if person.is_some() { 2 } else { 1 };
            if let Some(title) = person.or(model) {
                self.out.titles.push((session, title, rank));
            }
        }
        self.out
    }
}

/// `text` as a title, on one line and cut, unless it looks like holding a key either way: the
/// rule reads across line breaks only after a name, so joining the lines can show what they hid.
fn title_of(text: &str) -> Option<String> {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if holds_secret(text) || holds_secret(&words) {
        return None;
    }
    let cut: String = words.chars().take(TITLE_CHARS).collect();
    (!cut.is_empty()).then_some(cut)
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
        parse(file(records).as_bytes(), Lines::claude_code(), false, false).unwrap()
    }

    fn texts(read: &Parsed) -> Vec<&str> {
        read.exchanges.iter().map(|e| e.text.as_str()).collect()
    }

    fn titled(read: &Parsed) -> Vec<Option<&str>> {
        read.exchanges.iter().map(|e| e.title.as_deref()).collect()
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
            until: AT.parse().unwrap(),
            agent: false,
            typed: false,
            text: texts(&out)[0].to_string(),
            title: Some("where is the glaze?".into()),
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
        let all = parse(file(&records).as_bytes(), Lines::claude_code(), true, false).unwrap();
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

    /// A record of a turn nobody typed, as `origin` names it.
    fn from(origin: &str, uuid: &str, text: &str) -> Value {
        let mut record = with(user(uuid, text), "turnOrigin", json!(origin));
        record["isMeta"] = json!(origin != "task_notification");
        record
    }

    /// An answer that ended its turn, so whatever comes next starts one.
    fn ended(uuid: &str, text: &str) -> Value {
        let mut record = said(uuid, text);
        record["message"]["stop_reason"] = json!("end_turn");
        record
    }

    #[test]
    fn a_prompt_nobody_typed_closes_the_exchange() {
        let later = "2026-11-22T05:06:07.000Z";
        for prompt in [
            from("peer", "p1", "a message from another session"),
            from("scheduled", "p1", "the morning job"),
            from("system", "p1", "a plugin's prompt"),
            from(
                "task_notification",
                "p1",
                "<task-notification>done</task-notification>",
            ),
            // No origin recorded, after the turn had ended.
            with(user("p1", "a caveat"), "isMeta", json!(true)),
        ] {
            let reply = with(said("a2", "the reply to it"), "timestamp", json!(later));
            let out = read(&[
                user("u1", "the question"),
                ended("a1", "the answer"),
                prompt.clone(),
                reply,
                said("a3", "and more of it"),
            ]);
            assert_eq!(
                texts(&out),
                [
                    "the question\n\nthe answer",
                    "the reply to it\n\nand more of it"
                ],
                "{prompt}"
            );
            let second = &out.exchanges[1];
            assert_eq!(second.uuid, "a2");
            assert_eq!(second.records, ["a2", "a3"]);
            assert_eq!(second.at, later.parse().unwrap());
            assert_eq!(titled(&out), [Some("the question"), None], "{prompt}");
        }
    }

    /// Its origin alone says so, whether or not the turn before it had ended; and a session
    /// nobody typed in takes no title from what was said back.
    #[test]
    fn an_origin_nobody_typed_closes_a_turn_still_open() {
        let out = read(&[
            user("u1", "the question"),
            said("a1", "still answering"),
            with(
                from("system", "p1", "a plugin's prompt"),
                "isMeta",
                json!(false),
            ),
            said("a2", "the reply to it"),
        ]);
        assert_eq!(
            texts(&out),
            ["the question\n\nstill answering", "the reply to it"]
        );
        let out = read(&[
            from("scheduled", "p1", "the morning job"),
            said("a1", "morning report"),
        ]);
        assert_eq!(texts(&out), ["morning report"]);
        assert_eq!(titled(&out), [None]);
    }

    /// Text Claude Code adds in the middle of an answer starts nothing.
    #[test]
    fn what_is_added_mid_answer_closes_nothing() {
        let mut calling = said("a1", "reading the skill");
        calling["message"]["stop_reason"] = json!("tool_use");
        let result = record(
            "user",
            "t1",
            json!([{"type": "tool_result", "content": "ok"}]),
        );
        let added = with(user("m1", "the skill's own text"), "isMeta", json!(true));
        let out = read(&[
            user("u1", "use the skill"),
            calling,
            result,
            added,
            ended("a2", "done"),
        ]);
        assert_eq!(texts(&out), ["use the skill\n\nreading the skill\n\ndone"]);
        // Right after a question, before any reply, though the turn before it had ended.
        let out = read(&[
            user("u0", "first"),
            ended("a0", "one"),
            user("u1", "second"),
            with(user("m1", "context a hook adds"), "isMeta", json!(true)),
            said("a1", "two"),
        ]);
        assert_eq!(texts(&out), ["first\n\none", "second\n\ntwo"]);
    }

    /// An exchange is as late as the last thing said in it.
    #[test]
    fn an_exchange_reaches_its_last_words() {
        let later = "2026-11-23T05:06:07.000Z";
        let out = read(&[
            user("u1", "start the long job"),
            with(said("a1", "finished"), "timestamp", json!(later)),
        ]);
        assert_eq!(out.exchanges[0].at, AT.parse().unwrap());
        assert_eq!(out.exchanges[0].until, later.parse().unwrap());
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
            "<bash-stdout></bash-stdout><bash-stderr>cat: no such file</bash-stderr>",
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
        assert_eq!(titled(&out), [Some("a clean question")]);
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
        let out = parse(text.as_bytes(), Lines::claude_code(), false, false).unwrap();
        assert_eq!(texts(&out), ["before\n\nafter"]);
    }

    #[test]
    fn an_oversized_line_is_dropped_and_the_rest_read() {
        let huge = "word ".repeat(1024 * 1024);
        let out = read(&[user("u1", "before"), said("a1", &huge), said("a2", "after")]);
        assert_eq!(texts(&out), ["before", "after"]);
        // No part of a line past the cap is read as a record, though its tail could pass for one.
        let tail = format!(
            "{}{}\n",
            " ".repeat(LINE_BYTES as usize + 1),
            user("u9", "tail")
        );
        let text = tail + &file(&[user("u1", "next line")]);
        let out = parse(text.as_bytes(), Lines::claude_code(), false, false).unwrap();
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
        assert_eq!(
            titled(&read(std::slice::from_ref(&q))),
            [Some(cut.as_str())]
        );
        assert!(title(std::slice::from_ref(&q)).is_empty());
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

    /// Records with no origin that open as another session's message does were typed by nobody.
    #[test]
    fn a_message_from_another_session_is_never_a_question() {
        for message in [
            "<teammate-message teammate_id=\"lead\">do the glaze</teammate-message>",
            "Another Claude session sent a message:\n<teammate-message>done</teammate-message>\n\
             This came from another session.",
        ] {
            // Whether or not the turn before it had ended, and first in a file.
            let out = read(&[
                user("u1", "the question"),
                said("a1", "still answering"),
                user("p1", message),
                said("a2", "the reply to it"),
            ]);
            assert_eq!(
                texts(&out),
                ["the question\n\nstill answering", "the reply to it"],
                "{message}"
            );
            let out = read(&[user("p1", message), said("a1", "the reply to it")]);
            assert_eq!(texts(&out), ["the reply to it"], "{message}");
            assert!(out.titles.is_empty(), "{:?}", out.titles);
        }
        // One a person typed or quoted is theirs.
        let typed = from("human", "u1", "<teammate-message> what is this tag?");
        let mut typed = typed;
        typed["isMeta"] = json!(false);
        let out = read(&[typed, said("a1", "a tag")]);
        assert_eq!(
            texts(&out),
            ["<teammate-message> what is this tag?\n\na tag"]
        );
    }

    /// A title is its words on one line, and is checked as that.
    #[test]
    fn a_title_is_checked_as_it_is_written() {
        let split = format!("password:\n \n{}", key());
        let named = json!({"type": "ai-title", "aiTitle": split, "sessionId": "s1"});
        let out = read(&[user("u1", "a clean question"), said("a1", "noted"), named]);
        assert_eq!(out.exchanges.len(), 1);
        assert!(out.titles.is_empty(), "{:?}", out.titles);
    }

    /// A line holding only spaces between a name and its value hides neither.
    #[test]
    fn a_key_across_a_blank_line_is_never_stored() {
        for turn in [
            format!("password:\n \n{}", key()),
            format!("password:\n\n\n{}", key()),
        ] {
            let out = read(&[user("u1", &turn), said("a1", "noted")]);
            assert!(out.exchanges.is_empty(), "{:?}", texts(&out));
            assert_eq!(out.withheld, 1);
        }
    }

    /// A name and a value a blank line apart take the whole exchange, not only their turn: a
    /// later reply may repeat the value bare.
    #[test]
    fn a_key_across_a_blank_line_takes_the_exchange_and_every_repeat() {
        let out = read(&[
            user("u1", "kiln login question"),
            said("a1", &format!("password:\n\n{}", key())),
            said("a2", &format!("kiln again, it is {} for admin", key())),
        ]);
        assert!(out.exchanges.is_empty(), "{:?}", texts(&out));
        assert_eq!(out.withheld, 1);
    }

    #[test]
    fn a_key_in_a_bare_fence_takes_the_exchange_and_every_repeat() {
        let fence = "`".repeat(3);
        let out = read(&[
            user("u1", "kiln login question"),
            said("a1", &format!("password:\n{fence}\n{}\n{fence}", key())),
            said("a2", &format!("kiln again, it is {} for admin", key())),
        ]);
        assert!(out.exchanges.is_empty(), "{:?}", texts(&out));
        assert_eq!(out.withheld, 1);
    }

    /// A question too long to read still ends the one before it.
    #[test]
    fn an_oversized_question_files_no_answer_under_the_one_before() {
        let huge = "word ".repeat(1024 * 1024);
        let out = read(&[
            user("u1", "first"),
            said("a1", "one"),
            user("u2", &huge),
            said("a2", "the answer to the long one"),
        ]);
        assert_eq!(texts(&out), ["first\n\none", "the answer to the long one"]);
        // The answer to a question left out for a key stays out past one.
        let out = read(&[
            user("u1", &format!("use password={}", key())),
            user("u2", &huge),
            said("a1", "an answer that speaks of it"),
        ]);
        assert!(out.exchanges.is_empty(), "{:?}", texts(&out));
    }

    /// A question as Claude Code records one: where it came from and which prompt of its
    /// session it is, counted from 1.
    fn prompt(origin: &str, uuid: &str, index: u64) -> Value {
        let mut record = with(user(uuid, "words"), "turnOrigin", json!(origin));
        record["turnPosition"] = json!({"promptIndex": index, "turnIndex": index});
        record
    }

    fn typed(read: &Parsed) -> Vec<(&str, bool)> {
        let exchanges = read.exchanges.iter();
        exchanges.map(|e| (e.uuid.as_str(), e.typed)).collect()
    }

    #[test]
    fn typed_is_only_human_origin() {
        let mut hook = user("h1", "context a hook adds");
        hook["isMeta"] = json!(true);
        let mut agent = prompt("human", "g1", 5);
        agent["isSidechain"] = json!(true);
        let mut by_kind = prompt("human", "u7", 7);
        by_kind["turnOrigin"] = json!({"kind": "human"});
        let mut queued = prompt("human", "u8", 8);
        queued["promptSource"] = json!("queued");
        let records = [
            prompt("human", "u2", 2),
            ended("a2", "answered"),
            from("peer", "p1", "a message from another session"),
            ended("a3", "the reply to it"),
            prompt("sdk", "k1", 4),
            ended("a4", "the reply to a program"),
            // What a watcher on a room wakes the session with.
            from("task_notification", "t1", "a room has a new post"),
            ended("a5", "read it"),
            hook,
            ended("a6", "went on"),
            prompt("made_up_later", "n1", 6),
            ended("a7", "the reply to an origin nobody knows yet"),
            agent,
            with(said("g2", "an agent's reply"), "isSidechain", json!(true)),
            by_kind,
            ended("a8", "answered again"),
            queued,
        ];
        let out = parse(file(&records).as_bytes(), Lines::claude_code(), true, false).unwrap();
        let mut got = typed(&out);
        got.sort();
        assert_eq!(
            got,
            [
                ("a3", false),
                ("a5", false),
                ("a6", false),
                ("g1", false),
                ("k1", false),
                ("n1", false),
                ("u2", true),
                ("u7", true),
                ("u8", true),
            ]
        );
    }

    /// Records old enough to name no origin: typed unless something else says a program sent it.
    #[test]
    fn a_record_with_no_origin_is_typed_only_from_the_terminal() {
        let later = |uuid: &str| {
            let mut record = user(uuid, "words");
            record["turnPosition"] = json!({"promptIndex": 3, "turnIndex": 3});
            record
        };
        let out = read(&[
            later("u1"),
            with(later("u2"), "promptSource", json!("system")),
            with(later("u3"), "entrypoint", json!("sdk-cli")),
            with(later("u4"), "entrypoint", json!("cli")),
            with(later("u5"), "promptSource", json!("typed")),
        ]);
        assert_eq!(
            typed(&out),
            [
                ("u1", true),
                ("u2", false),
                ("u3", false),
                ("u4", true),
                ("u5", true)
            ]
        );
    }

    /// A later Claude Code may write one of these fields in another shape: the record's words
    /// are still read, and nothing says the person typed them.
    #[test]
    fn a_field_in_another_shape_keeps_the_record_untyped() {
        let later = |uuid: &str, index: Value| {
            let mut record = user(uuid, "words");
            record["turnPosition"] = json!({"promptIndex": index, "turnIndex": 3});
            record
        };
        let third = |uuid: &str| later(uuid, json!(3));
        let out = read(&[
            third("u0"),
            with(third("u1"), "promptSource", json!({"kind": "typed"})),
            with(third("u2"), "entrypoint", json!(3)),
            later("u3", json!(-1)),
            later("u4", json!(1.5)),
            with(third("u5"), "turnPosition", json!("third")),
        ]);
        assert_eq!(
            typed(&out),
            [
                ("u0", true),
                ("u1", false),
                ("u2", false),
                ("u3", false),
                ("u4", false),
                ("u5", false)
            ]
        );
    }

    /// The prompt a session starts with is pasted by whatever started it as often as typed, and
    /// its record says `human` either way.
    #[test]
    fn launch_prompt_is_never_typed() {
        // Counted from 1 by Claude Code; a prompt given on the command line is 0.
        let out = read(&[
            prompt("human", "u1", 1),
            ended("a1", "started"),
            prompt("human", "u2", 2),
        ]);
        assert_eq!(typed(&out), [("u1", false), ("u2", true)]);
        let mut given = user("u0", "words");
        given["turnPosition"] = json!({"promptIndex": 0, "turnIndex": 1});
        assert_eq!(typed(&read(&[given])), [("u0", false)]);
        // Records that carry no position: the first question of the session in the file.
        let out = read(&[
            with(user("u1", "words"), "turnOrigin", json!("human")),
            ended("a1", "started"),
            with(user("u2", "words"), "turnOrigin", json!("human")),
        ]);
        assert_eq!(typed(&out), [("u1", false), ("u2", true)]);
    }

    /// A fork copies a session's records under its own id: its first is still the first.
    #[test]
    fn fork_file_first_exchange_is_not_typed() {
        let forked = |uuid: &str| with(user(uuid, "words"), "sessionId", json!("s2"));
        let out = read(&[
            user("u1", "words"),
            ended("a1", "started"),
            forked("u1"),
            forked("u2"),
            user("u3", "words"),
        ]);
        assert_eq!(
            typed(&out),
            [("u1", false), ("u1", false), ("u2", true), ("u3", true)]
        );
        // One left out for a key was still the first.
        let out = read(&[
            user("u1", &format!("use password={}", key())),
            user("u2", "words"),
        ]);
        assert_eq!(typed(&out), [("u2", true)]);
    }

    #[test]
    fn a_nested_file_is_all_agent() {
        let records = [user("u1", "look at the shelf"), said("a1", "looked")];
        let out = parse(file(&records).as_bytes(), Lines::claude_code(), true, true).unwrap();
        assert_eq!(out.exchanges.len(), 1);
        assert!(out.exchanges[0].agent);
        assert!(out.titles.is_empty(), "{:?}", out.titles);
        let unticked = parse(file(&records).as_bytes(), Lines::claude_code(), false, true).unwrap();
        assert!(unticked.exchanges.is_empty());
        // Nothing in it names the person's session, whether said or titled.
        let named = json!({"type": "custom-title", "customTitle": "Briefing", "sessionId": "s1"});
        let out = parse(
            file(&[named, records[0].clone()]).as_bytes(),
            Lines::claude_code(),
            true,
            true,
        )
        .unwrap();
        assert!(out.titles.is_empty(), "{:?}", out.titles);
        let mut aside = records[0].clone();
        aside["isSidechain"] = json!(true);
        let out = parse(file(&[aside]).as_bytes(), Lines::claude_code(), true, false).unwrap();
        assert!(out.titles.is_empty(), "{:?}", out.titles);
    }
}
