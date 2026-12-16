//! Gemini through Google Takeout: My Activity, Gemini Apps, in JSON. The file holds one record
//! per prompt, with the reply as HTML; a conversation is the records that share a `/app/<id>`
//! link, put back in time order.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use serde_json::Value;

use super::render::sha;
use super::{Conversation, Message, Who};

pub fn is_activity(name: &str) -> bool {
    matches!(
        super::read::base(name).to_lowercase().as_str(),
        "myactivity.json" | "my activity.json"
    )
}

/// The HTML form of the same activity, which brain does not read.
pub fn is_html_activity(name: &str) -> bool {
    matches!(
        super::read::base(name).to_lowercase().as_str(),
        "myactivity.html" | "my activity.html"
    )
}

const PROMPTED: &str = "Prompted ";

struct Turn {
    time: i64,
    prompt: String,
    reply: String,
}

/// The conversations, and how many Gemini records held no prompt brain could read: a title that
/// does not begin `Prompted`, as a Takeout in another language writes it.
pub fn parse_counting(bytes: &[u8]) -> anyhow::Result<(Vec<Conversation>, usize)> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let all: Value = serde_json::from_slice(bytes).context("the activity file is not JSON")?;
    let Value::Array(all) = all else {
        bail!("the activity file is not a list of records");
    };
    let mut by_conversation: BTreeMap<String, Vec<Turn>> = BTreeMap::new();
    let mut unread = 0;
    for r in all.iter().filter(|r| is_gemini(r)) {
        let Some(turn) = turn(r) else {
            unread += usize::from(r.get("safeHtmlItem").is_some());
            continue;
        };
        let id = conversation_id(r).unwrap_or_else(|| {
            // Without a link a turn stands alone, named by what makes it that turn.
            format!("turn-{}-{}", turn.time, &sha(turn.prompt.as_bytes())[..16])
        });
        by_conversation.entry(id).or_default().push(turn);
    }
    let conversations = by_conversation
        .into_iter()
        .map(|(id, mut turns)| {
            // The file lists the newest first: reversed, then a stable sort, so records of one
            // millisecond come out oldest first.
            turns.reverse();
            turns.sort_by_key(|t| t.time);
            let title: String = turns[0]
                .prompt
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(60)
                .collect();
            let messages = turns
                .iter()
                .flat_map(|t| {
                    let reply = (!t.reply.is_empty()).then(|| Message {
                        who: Who::Assistant,
                        text: t.reply.clone(),
                    });
                    [
                        Some(Message {
                            who: Who::You,
                            text: t.prompt.clone(),
                        }),
                        reply,
                    ]
                })
                .flatten()
                .collect();
            Conversation {
                id,
                title,
                started: turns.first().map(|t| t.time.div_euclid(1000)),
                updated: turns.last().map(|t| t.time.div_euclid(1000)),
                messages,
                unknown: Vec::new(),
            }
        })
        .collect();
    Ok((conversations, unread))
}

fn is_gemini(r: &Value) -> bool {
    let says = |v: Option<&Value>| match v {
        Some(Value::String(s)) => s.contains("Gemini"),
        Some(Value::Array(a)) => a
            .iter()
            .any(|s| s.as_str().is_some_and(|s| s.contains("Gemini"))),
        _ => false,
    };
    says(r.get("header")) || says(r.get("products"))
}

/// The id after `/app/` in the first link of the record that has one.
fn conversation_id(r: &Value) -> Option<String> {
    let mut links = vec![r.get("titleUrl")];
    links.extend(
        r.get("details")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|d| d.get("url")),
    );
    links
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find_map(|u| {
            let id = u.split_once("/app/")?.1.split(['?', '#', '/']).next()?;
            (!id.is_empty()).then(|| id.to_string())
        })
}

fn turn(r: &Value) -> Option<Turn> {
    let time = r
        .get("time")?
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()?
        .as_millisecond();
    let detail = |name: &str| {
        r.get("details")
            .and_then(Value::as_array)?
            .iter()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
            .and_then(|d| d.get("value").and_then(Value::as_str))
            .map(str::to_string)
    };
    let prompt = r
        .get("title")
        .and_then(Value::as_str)
        .and_then(|t| t.strip_prefix(PROMPTED))
        .map(str::to_string)
        .or_else(|| detail("Request"))?;
    let reply = match r.get("safeHtmlItem").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(|i| i.get("html").and_then(Value::as_str))
            .map(text_of_html)
            .collect::<Vec<_>>()
            .join("\n\n"),
        None => detail("Response")
            .map(|t| text_of_html(&t))
            .unwrap_or_default(),
    };
    (!prompt.trim().is_empty()).then(|| Turn {
        time,
        prompt: prompt.trim().to_string(),
        reply: reply.trim().to_string(),
    })
}

