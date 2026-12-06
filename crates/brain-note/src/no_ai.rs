//! The `no-ai` tag: a note its writer marked as reaching no model.

use crate::frontmatter::{Split, Value};

const TAG: &str = "no-ai";

/// Whether the note must reach no model: tagged `no-ai` in its frontmatter or as `#no-ai` in its
/// body, or with tags that cannot be read, since a missed tag lets the note out.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => false,
        Ok(Some(fm)) => {
            fm.misplaced("tags")
                || match fm.get("tags") {
                    None => false,
                    Some(Value::Text(t)) => names_tag(&t),
                    Some(Value::List(items)) => items.iter().any(|t| names_tag(t)),
                    Some(Value::Conflict | Value::Other) => true,
                }
        }
    };
    tagged
        || split
            .body
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_')))
            .any(|word| word.strip_prefix('#').is_some_and(is_tag))
}

/// Whether one frontmatter value names the tag, alone or among others parted by commas or spaces.
fn names_tag(value: &str) -> bool {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .any(|part| is_tag(part.trim_matches(|c| matches!(c, '"' | '\'' | '#' | '[' | ']'))))
}

fn is_tag(word: &str) -> bool {
    word.eq_ignore_ascii_case(TAG)
}
