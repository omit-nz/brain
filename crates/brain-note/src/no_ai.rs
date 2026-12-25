//! The `no-ai` tag: a note its writer marked as reaching no model.

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{ScanError, TScalarStyle};

use crate::frontmatter::Split;

const TAG: &str = "no-ai";
/// The key notes are tagged under, and the older one.
const TAG_KEYS: [&str; 2] = ["tags", "tag"];
/// Deeper than any note nests its frontmatter; past it the note is held back.
const MAX_DEPTH: usize = 32;

/// Whether the note must reach no model: tagged `no-ai` in its frontmatter or as `#no-ai` in its
/// body, or with tags that cannot be read, since a missed tag lets the note out. A NUL is in no
/// text: one is left by another encoding, whose tag is not spelled as it is here. Frontmatter that
/// opens or ends its lines in a way [`Split`] does not take may hold the tag, so it is doubt too.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => opens_another_way(split.body),
        Ok(Some(fm)) => {
            let text = fm.text();
            text.contains('\0') || lone_return(&text) || commented(&text) || yaml_keeps(&text)
        }
    };
    tagged || split.body.contains('\0') || body_names_tag(split.body)
}

fn body_names_tag(body: &str) -> bool {
    words_name_tag(body, false)
}

/// Whether a word of `text` names the tag, alone or as a part between slashes: after a `#` on it or
/// on a part before it, or with none where the text is `marked` as a comment. Dashes and
/// underscores before a part, and underscores after it, are emphasis or a list's.
fn words_name_tag(text: &str, marked: bool) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_' | '/')))
        .any(|word| {
            let mut marked = marked;
            word.split('/').any(|part| {
                let part = part.trim_start_matches(['-', '_']);
                marked |= part.starts_with('#');
                marked && names_tag(part)
            })
        })
}

/// Whether `text`, in which no frontmatter was found, begins with a fence that has more after it: a
/// comment, or a lone return, which ended the lines of an old Mac.
fn opens_another_way(text: &str) -> bool {
    let first = text.split('\n').next().unwrap_or_default();
    first
        .strip_prefix("---")
        .is_some_and(|after| after.starts_with(char::is_whitespace) && !after.trim().is_empty())
}

/// Whether a line of `text` ends with a return and no line feed.
fn lone_return(text: &str) -> bool {
    text.match_indices('\r')
        .any(|(at, _)| !text[at + 1..].starts_with('\n'))
}

/// Whether a comment in the block names the tag. YAML drops `tags: #no-ai`, `[client] # no-ai`
/// and `- #no-ai` as comments, so they are read as written.
fn commented(text: &str) -> bool {
    // A comment runs to the end of its line, so only the first mark that starts one is read.
    text.lines().any(|line| {
        (line.match_indices('#'))
            .find(|(at, _)| *at == 0 || line[..*at].ends_with(char::is_whitespace))
            .is_some_and(|(at, _)| words_name_tag(&line[at + 1..], true))
    })
}

/// Whether YAML reads the block as naming the tag. A block YAML cannot read, `tags: [#a, #b]`
/// among them, is doubt: no rewrite of it is read in its place.
fn yaml_keeps(text: &str) -> bool {
    walk(text.trim_start_matches('\u{feff}')).unwrap_or(true)
}

/// One pass over the parser's events, so a deep note costs no stack and an alias is never
/// expanded. Doubt, which holds the note back, is an alias, nesting past `MAX_DEPTH`, a tag key
/// written twice, a block scalar or a mapping under a tag key, any word of its value that names the
/// tag, and a tag key with no space after its colon, which YAML reads as words. Keys are read at
/// the first level of every document, however they are spelled.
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
                if depth == 0 && holds_tag_key(&text) {
                    return Ok(true);
                }
                if depth == 1 && mapping && key_turn {
                    watching = TAG_KEYS.iter().any(|key| key.eq_ignore_ascii_case(&text));
                    tag_keys += usize::from(watching);
                    // A merge key brings in the tag from a mapping that is not read here.
                    if text == "<<" {
                        return Ok(true);
                    }
                    // `Tags` may be read as the key by a reader that folds case.
                    if tag_keys > 1 || (watching && !TAG_KEYS.contains(&text.as_str())) {
                        return Ok(true);
                    }
                } else if watching
                    && (words_name_tag(&text, true)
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

/// Whether a tag key stands before a colon in `text`, all a document holds: YAML folds lines that
/// write keys with no space after them into one string.
fn holds_tag_key(text: &str) -> bool {
    text.rsplit(':').skip(1).any(|before| {
        (before.split_whitespace().next_back())
            .is_some_and(|key| TAG_KEYS.iter().any(|tag| tag.eq_ignore_ascii_case(key)))
    })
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
