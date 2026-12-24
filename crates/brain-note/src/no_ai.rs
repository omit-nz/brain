//! The `no-ai` tag: a note its writer marked as reaching no model.

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{ScanError, TScalarStyle};

use crate::frontmatter::Split;

const TAG: &str = "no-ai";
/// The key notes are tagged under, and the older one.
const KEYS: [&str; 2] = ["tags", "tag"];
/// Deeper than any note nests its frontmatter; past it the note is held back.
const MAX_DEPTH: usize = 32;

/// Whether the note must reach no model: tagged `no-ai` in its frontmatter or as `#no-ai` in its
/// body, or with tags that cannot be read, since a missed tag lets the note out.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => opens_with_a_lone_return(split.body),
        Ok(Some(fm)) => {
            let text = fm.text();
            commented(&text) || yaml_keeps(&text)
        }
    };
    tagged || body_names_tag(split.body)
}

/// Whether the `tags` and the body an index kept of a note show the tag. They do not hold the
/// older `tag` key, a comment in the frontmatter or a doubt about it, so a no is not a promise.
pub fn index_shows_no_ai(tags: &str, body: &str) -> bool {
    names_tag(tags) || body_names_tag(body) || opens_with_a_lone_return(body)
}

/// Whether `text` opens with a frontmatter fence ended by a carriage return and no line feed. The
/// parser ends a line at a line feed alone, so what follows is not read as frontmatter: doubt.
fn opens_with_a_lone_return(text: &str) -> bool {
    text.strip_prefix("---")
        .and_then(|rest| rest.trim_start_matches([' ', '\t']).strip_prefix('\r'))
        .is_some_and(|rest| !rest.starts_with('\n'))
}

fn body_names_tag(body: &str) -> bool {
    body.split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_' | '/')))
        // Underscores around a word are emphasis.
        .any(|word| {
            let word = word.trim_matches('_');
            word.strip_prefix('#').is_some_and(names_tag)
        })
}

/// Whether a comment in the block names the tag. YAML drops `tags: #no-ai`, `[client] # no-ai`
/// and `- #no-ai` as comments, so they are read as written.
fn commented(text: &str) -> bool {
    // A comment runs to the end of its line, so only the first mark that starts one is read.
    text.lines().any(|line| {
        (line.match_indices('#'))
            .find(|(at, _)| *at == 0 || line[..*at].ends_with(char::is_whitespace))
            .is_some_and(|(at, _)| names_tag(&line[at + 1..]))
    })
}

/// Whether YAML reads the block as naming the tag. A block YAML cannot read, `tags: [#a, #b]`
/// among them, is doubt: no rewrite of it is read in its place.
fn yaml_keeps(text: &str) -> bool {
    walk(text.trim_start_matches('\u{feff}')).unwrap_or(true)
}

/// One pass over the parser's events, so a deep note costs no stack and an alias is never
/// expanded. Doubt, which holds the note back, is an alias, nesting past `MAX_DEPTH`, a tag key
/// written twice, a block scalar or a mapping under a tag key, and any word of its value that
/// names the tag. Keys are read at the first level of every document, however they are spelled.
fn walk(text: &str) -> Result<bool, ScanError> {
    let mut parser = Parser::new_from_str(text);
    let (mut depth, mut mapping, mut key_turn) = (0, false, true);
    let (mut watching, mut tag_keys) = (false, 0);
    loop {
        match parser.next_token()?.0 {
            Event::StreamEnd => return Ok(false),
            Event::DocumentStart => {
                (mapping, key_turn, watching, tag_keys) = (false, true, false, 0)
            }
            Event::Alias(_) => return Ok(true),
            Event::Scalar(text, style, ..) => {
                if depth == 1 && mapping && key_turn {
                    watching = KEYS.iter().any(|key| key.eq_ignore_ascii_case(&text));
                    tag_keys += usize::from(watching);
                    // A merge key brings in the tag from a mapping that is not read here.
                    if text == "<<" {
                        return Ok(true);
                    }
                    // `Tags` may be read as the key by a reader that folds case.
                    if tag_keys > 1 || (watching && !KEYS.contains(&text.as_str())) {
                        return Ok(true);
                    }
                } else if watching
                    && (names_tag(&text)
                        || matches!(style, TScalarStyle::Literal | TScalarStyle::Folded))
                {
                    return Ok(true);
                }
                if depth == 1 {
                    watching &= key_turn;
                    key_turn = !key_turn;
                }
            }
            event @ (Event::MappingStart(..) | Event::SequenceStart(..)) => {
                let is_mapping = matches!(event, Event::MappingStart(..));
                depth += 1;
                if depth > MAX_DEPTH || (watching && is_mapping) {
                    return Ok(true);
                }
                if depth == 1 {
                    (mapping, key_turn) = (is_mapping, true);
                }
            }
            Event::MappingEnd | Event::SequenceEnd => {
                depth -= 1;
                if depth == 1 {
                    watching &= key_turn;
                    key_turn = !key_turn;
                }
            }
            _ => {}
        }
    }
}

/// Whether one frontmatter value names the tag, alone or among others parted by commas or spaces.
fn names_tag(value: &str) -> bool {
    value
        .split(|c: char| matches!(c, ',' | '/') || c.is_whitespace())
        .any(|part| is_tag(part.trim_matches(|c| matches!(c, '"' | '\'' | '#' | '[' | ']' | '_'))))
}

fn is_tag(word: &str) -> bool {
    word.eq_ignore_ascii_case(TAG)
}
