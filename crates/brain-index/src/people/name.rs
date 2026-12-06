use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name a source gave, matched by its folded form: compatibility decomposed, case folded, the
/// letters that carry their own stroke written plain, and everything but letters and digits
/// dropped (marks, spaces, hyphens, apostrophes, characters that show as nothing). A match only
/// ever denies, so folding errs wide.
#[derive(Debug, Clone)]
pub struct Name {
    text: String,
    folded: String,
}

impl Name {
    /// `None` when folding leaves nothing to match on.
    pub fn new(raw: &str) -> Option<Name> {
        let bare: String = raw.nfkd().filter(|c| !is_combining_mark(*c)).collect();
        // Lower, upper, lower: each capital and small spelling of a letter ends at one.
        let lower = bare.to_lowercase().to_uppercase().to_lowercase();
        let mut folded = String::new();
        for c in lower.chars() {
            match c {
                'ø' => folded.push('o'),
                'ł' => folded.push('l'),
                'đ' | 'ð' => folded.push('d'),
                'æ' => folded.push_str("ae"),
                'œ' => folded.push_str("oe"),
                'þ' => folded.push_str("th"),
                'ħ' => folded.push('h'),
                'ŧ' => folded.push('t'),
                'ı' => folded.push('i'),
                c if c.is_alphanumeric() => folded.push(c),
                _ => {}
            }
        }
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
