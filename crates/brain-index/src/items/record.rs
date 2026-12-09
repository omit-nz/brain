//! A source's record lines read one by one: each is a record, refused as bad, or held as newer
//! than this brain, so one bad line never costs the rest of the run.

use std::collections::BTreeMap;

use brain_note::hidden;
use jiff::fmt::temporal::SpanParser;
use jiff::tz::TimeZone;
use jiff::{SpanRound, Timestamp, Unit};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

pub const GIST_WORDS: usize = 60;
pub const TITLE_CHARS: usize = 120;
pub const ID_CHARS: usize = 200;
pub const LABEL_CHARS: usize = 120;
pub const NAME_CHARS: usize = 64;
pub const DIMS: usize = 16;
pub const KEYS: usize = 32;

const FIELDS: [&str; 10] = [
    "id", "rev", "at", "title", "gist", "link", "about", "measures", "no_ai", "gone",
];
const MEASURE_FIELDS: [&str; 5] = ["name", "value", "unit", "window", "dims"];

/// A record's revision: a time or a number, as its source counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rev {
    Time(Timestamp),
    Number(i64),
}

impl Rev {
    pub fn parse(v: &Value) -> Option<Rev> {
        match v {
            Value::String(s) => rfc3339(s).map(Rev::Time),
            _ => v.as_i64().map(Rev::Number),
        }
    }

    /// `None` when one is a time and the other a number: they do not compare.
    pub fn newer_than(&self, held: &Rev) -> Option<bool> {
        match (self, held) {
            (Rev::Time(a), Rev::Time(b)) => Some(a > b),
            (Rev::Number(a), Rev::Number(b)) => Some(a > b),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Company(String),
    Note(String),
    App(String),
    Release(String),
    Flag(String),
}

impl Key {
    fn of(kind: &str, value: String) -> Option<Key> {
        Some(match kind {
            "company" => Key::Company(value),
            "note" => Key::Note(value),
            "app" => Key::App(value),
            "release" => Key::Release(value),
            "flag" => Key::Flag(value),
            _ => return None,
        })
    }

    /// A key as a record's `about` and a reader's `about` both give it: of a kind this brain
    /// knows, at most 120 characters, and a note's as the id it names, in lower case.
    pub fn read(kind: &str, value: &str) -> Result<Key, &'static str> {
        let key = Key::of(kind, value.to_owned()).ok_or("a key is not one kind and its text")?;
        if value.chars().count() > LABEL_CHARS {
            return Err("a key is over 120 characters");
        }
        match key {
            Key::Note(id) => uuid::Uuid::parse_str(&id)
                .map(|id| Key::Note(id.to_string()))
                .map_err(|_| "a note key is not a note id"),
            key => Ok(key),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Key::Company(_) => "company",
            Key::Note(_) => "note",
            Key::App(_) => "app",
            Key::Release(_) => "release",
            Key::Flag(_) => "flag",
        }
    }

    pub fn value(&self) -> &str {
        match self {
            Key::Company(v) | Key::Note(v) | Key::App(v) | Key::Release(v) | Key::Flag(v) => v,
        }
    }
}

/// A number for the closed window `start` to `end`, `end` being its record's `at`.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub name: String,
    pub value: f64,
    pub unit: String,
    pub window: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub dims: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: String,
    pub rev: Rev,
    pub at: Option<Timestamp>,
    pub title: Option<String>,
    pub gist: Option<String>,
    pub link: Option<String>,
    pub about: Vec<Key>,
    pub measures: Vec<Measure>,
    pub no_ai: bool,
    pub gone: bool,
    pub content: [u8; 32],
}

impl Record {
    /// What names the item and its points, and so cannot be kept with a person's name in it: the
    /// id first, then the keys' values, and each measure's name, unit and dimensions.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        let keys = self.about.iter().map(Key::value);
        let measures = self
            .measures
            .iter()
            .flat_map(|m| measure_texts(&m.name, &m.unit, &m.dims));
        std::iter::once(self.id.as_str())
            .chain(keys)
            .chain(measures)
    }

    /// What the item says of itself in words, which can be dropped and leave the rest.
    pub fn words(&self) -> impl Iterator<Item = &str> {
        [&self.title, &self.gist]
            .into_iter()
            .flatten()
            .map(String::as_str)
    }
}

/// The texts of a measure: its name, its unit, and the names and values of its dimensions.
pub(super) fn measure_texts<'a>(
    name: &'a str,
    unit: &'a str,
    dims: &'a BTreeMap<String, String>,
) -> impl Iterator<Item = &'a str> {
    [name, unit]
        .into_iter()
        .chain(dims.iter().flat_map(|(k, v)| [k.as_str(), v.as_str()]))
}

