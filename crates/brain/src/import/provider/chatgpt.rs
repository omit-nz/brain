//! ChatGPT's export: `conversations.json` (or `conversations-000.json`, ... for a large one), a
//! list of conversations, each a tree of messages whose chosen path ends at `current_node`.

use std::collections::HashSet;

use anyhow::{Context, bail};
use serde_json::Value;

use super::{Conversation, Message, Who};

pub fn is_conversations(name: &str) -> bool {
    let base = super::read::base(name);
    base == "conversations.json" || (base.starts_with("conversations-") && base.ends_with(".json"))
}

pub fn parse(bytes: &[u8]) -> anyhow::Result<Vec<Conversation>> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let all: Value = serde_json::from_slice(bytes).context("conversations.json is not JSON")?;
    let Value::Array(all) = all else {
        bail!("conversations.json is not a list of conversations");
    };
    Ok(all.iter().filter_map(one).collect())
}

fn secs(v: Option<&Value>) -> Option<i64> {
    v.and_then(Value::as_f64).map(|t| t.floor() as i64)
}

fn one(c: &Value) -> Option<Conversation> {
    let id = c
        .get("conversation_id")
        .or_else(|| c.get("id"))
        .and_then(Value::as_str)?
        .to_string();
    let mapping = c.get("mapping")?.as_object()?;
    let leaf = c
        .get("current_node")
        .and_then(Value::as_str)
        .filter(|n| mapping.contains_key(*n))
        .map(str::to_string)
        .or_else(|| newest_leaf(mapping))?;
    // Walk up from the chosen leaf: the path the person saw, not the branches they left.
    let mut path = Vec::new();
    let mut seen = HashSet::new();
    let mut at = Some(leaf);
    while let Some(id) = at {
        if !seen.insert(id.clone()) {
            break;
        }
        let Some(node) = mapping.get(&id) else {
            break;
        };
        path.push(node);
        at = node
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    let mut unknown = Vec::new();
    let messages = path
        .iter()
        .rev()
        .filter_map(|n| n.get("message"))
        .filter_map(|m| message(m, &mut unknown))
        .collect();
    Some(Conversation {
        id,
        title: c
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        started: secs(c.get("create_time")),
        updated: secs(c.get("update_time")),
        messages,
        unknown,
    })
}

/// The last-made message nothing follows, for a conversation that names no current node.
fn newest_leaf(mapping: &serde_json::Map<String, Value>) -> Option<String> {
    mapping
        .iter()
        .filter(|(_, n)| {
            n.get("children")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
        })
        .max_by(|(ka, a), (kb, b)| {
            let t = |n: &Value| n.pointer("/message/create_time").and_then(Value::as_f64);
            t(a).partial_cmp(&t(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(kb.cmp(ka))
        })
        .map(|(k, _)| k.clone())
}

/// Content types that carry no words of the talk: what the model thought, what a tool returned.
const NOT_TALK: [&str; 8] = [
    "thoughts",
    "reasoning_recap",
    "execution_output",
    "tether_browsing_display",
    "tether_quote",
    "system_error",
    "sonic_webpage",
    "user_editable_context",
];

fn message(m: &Value, unknown: &mut Vec<String>) -> Option<Message> {
    let who = match m.pointer("/author/role")?.as_str()? {
        "user" => Who::You,
        "assistant" => Who::Assistant,
        "system" | "tool" => return None,
        other => {
            unknown.push(format!("role {other}"));
            return None;
        }
    };
    // A call to a tool, or something the app hid, was never part of the talk.
    if m.get("recipient")
        .and_then(Value::as_str)
        .is_some_and(|r| r != "all")
        || m.pointer("/metadata/is_visually_hidden_from_conversation") == Some(&Value::Bool(true))
    {
        return None;
    }
    let content = m.get("content")?;
    let text = match content.get("content_type").and_then(Value::as_str)? {
        "text" | "multimodal_text" => {
            let parts = content.get("parts")?.as_array()?;
            parts
                .iter()
                .filter_map(|p| match p {
                    Value::String(s) => Some(s.as_str()),
                    other => {
                        let text = other.get("text").and_then(Value::as_str);
                        if text.is_none() {
                            let kind = other.get("content_type").and_then(Value::as_str);
                            unknown.push(format!("part {}", kind.unwrap_or("without a type")));
                        }
                        text
                    }
                })
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        }
        "code" => {
            let code = content.get("text")?.as_str()?;
            let lang = content
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or("");
            let lang = if lang == "unknown" { "" } else { lang };
            format!("```{lang}\n{}\n```", code.trim_end())
        }
        other => {
            if !NOT_TALK.contains(&other) {
                unknown.push(format!("content {other}"));
            }
            return None;
        }
    };
    (!text.trim().is_empty()).then_some(Message { who, text })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn msg(role: &str, text: &str, t: f64) -> Value {
        json!({"author": {"role": role}, "create_time": t, "recipient": "all",
               "content": {"content_type": "text", "parts": [text]}, "metadata": {}})
    }

    fn export() -> Value {
        json!([{
            "title": "Garden plan", "create_time": 1_767_225_600.5, "update_time": 1_767_312_000.0,
            "conversation_id": "c-1", "current_node": "n4",
            "mapping": {
                "root": {"id": "root", "message": null, "parent": null, "children": ["n1"]},
                "n1": {"id": "n1", "message": {"author": {"role": "system"}, "content": {"content_type": "text", "parts": ["be brief"]}}, "parent": "root", "children": ["n2"]},
                "n2": {"id": "n2", "message": msg("user", "what grows in shade?", 1.0), "parent": "n1", "children": ["n3", "n3b"]},
                "n3b": {"id": "n3b", "message": msg("assistant", "an answer the person regenerated", 2.0), "parent": "n2", "children": []},
                "n3": {"id": "n3", "message": msg("assistant", "Ferns.", 3.0), "parent": "n2", "children": ["n4"]},
                "n4": {"id": "n4", "message": msg("user", "thanks", 4.0), "parent": "n3", "children": []}
            }
        }])
    }

    fn parsed(v: &Value) -> Vec<Conversation> {
        parse(v.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn the_path_the_person_saw_is_the_conversation() {
        let c = &parsed(&export())[0];
        assert_eq!(c.id, "c-1");
        assert_eq!(c.title, "Garden plan");
        assert_eq!(c.started, Some(1_767_225_600));
        let said: Vec<_> = c
            .messages
            .iter()
            .map(|m| (m.who, m.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (Who::You, "what grows in shade?"),
                (Who::Assistant, "Ferns."),
                (Who::You, "thanks")
            ]
        );
    }

    #[test]
    fn with_no_current_node_the_newest_branch_wins() {
        let mut v = export();
        v[0].as_object_mut().unwrap().remove("current_node");
        let c = &parsed(&v)[0];
        assert_eq!(c.messages.last().unwrap().text, "thanks");
    }

    #[test]
    fn code_is_fenced_and_tool_calls_and_hidden_messages_are_left_out() {
        let mut v = export();
        let map = v[0]["mapping"].as_object_mut().unwrap();
        map["n3"]["message"] = json!({"author": {"role": "assistant"}, "recipient": "all",
            "content": {"content_type": "code", "language": "python", "text": "print(1)\n"}});
        map["n2"]["message"]["recipient"] = json!("browser");
        map["n4"]["message"]["metadata"] = json!({"is_visually_hidden_from_conversation": true});
        let c = &parsed(&v)[0];
        assert_eq!(c.messages.len(), 1);
        assert_eq!(c.messages[0].text, "```python\nprint(1)\n```");
    }

    #[test]
    fn a_kind_brain_does_not_know_is_named_and_a_known_silent_one_is_not() {
        let mut v = export();
        let map = v[0]["mapping"].as_object_mut().unwrap();
        map["n3"]["message"] = json!({"author": {"role": "assistant"}, "recipient": "all",
            "content": {"content_type": "hologram", "parts": ["x"]}});
        map["n4"]["message"] = json!({"author": {"role": "assistant"}, "recipient": "all",
            "content": {"content_type": "thoughts", "thoughts": []}});
        map["n2"]["message"]["author"]["role"] = json!("critic");
        let mut said = parsed(&v)[0].unknown.clone();
        said.sort();
        assert_eq!(said, ["content hologram", "role critic"]);
    }

    #[test]
    fn a_part_with_no_words_is_named() {
        let mut v = export();
        v[0]["mapping"]["n4"]["message"]["content"] = json!({"content_type": "multimodal_text",
            "parts": [{"content_type": "image_asset_pointer"}, "see this"]});
        assert_eq!(parsed(&v)[0].unknown, ["part image_asset_pointer"]);
    }

    #[test]
    fn a_parent_loop_ends_the_walk() {
        let mut v = export();
        v[0]["mapping"]["root"]["parent"] = json!("n4");
        assert_eq!(parsed(&v)[0].messages.len(), 3);
    }

    #[test]
    fn a_parent_missing_from_the_mapping_ends_the_walk_with_what_was_found() {
        let mut v = export();
        v[0]["mapping"]["root"]["parent"] = json!("gone");
        v[0]["mapping"].as_object_mut().unwrap().remove("n1");
        assert_eq!(parsed(&v)[0].messages.len(), 3);
    }

    #[test]
    fn something_that_is_not_an_export_is_refused() {
        assert!(parse(b"{}").is_err());
        assert!(parse(b"not json").is_err());
    }

    #[test]
    fn the_conversation_files_are_found_by_name_in_any_folder() {
        assert!(is_conversations("conversations.json"));
        assert!(is_conversations("export/conversations-002.json"));
        assert!(!is_conversations("user.json"));
    }
}
