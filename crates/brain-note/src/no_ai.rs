//! The `no-ai` tag: a note its writer marked as reaching no model.

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;
use yaml_rust2::{Yaml, YamlLoader};

use crate::frontmatter::{Frontmatter, Split, Value};

const TAG: &str = "no-ai";
/// The key notes are tagged under, and the older one.
const KEYS: [&str; 2] = ["tags", "tag"];

/// Whether the note must reach no model: tagged `no-ai` in its frontmatter or as `#no-ai` in its
/// body, or with tags that cannot be read, since a missed tag lets the note out.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => false,
        Ok(Some(fm)) => written(fm) || yaml_keeps(fm),
    };
    tagged
        || split
            .body
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_')))
            .any(|word| word.strip_prefix('#').is_some_and(is_tag))
}

/// Whether the tag lines, as the author wrote them, name the tag or are in doubt. This catches
/// what YAML reads as a comment, such as `tags: #no-ai`.
fn written(fm: &Frontmatter) -> bool {
    fm.misplaced("tags")
        || KEYS.iter().any(|key| match fm.get(key) {
            None => false,
            Some(Value::Text(t)) => names_tag(&t),
            Some(Value::List(items)) => items.iter().any(|t| names_tag(t)),
            Some(Value::Conflict | Value::Other) => true,
        })
}

/// Whether YAML reads the frontmatter as naming the tag, under a key however it is spelled. An
/// alias is doubt, and where YAML cannot read the block each tag key's own lines are asked alone,
/// so a fault elsewhere holds nothing back.
fn yaml_keeps(fm: &Frontmatter) -> bool {
    match read(&fm.text()) {
        Read::Alias => true,
        Read::Docs(docs) => docs.first().is_some_and(|doc| match doc {
            Yaml::Hash(keys) => keys.iter().any(|(key, value)| {
                key.as_str()
                    .is_some_and(|key| KEYS.iter().any(|k| k.eq_ignore_ascii_case(key)))
                    && may_name(value)
            }),
            _ => false,
        }),
        Read::Unreadable => fm.misplaced("tag") || KEYS.iter().any(|key| entry_keeps(fm, key)),
    }
}

/// Whether `key`'s lines alone keep the note back. `[#a, #b]` is a spelling of tags that YAML
/// takes for a comment; without the marks it reads every word that was there.
fn entry_keeps(fm: &Frontmatter, key: &str) -> bool {
    let Some(entry) = fm.entry(key) else {
        return false;
    };
    let docs = match read(&entry) {
        Read::Unreadable => read(&entry.replace('#', "")),
        read => read,
    };
    match docs {
        Read::Docs(docs) => docs.first().is_none_or(|doc| may_name(&doc[key])),
        Read::Alias | Read::Unreadable => true,
    }
}

enum Read {
    Docs(Vec<Yaml>),
    Alias,
    Unreadable,
}

/// `text` as YAML. Aliases are found as the parser meets them and never expanded, since a note a
/// few hundred bytes long can expand to more than a machine holds.
fn read(text: &str) -> Read {
    struct Aliases(bool);
    impl MarkedEventReceiver for Aliases {
        fn on_event(&mut self, event: Event, _: Marker) {
            self.0 |= matches!(event, Event::Alias(_));
        }
    }
    let mut seen = Aliases(false);
    if Parser::new_from_str(text).load(&mut seen, true).is_err() {
        return Read::Unreadable;
    }
    if seen.0 {
        return Read::Alias;
    }
    YamlLoader::load_from_str(text).map_or(Read::Unreadable, Read::Docs)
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
