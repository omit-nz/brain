//! Claude's export: `conversations.json`, a list of conversations with their `chat_messages`.

use anyhow::{Context, bail};
use serde_json::Value;

use super::{Conversation, Message, Who};

pub fn is_conversations(name: &str) -> bool {
    super::read::base(name) == "conversations.json"
}

pub fn parse(bytes: &[u8]) -> anyhow::Result<Vec<Conversation>> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let all: Value = serde_json::from_slice(bytes).context("conversations.json is not JSON")?;
    let Value::Array(all) = all else {
        bail!("conversations.json is not a list of conversations");
    };
    Ok(all.iter().filter_map(one).collect())
}

fn at(v: Option<&Value>) -> Option<i64> {
    v.and_then(Value::as_str)
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_second())
}

fn one(c: &Value) -> Option<Conversation> {
    let mut unknown = Vec::new();
    let messages = branch(c.get("chat_messages")?.as_array()?)
        .into_iter()
        .filter_map(|m| message(m, &mut unknown))
        .collect();
    Some(Conversation {
        id: c.get("uuid")?.as_str()?.to_string(),
        title: c
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        started: at(c.get("created_at")),
        updated: at(c.get("updated_at")),
        messages,
        unknown,
    })
}

/// The messages of the last branch: from the last message up through its parents, so an edited
/// or retried message does not appear beside the one that replaced it. Messages that name no
/// parent in the list are all kept in order.
fn branch(all: &[Value]) -> Vec<&Value> {
    let by_id: std::collections::HashMap<&str, &Value> = all
        .iter()
        .filter_map(|m| Some((m.get("uuid")?.as_str()?, m)))
        .collect();
    fn parent(m: &Value) -> Option<&str> {
        m.get("parent_message_uuid").and_then(Value::as_str)
    }
    if all
        .iter()
        .any(|m| parent(m).is_none_or(|p| !by_id.contains_key(p) && !p.starts_with("00000000")))
    {
        return all.iter().collect();
    }
    let mut path = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut at = all.last();
    while let Some(m) = at {
        let id = m.get("uuid").and_then(Value::as_str).unwrap_or_default();
        if !seen.insert(id) {
            break;
        }
        path.push(m);
        at = parent(m).and_then(|p| by_id.get(p).copied());
    }
    path.reverse();
    path
}

pub fn is_memories(name: &str) -> bool {
    super::read::base(name) == "memories.json"
}

/// The memory text Claude keeps about the person: the global one, then each project's by its id;
/// with the latest time the file says a record changed, when it says one.
pub fn memory(bytes: &[u8]) -> anyhow::Result<Option<(String, Option<i64>)>> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let all: Value = serde_json::from_slice(bytes).context("memories.json is not JSON")?;
    let mut out = Vec::new();
    let mut when = None;
    for m in all.as_array().into_iter().flatten() {
        // Not `created_at`: every export of the account would give that same day.
        when = when.max(at(m.get("updated_at")));
        if let Some(t) = m.get("conversations_memory").and_then(Value::as_str) {
            out.push(t.trim().to_string());
        }
        let mut projects: Vec<_> = m
            .get("project_memories")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k, v.as_str()?.trim())))
            .collect();
        projects.sort();
        out.extend(
            projects
                .into_iter()
                .map(|(k, t)| format!("## Project {k}\n\n{t}")),
        );
    }
    out.retain(|t| !t.is_empty());
    Ok((!out.is_empty()).then(|| (out.join("\n\n"), when)))
}

/// Block types that carry no words of the talk.
const NOT_TALK: [&str; 5] = [
    "text",
    "thinking",
    "tool_use",
    "tool_result",
    "token_budget",
];

