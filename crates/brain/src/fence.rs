//! A note's own text on its way to an AI: escaped, so nothing in it can pass for an instruction
//! or close the element that holds it.

use brain_note::{Kind, hidden};

use crate::out::terminal;

/// The most of a note's or a session's own text one element holds.
const BODY_CHARS: usize = 4_000;

/// The most of a note's title a list of notes shows.
pub const TITLE_CHARS: usize = 200;

/// `&`, `<`, `>` and `"` as entities, after control and hidden characters are stripped.
pub fn escape(text: &str) -> String {
    terminal(text)
        .replace(hidden, "")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What `escape` made of text that held no control or hidden character: the text itself.
pub fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

pub fn attrs(id: uuid::Uuid, path: &str, title: &str, kind: Option<Kind>) -> String {
    let mut a = format!(
        " id=\"{id}\" path=\"{}\" title=\"{}\"",
        escape(path),
        escape(&title.chars().take(TITLE_CHARS).collect::<String>())
    );
    if let Some(k) = kind {
        a.push_str(&format!(" kind=\"{}\"", k.as_str()));
    }
    a
}

/// A note named without its body.
pub fn fence_ref(id: uuid::Uuid, path: &str, title: &str, kind: Option<Kind>) -> String {
    format!("<note{} />", attrs(id, path, title, kind))
}

/// `body` escaped, cut at 4,000 characters and to at most `room` bytes.
pub fn cut(body: &str, room: usize) -> String {
    let body = body.trim_end();
    let end = body.char_indices().nth(BODY_CHARS).map(|(i, _)| i);
    let mut out = escape(&body[..end.unwrap_or(body.len())]);
    if end.is_none() && out.len() <= room {
        return out;
    }
    let mut at = out.floor_char_boundary(room.saturating_sub(3));
    // Never half an entity: every `&` of escaped text starts one.
    if let Some(amp) = out[..at].rfind('&')
        && !out[amp..at].contains(';')
    {
        at = amp;
    }
    out.truncate(at);
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::{escape, unescape};

    #[test]
    fn unescape_undoes_escape_and_reads_an_entity_once() {
        let text = "a&b<c>d\"e &amp; &lt;";
        assert_eq!(unescape(&escape(text)), text);
    }
}
