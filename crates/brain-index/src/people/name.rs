use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// A name a source gave, matched by its folded form: compatibility decomposed, case folded, a few
/// common stroke letters (ø ł đ ð æ œ þ ħ ŧ) written plain, and everything but letters and digits
/// dropped (marks, spaces, hyphens, apostrophes, modifier letters, characters that show as
/// nothing). A match only ever denies, so folding errs wide; it does not transliterate, so
/// `Müller` and `Mueller` stay apart.
#[derive(Debug, Clone)]
pub struct Name {
    text: String,
    folded: String,
}

impl Name {
    /// `None` when folding leaves nothing to match on.
    pub fn new(raw: &str) -> Option<Name> {
        let folded = fold_chars(raw, |_| "");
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

/// The folding names are matched by, with what is neither a letter nor a digit written as
/// `other` gives it.
pub fn fold_chars(raw: &str, other: impl Fn(char) -> &'static str) -> String {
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
            'ς' => folded.push('σ'),
            c if is_name_char(c) => folded.push(c),
            c => folded.push_str(other(c)),
        }
    }
    folded
}

/// What shows as a sign yet decomposes to letters or digits (a trade mark, a square Co., a
/// modifier letter), and U+20E3, which makes a key cap of the digit before it: none is part of
/// the word it is typed against.
pub fn is_sign(c: char) -> bool {
    c == '\u{20e3}' || (!is_name_char(c) && std::iter::once(c).nfkd().any(is_name_char))
}

/// The Hangul fillers: letters by category that show as nothing.
pub fn is_filler(c: char) -> bool {
    matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
}

/// A letter that is not a modifier (an okina is an apostrophe to the person typing it), or a
/// digit, and no filler.
fn is_name_char(c: char) -> bool {
    use GeneralCategory::*;
    !is_filler(c)
        && matches!(
            get_general_category(c),
            UppercaseLetter
                | LowercaseLetter
                | TitlecaseLetter
                | OtherLetter
                | DecimalNumber
                | LetterNumber
                | OtherNumber
        )
}