/// `line` counts every line of the output from 1, blank ones included.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Record(Record),
    Bad { line: usize, why: &'static str },
    Newer { line: usize, what: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub lines: Vec<Line>,
    pub cursor: Option<String>,
}

enum Refused {
    Bad(&'static str),
    Newer(String),
}

use Refused::{Bad, Newer};

/// Reads a run's standard output; `key` is the store's `items.key`, which every content hash is
/// keyed with so a guessed record cannot be matched by its hash.
pub fn read_run(stdout: &str, key: &[u8; 32]) -> Run {
    let given: Vec<(usize, &str)> = (1..)
        .zip(stdout.lines())
        .filter(|(_, text)| !text.trim().is_empty())
        .collect();
    let mut run = Run {
        lines: Vec::new(),
        cursor: None,
    };
    for (i, &(line, text)) in given.iter().enumerate() {
        let Ok(Value::Object(fields)) = serde_json::from_str(text) else {
            run.lines.push(Line::Bad {
                line,
                why: "not a JSON object",
            });
            continue;
        };
        if fields.len() == 1 && fields.contains_key("cursor") {
            match &fields["cursor"] {
                Value::String(c) if i + 1 == given.len() => run.cursor = Some(c.clone()),
                _ => run.lines.push(Line::Bad {
                    line,
                    why: "a cursor that is not text on the last line",
                }),
            }
            continue;
        }
        let read = newer(&fields).map_or_else(|| record(fields, key), Err);
        run.lines.push(match read {
            Ok(r) => Line::Record(r),
            Err(Bad(why)) => Line::Bad { line, why },
            Err(Newer(what)) => Line::Newer { line, what },
        });
    }
    run
}

/// A field, key kind or measure field this brain does not know, looked for before any value so
/// that a newer source is said as one even where a value is also bad.
fn newer(fields: &Map<String, Value>) -> Option<Refused> {
    let objects = |name| {
        fields
            .get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .flat_map(Map::keys)
    };
    let field = fields.keys().find(|f| !FIELDS.contains(&f.as_str()));
    let kind = objects("about").find(|k| Key::of(k, String::new()).is_none());
    let measure = objects("measures").find(|f| !MEASURE_FIELDS.contains(&f.as_str()));
    field
        .map(|f| format!("field {f}"))
        .or(kind.map(|k| format!("key kind {k}")))
        .or(measure.map(|f| format!("measure field {f}")))
        .map(Newer)
}

fn record(mut fields: Map<String, Value>, key: &[u8; 32]) -> Result<Record, Refused> {
    let id = match fields.get("id") {
        Some(Value::String(id)) if !id.is_empty() => id.clone(),
        _ => return Err(Bad("id is not a non-empty string")),
    };
    if id.chars().count() > ID_CHARS {
        return Err(Bad("id is over 200 characters"));
    }
    // An id is traced as it is fenced, so it must be one escaping leaves as it is.
    if id
        .chars()
        .any(|c| matches!(c, '&' | '<' | '>' | '"') || c.is_control() || hidden(c))
    {
        return Err(Bad("id holds a character a fence would change"));
    }
    let rev = fields
        .get("rev")
        .and_then(Rev::parse)
        .ok_or(Bad("rev is neither an RFC 3339 time nor a whole number"))?;
    let at = match fields.get("at") {
        Some(Value::Null) => None,
        Some(Value::String(at)) => Some(rfc3339(at).ok_or(Bad(AT))?),
        _ => return Err(Bad(AT)),
    };
    let text = |name| match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(Bad("a title, gist or link that is not a string")),
    };
    let title = text("title")?;
    if title
        .as_ref()
        .is_some_and(|t| t.chars().count() > TITLE_CHARS)
    {
        return Err(Bad("title is over 120 characters"));
    }
    let gist = text("gist")?;
    if gist
        .as_ref()
        .is_some_and(|g| g.split_whitespace().count() > GIST_WORDS)
    {
        return Err(Bad("gist is over 60 words"));
    }
    let link = text("link")?;
    if link.as_deref().is_some_and(|l| !https(l)) {
        return Err(Bad("link is not an https address"));
    }
    let flag = |name| match fields.get(name) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(Bad("no_ai or gone is not a boolean")),
    };
    let (no_ai, gone) = (flag("no_ai")?, flag("gone")?);
    let about = match fields.get("about") {
        None => Vec::new(),
        Some(Value::Array(keys)) => keys.iter().map(read_key).collect::<Result<_, _>>()?,
        _ => return Err(Bad("about is not a list")),
    };
    if about.len() > KEYS {
        return Err(Bad("about holds over 32 keys"));
    }
    let measures = match fields.get("measures") {
        None => Vec::new(),
        Some(Value::Array(measures)) => measures
            .iter()
            .map(|m| measure(m, at.ok_or(Bad("a record with at: null carries measures"))?))
            .collect::<Result<_, _>>()?,
        _ => return Err(Bad("measures is not a list")),
    };

    if let Rev::Time(t) = rev {
        fields.insert("rev".into(), t.to_string().into());
    }
    if let Some(t) = at {
        fields.insert("at".into(), t.to_string().into());
    }
    let mut normal = Value::Object(fields);
    whole_numbers(&mut normal);
    let content = Sha256::new()
        .chain_update(key)
        .chain_update(normal.to_string())
        .finalize()
        .into();

    let record = Record {
        id,
        rev,
        at,
        title,
        gist,
        link,
        about,
        measures,
        no_ai,
        gone,
        content,
    };
    // An id is the source's own, and a number of 9 to 15 digits is an ordinary one: only an email
    // is refused in it. A title or a gist is judged by `take`, where it is known whether it is kept.
    if email(&seen(&record.id)) || record.labels().skip(1).any(identifier) {
        return Err(Bad(
            "an id, key, measure or dimension looks like an email or a phone number",
        ));
    }
    Ok(record)
}

