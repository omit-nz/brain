use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name a source gave, matched by its folded form: compatibility decomposed, combining marks and
/// invisible characters dropped, case folded and spaces collapsed. A match only ever denies, so
/// folding errs wide.
#[derive(Debug, Clone)]
pub struct Name {
    text: String,
    folded: String,
}

impl Name {
    /// `None` when folding leaves nothing to match on.
    pub fn new(raw: &str) -> Option<Name> {
        let bare: String = raw
            .nfkd()
            .filter(|c| !is_combining_mark(*c) && !is_invisible(*c))
            .collect();
        // Lower, upper, lower: each capital and small spelling of a letter ends at one.
        let folded = bare
            .to_lowercase()
            .to_uppercase()
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        (!folded.is_empty()).then(|| Name {
            text: raw.trim().to_owned(),
            folded,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn folded(&self) -> &str {
        &self.folded
    }
}

/// A character that shows as nothing: a soft hyphen, a zero width or direction mark, a direction
/// override, a joiner or the byte order mark. A pasted name can carry them.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}' | '\u{feff}'
    )
}
