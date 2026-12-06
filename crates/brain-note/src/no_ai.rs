//! The `no-ai` tag: a note its writer marked as reaching no model.

use yaml_rust2::{Yaml, YamlLoader};

use crate::frontmatter::{Frontmatter, Split, Value};

const TAG: &str = "no-ai";

/// Whether the note must reach no model: tagged `no-ai` in its frontmatter or as `#no-ai` in its
/// body, or with tags that cannot be read, since a missed tag lets the note out. `tag` is the key
/// older notes wrote.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => false,
        Ok(Some(fm)) => fm.misplaced("tags") || ["tags", "tag"].iter().any(|key| keeps(fm, key)),
    };
    tagged
        || split
            .body
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_')))
            .any(|word| word.strip_prefix('#').is_some_and(is_tag))
}

/// Whether what `key` holds keeps the note back. It is read as its lines are written, and as YAML
/// reads those lines alone, which also follows type tags, escapes and values run onto further
/// lines. A fault elsewhere in the frontmatter hides nothing; an alias to another key is doubt.
fn keeps(fm: &Frontmatter, key: &str) -> bool {
    let written = match fm.get(key) {
        None => return false,
        Some(Value::Text(t)) => names_tag(&t),
        Some(Value::List(items)) => items.iter().any(|t| names_tag(t)),
        Some(Value::Conflict | Value::Other) => true,
    };
    written
        || fm.entry(key).is_none_or(|entry| {
            let read = |text: &str| YamlLoader::load_from_str(text).ok();
            // `[#a, #b]` is a spelling of tags that YAML takes for a comment. Without the marks
            // it reads every word that was there.
            let docs = read(&entry).or_else(|| read(&entry.replace('#', "")));
            docs.is_none_or(|docs| docs.first().is_none_or(|doc| may_name(&doc[key])))
        })
}

/// Whether what YAML read names the tag, or is not something to look for it in.
fn may_name(value: &Yaml) -> bool {
    match value {
        Yaml::String(text) => names_tag(text),
        Yaml::Array(items) => items.iter().any(may_name),
        Yaml::Hash(_) | Yaml::Alias(_) | Yaml::BadValue => true,
        Yaml::Real(_) | Yaml::Integer(_) | Yaml::Boolean(_) | Yaml::Null => false,
    }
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
