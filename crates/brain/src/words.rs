//! Words in text.

/// Whether `text` names `name`: the name in any case, with no letter or digit against either end.
pub fn names(text: &str, name: &str) -> bool {
    let (text, name) = (text.to_lowercase(), name.to_lowercase());
    text.match_indices(&name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_matches_whole_words_only() {
        assert!(names("ask Ana now", "ana"));
        assert!(names("chief of staff: go", "Chief of Staff"));
        assert!(names("Ana", "ana"));
        assert!(!names("banana", "ana"));
        assert!(!names("anagram", "ana"));
    }
}
