use brain_index::people::fold_chars;

/// Text as its words are matched: folded as a person's name is, with punctuation a space, `&`
/// the word and, and one space before, between and after its words, so a word is found only
/// whole.
pub fn fold(s: &str) -> String {
    // A trade mark sign decomposes to the letters tm or sm, which would join the word before it.
    let s = s.replace(['\u{2122}', '\u{2120}'], " ");
    let spaced = fold_chars(&s, |c| if c == '&' { " and " } else { " " });
    let mut out = String::from(" ");
    for word in spaced.split_whitespace() {
        out.push_str(word);
        out.push(' ');
    }
    out
}
