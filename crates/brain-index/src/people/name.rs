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
/// `other` gives it. A change here must check the stored `person_names` or ship a migration: a
/// held name that comes to fold to nothing fails every source's run.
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

/// A letter that is not a modifier or a filler, or a digit.
fn is_name_char(c: char) -> bool {
    use GeneralCategory::*;
    !is_silent(c)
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

/// What folding drops that never parts a word: a modifier letter (an okina is an apostrophe to
/// the person typing it), a Hangul filler, or a format character (a zero-width space, a soft
/// hyphen, a joiner). Each shows as nothing or as part of a letter.
pub(super) fn is_silent(c: char) -> bool {
    use GeneralCategory::*;
    matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
        || matches!(get_general_category(c), ModifierLetter | Format)
}
