//! A note's own text on its way to an AI: escaped, so nothing in it can pass for an instruction
//! or close the element that holds it.

use brain_note::Kind;

use crate::out::terminal;

/// The most of a note's or a session's own text one element holds.
const BODY_CHARS: usize = 4_000;

/// The most of a note's title a list of notes shows.
pub const TITLE_CHARS: usize = 200;

/// Bidi embeddings, overrides and isolates, which reorder what a reader sees, and the tag block,
/// which spells hidden ASCII. Joiners stay: emoji and several scripts need them.
fn hidden(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{E0000}'..='\u{E007F}')
}

/// `&`, `<`, `>` and `"` as entities, after control and hidden characters are stripped.
pub fn escape(text: &str) -> String {
    terminal(text)
        .replace(hidden, "")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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

/// `text` percent decoded, where that is UTF-8.
pub fn unescaped(text: &str) -> Option<String> {
    let mut rest = text.as_bytes();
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
    String::from_utf8(bytes).ok()
}