fn message(m: &Value, unknown: &mut Vec<String>) -> Option<Message> {
    let who = match m.get("sender")?.as_str()? {
        "human" => Who::You,
        "assistant" => Who::Assistant,
        other => {
            unknown.push(format!("sender {other}"));
            return None;
        }
    };
    for kind in m
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| b.get("type").and_then(Value::as_str))
        .filter(|k| !NOT_TALK.contains(k))
    {
        unknown.push(format!("block {kind}"));
    }
    // Newer exports hold the words as typed blocks; older ones, in `text` alone.
    let blocks: Vec<&str> = m
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect();
    let text = if blocks.is_empty() {
        m.get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else {
        blocks.join("\n\n")
    };
    (!text.trim().is_empty()).then_some(Message { who, text })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_conversation_reads_in_order_with_its_times() {
        let export = json!([{
            "uuid": "u-1", "name": "Budget", "created_at": "2026-01-01T00:00:00.123456Z",
            "updated_at": "2026-01-02T00:00:00Z", "account": {"uuid": "a"},
            "chat_messages": [
                {"uuid": "m1", "sender": "human", "text": "hi", "content": [{"type": "text", "text": "hi"}]},
                {"uuid": "m2", "sender": "assistant", "text": "old shape",
                 "content": [{"type": "thinking", "thinking": "hmm"}, {"type": "text", "text": "Hello."}]},
                {"uuid": "m3", "sender": "human", "text": "only text field", "attachments": []},
                {"uuid": "m4", "sender": "assistant", "text": "  "}
            ]
        }]);
        let c = &parse(export.to_string().as_bytes()).unwrap()[0];
        assert_eq!((c.id.as_str(), c.title.as_str()), ("u-1", "Budget"));
        assert_eq!(c.started, Some(1_767_225_600));
        assert_eq!(c.updated, Some(1_767_312_000));
        let said: Vec<_> = c
            .messages
            .iter()
            .map(|m| (m.who, m.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (Who::You, "hi"),
                (Who::Assistant, "Hello."),
                (Who::You, "only text field")
            ]
        );
    }

    #[test]
    fn a_retried_message_does_not_appear_beside_its_replacement() {
        let export = json!([{
            "uuid": "u", "name": "n", "created_at": "2026-01-01T00:00:00Z",
            "chat_messages": [
                {"uuid": "a", "parent_message_uuid": "00000000-0000-4000-8000-000000000000", "sender": "human", "text": "q"},
                {"uuid": "b", "parent_message_uuid": "a", "sender": "assistant", "text": "first try"},
                {"uuid": "c", "parent_message_uuid": "a", "sender": "assistant", "text": "second try"}
            ]
        }]);
        let c = &parse(export.to_string().as_bytes()).unwrap()[0];
        let said: Vec<_> = c.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(said, ["q", "second try"]);
    }

    #[test]
    fn the_memory_file_gives_the_global_text_then_each_project() {
        let file = json!([{"conversations_memory": " likes short reports ", "account_uuid": "x",
            "project_memories": {"p2": "two", "p1": "one"}}]);
        let (text, when) = memory(file.to_string().as_bytes()).unwrap().unwrap();
        assert_eq!(
            text,
            "likes short reports\n\n## Project p1\n\none\n\n## Project p2\n\ntwo"
        );
        assert_eq!(when, None);
        let dated = json!([{"conversations_memory": "x", "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-02T00:00:00Z"}]);
        let (_, when) = memory(dated.to_string().as_bytes()).unwrap().unwrap();
        assert_eq!(when, Some(1_767_312_000));
        assert_eq!(memory(b"[]").unwrap(), None);
    }

    #[test]
    fn a_block_brain_does_not_know_is_named() {
        let export = json!([{"uuid": "u", "name": "n", "chat_messages": [
            {"uuid": "a", "sender": "assistant", "text": "hi",
             "content": [{"type": "text", "text": "hi"}, {"type": "thinking"}, {"type": "hologram"}]}]}]);
        let c = &parse(export.to_string().as_bytes()).unwrap()[0];
        assert_eq!(c.unknown, ["block hologram"]);
    }

    #[test]
    fn something_that_is_not_an_export_is_refused() {
        assert!(parse(b"{}").is_err());
    }
}