/// The words of a reply's HTML: a tag is dropped, a block's end is a line break, and the few
/// character references Google writes are read.
fn text_of_html(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[open + 1..open + close]
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_lowercase();
        let closing = rest[open + 1..].starts_with('/');
        match (tag.as_str(), closing) {
            ("br", _) | ("p" | "div" | "h1" | "h2" | "h3" | "h4" | "ul" | "ol" | "pre", true) => {
                out.push('\n');
            }
            ("li", false) => out.push_str("\n- "),
            ("p" | "div" | "h1" | "h2" | "h3" | "h4" | "pre", false) if !out.ends_with('\n') => {
                out.push('\n');
            }
            _ => {}
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    let mut lines: Vec<&str> = decoded.lines().map(str::trim_end).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(bytes: &[u8]) -> anyhow::Result<Vec<Conversation>> {
        Ok(parse_counting(bytes)?.0)
    }

    fn record(time: &str, prompt: &str, reply: &str, url: &str) -> Value {
        json!({"header": "Gemini Apps", "title": format!("Prompted {prompt}"),
               "time": time, "products": ["Gemini Apps"],
               "details": [{"name": url, "url": url}],
               "safeHtmlItem": [{"html": reply}]})
    }

    #[test]
    fn turns_with_one_link_are_one_conversation_in_time_order() {
        let a = "https://gemini.google.com/app/abc123";
        let b = "https://gemini.google.com/app/zzz";
        // The file lists the newest first.
        let export = json!([
            record("2026-01-01T00:05:00.000Z", "and then?", "<p>Then <b>this</b> &amp; that.</p>", a),
            record("2026-01-01T00:00:00.000Z", "hello", "<p>Hi!</p>", a),
            record("2026-01-02T00:00:00Z", "another", "<ul><li>one</li><li>two</li></ul>", b),
            {"header": "Search", "title": "Searched for cats", "time": "2026-01-01T00:00:00Z", "products": ["Search"]}
        ]);
        let all = parse(export.to_string().as_bytes()).unwrap();
        assert_eq!(all.len(), 2);
        let c = all.iter().find(|c| c.id == "abc123").unwrap();
        assert_eq!(c.title, "hello");
        assert_eq!(c.started, Some(1_767_225_600));
        let said: Vec<_> = c
            .messages
            .iter()
            .map(|m| (m.who, m.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (Who::You, "hello"),
                (Who::Assistant, "Hi!"),
                (Who::You, "and then?"),
                (Who::Assistant, "Then this & that."),
            ]
        );
        let other = all.iter().find(|c| c.id == "zzz").unwrap();
        assert_eq!(other.messages[1].text, "- one\n- two");
    }

    #[test]
    fn turns_in_one_second_keep_their_order_by_the_millisecond() {
        let a = "https://gemini.google.com/app/abc";
        // Newest first, as the file lists them, a few milliseconds apart.
        let export = json!([
            record("2026-01-01T00:00:00.900Z", "second", "<p>b</p>", a),
            record("2026-01-01T00:00:00.100Z", "first", "<p>a</p>", a),
        ]);
        let c = &parse(export.to_string().as_bytes()).unwrap()[0];
        assert_eq!(c.messages[0].text, "first");
        assert_eq!(c.messages[2].text, "second");
    }

    #[test]
    fn turns_with_one_time_come_out_in_the_reverse_of_the_files_order() {
        let a = "https://gemini.google.com/app/abc";
        let export = json!([
            record("2026-01-01T00:00:00Z", "b", "<p>2</p>", a),
            record("2026-01-01T00:00:00Z", "a", "<p>1</p>", a),
        ]);
        let c = &parse(export.to_string().as_bytes()).unwrap()[0];
        assert_eq!(c.messages[0].text, "a");
        assert_eq!(c.messages[2].text, "b");
    }

    #[test]
    fn a_record_with_no_link_stands_alone_and_keeps_its_id_between_runs() {
        let mut r = record("2026-01-01T00:00:00Z", "hello", "<p>Hi</p>", "");
        r["details"] = json!([]);
        let a = parse(json!([r.clone()]).to_string().as_bytes()).unwrap();
        let b = parse(json!([r]).to_string().as_bytes()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn the_request_and_response_shape_reads_the_same() {
        let r = json!({"header": "Gemini Apps", "title": "Used Gemini Apps", "time": "2026-01-01T00:00:00Z",
            "titleUrl": "https://gemini.google.com/app/q1?hl=en",
            "details": [{"name": "Request", "value": "ask"}, {"name": "Response", "value": "<p>answer</p>"}]});
        let c = &parse(json!([r]).to_string().as_bytes()).unwrap()[0];
        assert_eq!(c.id, "q1");
        assert_eq!(c.messages[0].text, "ask");
        assert_eq!(c.messages[1].text, "answer");
    }

    #[test]
    fn records_in_another_language_are_counted_not_lost_silently() {
        let mut r = record("2026-01-01T00:00:00Z", "x", "<p>Hi</p>", "");
        r["title"] = json!("Pregunta: hola");
        let file = json!([r, record("2026-01-01T00:00:00Z", "ok", "<p>a</p>", "")]).to_string();
        let (all, unread) = parse_counting(file.as_bytes()).unwrap();
        assert_eq!((all.len(), unread), (1, 1));
    }

    #[test]
    fn the_file_names_match_in_any_case_and_folder() {
        assert!(is_activity(
            "Takeout/My Activity/Gemini Apps/MyActivity.json"
        ));
        assert!(is_activity(
            "Takeout 2/Mi actividad/Gemini Apps/My Activity.json"
        ));
        assert!(is_html_activity(
            "Takeout/My Activity/Gemini Apps/MyActivity.html"
        ));
        assert!(!is_activity("Takeout/Gemini/Gems/gem.json"));
    }
}