const AT: &str = "at is missing, or neither null nor an RFC 3339 time";

/// RFC 3339 alone: jiff reads wider Temporal forms (no seconds, a space for `T`, a bracketed
/// zone), so the separators and the offset's form are checked here and jiff checks the digits.
fn rfc3339(s: &str) -> Option<Timestamp> {
    let fits = |text: &str, shape: &str| {
        text.len() == shape.len()
            && text
                .bytes()
                .zip(shape.bytes())
                .all(|(c, s)| s == b'_' || c.eq_ignore_ascii_case(&s))
    };
    let (stamp, rest) = s.split_at_checked(19)?;
    let offset = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    (fits(stamp, "____-__-__T__:__:__")
        && (fits(offset, "Z") || fits(offset, "+__:__") || fits(offset, "-__:__")))
    .then(|| s.parse().ok())
    .flatten()
}

/// The host is the authority without a `user@` before it or a `:port` after it.
fn https(link: &str) -> bool {
    link.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .and_then(|authority| authority.rsplit('@').next())
        .and_then(|host| host.split(':').next())
        .is_some_and(|host| !host.is_empty())
        && !link.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A key is one kind and its value: `{"app": "shop"}`.
fn read_key(v: &Value) -> Result<Key, Refused> {
    let Some((kind, value)) = v
        .as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.iter().next())
        .and_then(|(kind, value)| Some((kind, value.as_str()?)))
    else {
        return Err(Bad("a key is not one kind and its text"));
    };
    Key::read(kind, value).map_err(Bad)
}

/// A measure that is not an object has no name, and is refused for that.
fn measure(m: &Value, end: Timestamp) -> Result<Measure, Refused> {
    let name = short(m.get("name"), NAME_CHARS)
        .ok_or(Bad("a measure's name is not text of at most 64 characters"))?;
    let unit = short(m.get("unit"), NAME_CHARS)
        .ok_or(Bad("a measure's unit is not text of at most 64 characters"))?;
    let value = m
        .get("value")
        .and_then(Value::as_f64)
        .ok_or(Bad("a measure's value is not a number"))?;
    let (start, window) = m
        .get("window")
        .and_then(Value::as_str)
        .and_then(|w| window(w, end))
        .ok_or(Bad(
            "a measure's window is not a positive ISO 8601 duration",
        ))?;
    let dims = match m.get("dims") {
        Some(Value::Object(dims)) if dims.len() <= DIMS => dims
            .iter()
            .map(|(k, v)| dim(k, v))
            .collect::<Result<_, _>>()?,
        _ => return Err(Bad("dims is not an object of at most 16 dimensions")),
    };
    Ok(Measure {
        name,
        value,
        unit,
        window,
        start,
        end,
        dims,
    })
}

/// The window's start, and the window as stored: one with no years or months in whole seconds,
/// so `PT1H` and `PT60M` are one series; one with them as given, since a month has no one length.
fn window(given: &str, end: Timestamp) -> Option<(Timestamp, String)> {
    let span = SpanParser::new()
        .parse_span(given)
        .ok()
        .filter(|s| s.is_positive())?;
    let start = end.to_zoned(TimeZone::UTC).checked_sub(span).ok()?;
    let stored = if span.get_years() == 0 && span.get_months() == 0 {
        span.round(SpanRound::new().largest(Unit::Second).days_are_24_hours())
            .ok()?
    } else {
        span
    };
    Some((start.timestamp(), stored.to_string()))
}

