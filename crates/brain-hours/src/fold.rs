use brain_index::people::{fold_chars, is_sign};

/// Text as its words are matched: folded as a person's name is, with punctuation a space, `&`
/// the word and, and one space before, between and after its words, so a word is found only
/// whole. A sign that decomposes to letters is a space, so it does not join the word beside it.
pub fn fold(s: &str) -> String {
    fold_letters(&s.replace(is_sign, " "))
}

/// Both ways such a sign is read: as a space, and as its letters, as a name typed with them
/// gives it.
pub fn fold_ways(s: &str) -> [String; 2] {
    [fold(s), fold_letters(s)]
}

fn fold_letters(s: &str) -> String {
    let spaced = fold_chars(s, |c| if c == '&' { " and " } else { " " });
    let mut out = String::from(" ");
    for word in spaced.split_whitespace() {
        out.push_str(word);
        out.push(' ');
    }
    out
}
