//! What JavaScript writes into JSON that the parser does not take.

/// `json` with every escape of half a surrogate pair made U+FFFD. JavaScript writes one for a
/// broken emoji and the parser takes none, which would let the text around it go unread.
pub fn whole_escapes(json: &str) -> String {
    // The UTF-16 unit of a `\uXXXX` escape at the start of `s`.
    let unit = |s: &str| {
        let hex = s.strip_prefix("\\u")?.get(..4)?;
        u16::from_str_radix(hex, 16).ok()
    };
    let mut out = String::with_capacity(json.len());
    let mut rest = json;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (take, half) = match unit(rest) {
            Some(0xD800..=0xDBFF)
                if matches!(rest.get(6..).and_then(unit), Some(0xDC00..=0xDFFF)) =>
            {
                (12, false)
            }
            Some(0xD800..=0xDFFF) => (6, true),
            Some(_) => (6, false),
            // Any other escape, taken whole so that `\\u` is not read as one of these.
            None => (
                1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                false,
            ),
        };
        out.push_str(if half { "\\ufffd" } else { &rest[..take] });
        rest = &rest[take..];
    }
    out.push_str(rest);
    out
}
