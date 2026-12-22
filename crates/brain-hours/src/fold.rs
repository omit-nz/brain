use brain_index::people::fold_chars;

/// The signs the fold reads as a space, with the letters each decomposes to: a trade mark and a
/// service mark, which would otherwise join the word before them.
pub const MARK_SIGNS: [(char, &str); 2] = [('\u{2122}', "tm"), ('\u{2120}', "sm")];

/// Text as its words are matched: folded as a person's name is, with punctuation a space, `&`
/// the word and, and one space before, between and after its words, so a word is found only
/// whole.
pub fn fold(s: &str) -> String {
    let s: String = (s.chars())
        .map(|c| {
            if MARK_SIGNS.iter().any(|(sign, _)| *sign == c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let spaced = fold_chars(&s, |c| if c == '&' { " and " } else { " " });
    let mut out = String::from(" ");
    for word in spaced.split_whitespace() {
        out.push_str(word);
        out.push(' ');
    }
    out
}
