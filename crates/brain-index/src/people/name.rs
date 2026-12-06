use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name a source gave, matched by its folded form: compatibility decomposed, combining marks
/// dropped, case folded and spaces collapsed. A match only ever denies, so folding errs wide.
#[derive(Debug, Clone)]
pub struct Name {
    text: String,
    folded: String,
}

impl Name {
    /// `None` when folding leaves nothing to match on.
    pub fn new(raw: &str) -> Option<Name> {
        let bare: String = raw.nfkd().filter(|c| !is_combining_mark(*c)).collect();
        // Upper then lower, so letters with two lower-case spellings meet.
        let folded = bare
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
