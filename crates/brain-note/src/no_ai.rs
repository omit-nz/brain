//! The `no-ai` tag: a note its writer marked as reaching no model.

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{ScanError, TScalarStyle};

use crate::frontmatter::{FmError, Frontmatter, Split, Value, text_of};
use crate::vault::POSTED;

const TAG: &str = "no-ai";
/// The key notes are tagged under, and the older one.
pub const TAG_KEYS: [&str; 2] = ["tags", "tag"];
/// Deeper than any note nests its frontmatter; past it the note is held back.
const MAX_DEPTH: usize = 32;
/// The line that says brain wrote the title, where the title has the word `no-ai` in it.
const TITLE_BY: (&str, &str) = ("title_by", "brain");

/// Whether the note must reach no model: with the word `no-ai` anywhere in its frontmatter, or
/// `#no-ai` in its body, or with tags that cannot be read, since a missed tag lets the note out. A NUL is in no
/// text: one is left by another encoding, whose tag is not spelled as it is here. Frontmatter that
/// opens or ends its lines in a way [`Split`] does not take may hold the tag, so it is doubt too.
/// A title brain wrote is judged as the body is, by `#no-ai`.
pub fn kept_from_ai(split: &Split<'_>) -> bool {
    let tagged = match &split.fm {
        Err(_) => true,
        Ok(None) => opens_another_way(split.body),
        Ok(Some(fm)) => {
            let text = fm.text();
            let title = brains_title(fm);
            let said = |line: &str| Some(line) != title.as_deref() && says_tag(line);
            text.contains('\0')
                || lone_return(&text)
                || text.lines().any(said)
                || yaml_keeps(&text, title.is_some())
        }
    };
    tagged || split.body.contains('\0') || body_names_tag(split.body)
}

/// Says on `fm`, a frontmatter brain is writing, that its title is brain's, where the title would
/// else be taken for the person's tag.
pub fn mark_title(fm: &mut Frontmatter) -> Result<(), FmError> {
    match text_of(fm.get("title")).is_some_and(|title| says_tag(&title)) {
        true => fm.set(TITLE_BY.0, TITLE_BY.1),
        false => Ok(()),
    }
}

/// The line of the title brain wrote in `fm`, where it is as brain wrote it and holds no `#no-ai`,
/// nor `# no-ai`, which would be a comment in a title of the person's.
/// brain writes a post's title, from its first line where it is given none, and any `mark_title`
/// marked.
fn brains_title(fm: &Frontmatter) -> Option<String> {
    let marked = fm.get(TITLE_BY.0) == Some(Value::Text(TITLE_BY.1.into()));
    let post = ["room", POSTED].iter().all(|key| fm.get(key).is_some());
    let title = text_of(fm.get("title"))
        .filter(|t| (marked || post) && !body_names_tag(&t.replace("# ", "#")))?;
    let line = Frontmatter::new_with("title", &title, "").ok()?.text();
    let line = line.trim_end().to_string();
    fm.text().lines().any(|l| l == line).then_some(line)
}

/// Whether the word `no-ai` is in `text`, in any letter case and beside any mark. A letter or digit
/// joined to it makes another word.
fn says_tag(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.match_indices(TAG).any(|(at, _)| {
        !text[..at].ends_with(char::is_alphanumeric)
            && !text[at + TAG.len()..].starts_with(char::is_alphanumeric)
    })
}

/// Whether a word of `body` names the tag, alone or as a part between slashes, after a `#` on it or
/// on a part before it. Dashes and underscores before a part, and underscores after it, are
/// emphasis or a list's.
fn body_names_tag(body: &str) -> bool {
    body.split(|c: char| !(c.is_alphanumeric() || matches!(c, '#' | '-' | '_' | '/')))
        .any(|word| {
            let mut marked = false;
            word.split('/').any(|part| {
                let part = part.trim_start_matches(['-', '_']);
                marked |= part.starts_with('#');
                marked && part.trim_matches(['#', '_']).eq_ignore_ascii_case(TAG)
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
    text.replace("\r\n", "\n").contains('\r')
}

/// Whether YAML reads the block as naming the tag. A block YAML cannot read, `tags: [#a, #b]`
/// among them, is doubt: no rewrite of it is read in its place.
fn yaml_keeps(text: &str, brains_title: bool) -> bool {
    walk(text.trim_start_matches('\u{feff}'), brains_title).unwrap_or(true)
}

/// One pass over the parser's events, so a deep note costs no stack and an alias is never
/// expanded. A scalar is read as YAML spells it out, where an escape or a fold may hide the word
/// from `says_tag` of the text. Doubt, which holds the note back, is an alias, nesting past
/// `MAX_DEPTH`, a tag key written twice, a block scalar or a mapping under a tag key, and a tag key
/// with no space after its colon, which YAML reads as words. Keys are read at the first level of
/// every document, however they are spelled. The value of `title` is passed over where it is
/// `brains_title`.
fn walk(text: &str, brains_title: bool) -> Result<bool, ScanError> {
    let mut parser = Parser::new_from_str(text);
    let (mut depth, mut mapping, mut key_turn) = (0, false, true);
    let (mut watching, mut tag_keys, mut titled) = (false, 0, false);
    loop {
        match parser.next_token()?.0 {
            Event::StreamEnd => return Ok(false),
            Event::DocumentStart => {
                (mapping, key_turn, watching, tag_keys) = (false, true, false, 0)
            }
            Event::Alias(_) => return Ok(true),
            Event::Scalar(text, style, ..) => {
                let passed = depth == 1 && std::mem::take(&mut titled);
                if !passed && says_tag(&text) || depth == 0 && opens_with_tag_key(&text) {
                    return Ok(true);
                }
                if depth == 1 && mapping && key_turn {
                    titled = brains_title && text == "title";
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
                } else if watching && matches!(style, TScalarStyle::Literal | TScalarStyle::Folded)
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

/// Whether `text`, all a document holds, opens as a line that writes a tag key would.
fn opens_with_tag_key(text: &str) -> bool {
    text.split_once(':').is_some_and(|(key, _)| {
        TAG_KEYS
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case(key.trim()))
    })
}
