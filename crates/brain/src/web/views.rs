//! The view table and the control endpoint's answers: what the daemon serves, and what it says
//! over its private channel about whether it serves it.

use serde_json::{Value, json};

use super::Route;

/// The one view so far: a shell page with no script, which the status view fills.
const STATUS: &[u8] = include_bytes!("../../web/status.html");

/// The view table: every page the host serves, each a file built into the binary.
pub fn table() -> Vec<Route> {
    vec![Route::file("/status", "text/html; charset=utf-8", STATUS)]
}

/// Whether views are served, and on which port, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Views {
    On(u16),
    Off(String),
}

/// The answer to one control message, a JSON object each way. Only `views` is known so far.
pub fn answer(message: &[u8], views: &Views) -> Vec<u8> {
    let asked: Option<Value> = serde_json::from_slice(message).ok();
    let answer = match asked.as_ref().and_then(Value::as_object) {
        Some(asked) if asked.len() == 1 && asked.contains_key("views") => match views {
            Views::On(port) => json!({ "port": port }),
            Views::Off(why) => json!({ "off": why }),
        },
        _ => json!({ "error": "not a message this daemon knows" }),
    };
    answer.to_string().into_bytes()
}

/// What an answer to `views` says, for the asker.
pub fn read_answer(answer: &[u8]) -> Option<Views> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    if let Some(port) = answer.get("port").and_then(Value::as_u64) {
        return u16::try_from(port).ok().map(Views::On);
    }
    answer
        .get("off")
        .and_then(Value::as_str)
        .map(|why| Views::Off(why.into()))
}

#[cfg(test)]
mod tests {
    use super::{Views, answer, read_answer};

    #[test]
    fn views_is_answered_and_read_back() {
        for views in [Views::On(4321), Views::Off("no listener".into())] {
            assert_eq!(
                read_answer(&answer(br#"{"views":null}"#, &views)),
                Some(views)
            );
        }
        for asked in [
            &b"{}"[..],
            br#"{"open":"status"}"#,
            b"not json",
            br#"{"views":1,"x":2}"#,
        ] {
            let said = String::from_utf8(answer(asked, &Views::On(1))).unwrap();
            assert!(said.contains("\"error\""), "{said}");
        }
    }
}
