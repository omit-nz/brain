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
        Ok(None) => false,
        Ok(Some(fm)) => {
            let text = fm.text();
            commented(&text) || yaml_keeps(&text)
        }
    };
    tagged
        || split
            .body
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_' | '/')))
            .any(|word| word.strip_prefix('#').is_some_and(names_tag))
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

/// Whether YAML reads the block as naming the tag. `[#a, #b]` is a spelling of tags that YAML
/// takes for a comment and cannot read; without the marks it reads every word that was there.
fn yaml_keeps(text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}');
    walk(text)
        .or_else(|_| walk(&unmarked(text)))
        .unwrap_or(true)
}

/// `text` without the `#` of a tag list written `[#a, #b]`, which YAML takes for a comment and
/// cannot read. Any other mark may open a comment that hides what follows it, so it stays.
fn unmarked(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let word = |c: &char| c.is_alphanumeric() || matches!(c, '/' | '-' | '_');
    let mut out = String::with_capacity(text.len());
    let mut last = ' ';
    for (at, &c) in chars.iter().enumerate() {
        let a_tag = c == '#' && matches!(last, '[' | ',') && {
            let after = &chars[at + 1..];
            let ends = after.iter().position(|c| !word(c)).unwrap_or(after.len());
            let closes = after[ends..].iter().find(|c| !c.is_whitespace());
            ends > 0 && matches!(closes, Some(',' | ']'))
        };
        if !a_tag {
            out.push(c);
        }
        if !c.is_whitespace() {
            last = c;
        }
    }
    out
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
        .any(|part| is_tag(part.trim_matches(|c| matches!(c, '"' | '\'' | '#' | '[' | ']'))))
}

fn is_tag(word: &str) -> bool {
    word.eq_ignore_ascii_case(TAG)
}