fn short(v: Option<&Value>, most: usize) -> Option<String> {
    v?.as_str()
        .filter(|s| s.chars().count() <= most)
        .map(str::to_owned)
}

fn dim(name: &str, v: &Value) -> Result<(String, String), Refused> {
    if name.chars().count() > NAME_CHARS {
        return Err(Bad("a dimension's name is over 64 characters"));
    }
    let label = short(Some(v), LABEL_CHARS).ok_or(Bad(
        "a dimension's value is not text of at most 120 characters",
    ))?;
    Ok((name.to_owned(), label))
}

/// `text` as a person sees it: a full-width digit is a digit and a no-break space a space.
fn seen(text: &str) -> String {
    text.nfkc().collect()
}

/// Whether `text` looks like an email or a phone number.
pub(super) fn identifier(text: &str) -> bool {
    let seen = seen(text);
    email(&seen) || phone(&seen)
}

/// `ana@shop.example` anywhere in the label, as in `Ana <ana@shop.example>.`, and not
/// `shop@1.4.2`: something before the `@`, and after it an address ending in a name of letters.
fn email(label: &str) -> bool {
    label.match_indices('@').any(|(at, _)| {
        let domain = label[at + 1..]
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-')))
            .next()
            .unwrap_or_default()
            .trim_end_matches('.');
        at > 0
            && domain.rsplit_once('.').is_some_and(|(_, last)| {
                last.chars().count() >= 2 && last.chars().all(char::is_alphabetic)
            })
    })
}

/// 7 to 15 digits anywhere in the label, spaces, dashes and brackets between them, with a sign
/// of a phone number about them: a `tel:` or `+` before them, a separator among them, or 9 or
/// more digits. Every stretch of space-parted groups is judged, so a number beside a date or
/// another number is still found. A stretch starting with a date is not one, and since `.` is
/// not a separator, neither is a version. Nor is a hash: one token of hex digits with a letter
/// among them, or hex groups of 8, 4, 4, 4 and 12 a hyphen joins, as a UUID's. Anything else
/// joined to a run of digits leaves it to be judged.
fn phone(label: &str) -> bool {
    use GeneralCategory::*;
    let dash = |c: char| get_general_category(c) == DashPunctuation;
    let separator = |c: char| c.is_whitespace() || matches!(c, '(' | ')') || dash(c);
    let lower: Vec<char> = label.to_lowercase().replace("tel:", "+").chars().collect();
    let seen: String = lower
        .chunk_by(|a, b| (a.is_alphanumeric() || dash(*a)) == (b.is_alphanumeric() || dash(*b)))
        .flat_map(|joined| {
            let groups: Vec<&[char]> = joined.split(|&c| c == '-').collect();
            let uuid = groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
                && groups.iter().all(|g| g.iter().all(char::is_ascii_hexdigit));
            joined
                .chunk_by(|a, b| a.is_alphanumeric() == b.is_alphanumeric())
                .flat_map(move |token| {
                    let hex = token.iter().all(char::is_ascii_hexdigit)
                        && token.iter().any(|c| matches!(c, 'a'..='f'));
                    token
                        .iter()
                        .map(move |&c| if uuid || hex { 'x' } else { c })
                })
        })
        .collect();
    seen.split(|c: char| !(c == '+' || separator(c) || get_general_category(c) == DecimalNumber))
        .flat_map(|run| run.split('+').enumerate())
        .any(|(pluses, run)| {
            let groups: Vec<&str> = run.split_whitespace().collect();
            (0..groups.len()).any(|from| {
                (from..groups.len()).any(|to| {
                    let joined = groups[from..=to].join(" ");
                    let number = joined.trim_matches(separator);
                    let date = number.len() >= 10
                        && number.bytes().take(10).enumerate().all(|(i, b)| match i {
                            4 | 7 => b == b'-',
                            _ => b.is_ascii_digit(),
                        });
                    let digits = number.chars().filter(|&c| !separator(c)).count();
                    let marked = pluses > 0 || digits < number.chars().count();
                    !date && (7..=15).contains(&digits) && (marked || digits >= 9)
                })
            })
        })
}

/// Writes a number with no fractional part as an integer, so `212.0` and `212` hash alike.
fn whole_numbers(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if n.is_f64()
                && let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && (i64::MIN as f64..i64::MAX as f64).contains(&f)
            {
                *n = (f as i64).into();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(whole_numbers),
        Value::Object(fields) => fields.values_mut().for_each(whole_numbers),
        _ => {}
    }
}
