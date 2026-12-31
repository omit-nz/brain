use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

/// A name a source gave, matched by its folded form: compatibility decomposed, case folded, a few
/// common stroke letters (ø ł đ ð æ œ þ ħ ŧ ı ß) written plain, and everything but letters and digits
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
            'ς' => folded.push('σ'),
            c => match brain_names::plain_letter(c) {
                Some(plain) => folded.push_str(plain),
                None if is_name_char(c) => folded.push(c),
                None => folded.push_str(other(c)),
            },
        }
    }
    folded
}

/// `raw` one mark a person sees at a time (a grapheme cluster), and whether that mark is a sign,
/// which may or may not be part of the word it is typed against. A plain letter or decimal digit,
/// with its accents, is part of the word. A sign folds to a letter or digit and holds something
/// else that does: a trade mark, a circled or raised digit, a modifier letter, a key cap or any
/// other enclosed character.
pub fn marks(raw: &str) -> impl Iterator<Item = (&str, bool)> {
    raw.graphemes(true).map(|mark| (mark, is_sign(mark)))
}

fn is_sign(mark: &str) -> bool {
    use GeneralCategory::*;
    let odd = |c: char| {
        let category = get_general_category(c);
        let plain = is_name_char(c) && !matches!(category, LetterNumber | OtherNumber);
        category == EnclosingMark || (!plain && std::iter::once(c).nfkd().any(is_name_char))
    };
    mark.chars().any(odd) && mark.nfkd().any(is_name_char)
}

/// A letter that is not a modifier (an okina is an apostrophe to the person typing it), or a
/// digit. The Hangul fillers are letters that show as nothing.
fn is_name_char(c: char) -> bool {
    use GeneralCategory::*;
    !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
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
