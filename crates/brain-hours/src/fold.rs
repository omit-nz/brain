use brain_index::people::{fold_chars, is_sign};

/// Text as its words are matched: folded as a person's name is, with punctuation a space, `&`
/// the word and, and one space before, between and after its words, so a word is found only
/// whole. A sign that decomposes to letters is a space, so it does not join the word beside it.
pub fn fold(s: &str) -> String {
    fold_letters(&s.replace(is_sign, " "))
}

/// The ways the signs in `s` are read, each different sign as a space or as its letters
/// whatever the others are. Past four different signs, only all one way or all the other.
pub fn fold_ways(s: &str) -> Vec<String> {
    let mut signs: Vec<char> = s.chars().filter(|&c| is_sign(c)).collect();
    signs.sort_unstable();
    signs.dedup();
    if signs.len() > 4 {
        return vec![fold(s), fold_letters(s)];
    }
    let mut ways = vec![s.to_string()];
    for sign in signs {
        let spaced: Vec<String> = ways.iter().map(|w| w.replace(sign, " ")).collect();
        ways.extend(spaced);
    }
    ways.iter().map(|w| fold_letters(w)).collect()
}

/// The ways a name in the directory is read: as it is written, and without a trade or service
/// mark. Any other sign is part of the name, since what is left without it can be a number or a
/// common word.
pub(crate) fn name_ways(name: &str) -> [String; 2] {
    let unmarked = name.replace(['\u{2122}', '\u{2120}'], " ");
    [fold_letters(name), fold_letters(&unmarked)]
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
