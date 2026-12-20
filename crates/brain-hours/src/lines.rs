//! What the person decided, as their sessions quote it in rooms: "<name> 09:14: ...". A line
//! says which client the minute it names was for. Its words are held for one pass and never
//! written anywhere.

use std::collections::BTreeSet;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::classify::SIGNAL_WINDOW_MS;

/// How much later than its post a quoted time may be and still be that day's: clocks differ.
const SKEW: SignedDuration = SignedDuration::from_mins(5);

/// A longer sentence quotes nobody. A decision line is a sentence of a few hundred bytes, and a
/// post is anyone's to write: a megabyte with no sentence end in it is not one.
const SENTENCE_BYTES: usize = 1000;

/// One quote of the person at a minute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The start of the minute quoted.
    pub at_ms: i64,
    pub room: String,
    /// The sentence the quote is in.
    pub text: String,
}

/// The lines in `posts`, each a post's time, room and body, that quote `name` at a time of day.
/// A time is on the post's day in `tz`, or the day before when that would be after the post. A
/// post quoting one minute twice gives one line, which holds each sentence once.
pub fn lines(posts: &[(Timestamp, &str, &str)], name: &str, tz: &TimeZone) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for (posted, room, body) in posts {
        let from = out.len();
        let mut held = BTreeSet::new();
        for (hour, minute, text) in stamps(body, name) {
            let Some(at_ms) = minute_of(*posted, hour, minute, tz) else {
                continue;
            };
            if !held.insert((at_ms, text.as_ptr())) {
                continue;
            }
            match out[from..].iter_mut().find(|l| l.at_ms == at_ms) {
                Some(line) => {
                    line.text.push(' ');
                    line.text.push_str(text);
                }
                None => out.push(Line {
                    at_ms,
                    room: (*room).to_string(),
                    text: text.to_string(),
                }),
            }
        }
    }
    out
}

/// Every "<name> HH:MM" or "<name>'s HH:MM" in `body`, with the sentence it is in. The name is
/// a whole word in any case, and the time ends at anything but a letter or a digit.
fn stamps<'a>(body: &'a str, name: &str) -> Vec<(i8, i8, &'a str)> {
    let mut out = Vec::new();
    let mut before = None;
    // Where the sentence being read starts, and where it ends once that was looked for: `None`
    // when it runs past `SENTENCE_BYTES`. Looked for once a sentence, so a post is read once.
    let mut from = 0;
    let mut sentence = None;
    for (at, c) in body.char_indices() {
        let starts_word = !before.is_some_and(|(_, b)| char::is_alphanumeric(b));
        if before.is_some_and(|(i, b)| ends_sentence(body, i, b)) {
            from = at;
        }
        before = Some((at, c));
        if !starts_word {
            continue;
        }
        let Some((hour, minute, rest)) = after_name(&body[at..], name).and_then(time) else {
            continue;
        };
        let end = body.len() - rest.len();
        let to = match sentence {
            Some((start, to)) if start == from => to,
            _ => {
                // The cap is on the words: space before or after them is not counted, and is read
                // past the cap up to the first thing that is not space, which may end the sentence.
                let start = body.len() - body[from..].trim_start().len();
                let limit = start + SENTENCE_BYTES;
                let mut past = false;
                let found = rest
                    .char_indices()
                    .map(|(i, c)| (end + i, c))
                    .take_while(|&(i, c)| {
                        let read = !past;
                        past = i > limit && !c.is_whitespace();
                        read
                    })
                    .find(|(i, c)| ends_sentence(body, *i, *c))
                    .map(|(i, c)| i + usize::from(c == '.'));
                // Read past the cap with no end found: over, and measured no further.
                let to = found
                    .or((!past).then_some(body.len()))
                    .filter(|to| body[start..*to].trim_end().len() <= SENTENCE_BYTES);
                sentence = Some((from, to));
                to
            }
        };
        if let Some(to) = to {
            out.push((hour, minute, body[from..to].trim()));
        }
    }
    out
}

/// A line break (either half of one written as two), a semicolon, or a full stop that ends a word.
fn ends_sentence(body: &str, at: usize, c: char) -> bool {
    let next = body[at + c.len_utf8()..].chars().next();
    matches!(c, '\n' | '\r' | ';') || (c == '.' && next.is_none_or(char::is_whitespace))
}

/// What follows `name`, in any case, at the start of `s`.
fn after_name<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = s.chars();
    for n in name.chars() {
        let c = rest.next()?;
        if !c.to_lowercase().eq(n.to_lowercase()) {
            return None;
        }
    }
    (!name.is_empty()).then_some(rest.as_str())
}

/// The time of day `s` opens with after an optional `'s` and a space, and what follows it.
fn time(s: &str) -> Option<(i8, i8, &str)> {
    let s = s.strip_prefix("'s").or(s.strip_prefix("’s")).unwrap_or(s);
    let spaced = s.trim_start_matches(' ');
    if spaced.len() == s.len() {
        return None;
    }
    let (hour, rest) = spaced.split_once(':')?;
    let minute = rest.get(..2)?;
    let rest = &rest[2..];
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let ok = matches!(hour.len(), 1 | 2)
        && digits(hour)
        && digits(minute)
        && !rest.chars().next().is_some_and(char::is_alphanumeric);
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (ok && hour < 24 && minute < 60).then_some((hour, minute, rest))
}

fn minute_of(posted: Timestamp, hour: i8, minute: i8, tz: &TimeZone) -> Option<i64> {
    let day = posted.to_zoned(tz.clone()).date();
    // A time the clocks skipped that day is taken as `jiff` takes it, an hour on.
    let on = |day: Date| {
        let local = day.at(hour, minute, 0, 0).to_zoned(tz.clone());
        local.ok().map(|z| z.timestamp())
    };
    let same = on(day)?;
    let at = match same > posted + SKEW {
        true => on(day.yesterday().ok()?)?,
        false => same,
    };
    Some(at.as_millisecond())
}

/// The client a post names for its room when its whole body is `client: <id or name>`.
pub fn client_line(body: &str) -> Option<&str> {
    let value = body.trim().strip_prefix("client: ")?.trim();
    (!value.contains('\n')).then_some(value)
}

/// One pass's lines, and each room's client lines: room, when posted, value.
#[derive(Debug, Clone, Default)]
pub struct Lines {
    lines: Vec<Line>,
    clients: Vec<(String, i64, String)>,
}

impl Lines {
    pub fn new(lines: Vec<Line>, clients: Vec<(String, i64, String)>) -> Lines {
        Lines { lines, clients }
    }

    /// The lines at the newest minute quoted in the ten minutes up to `at_ms`, and for each of
    /// their rooms the client its newest client line posted by the end of that minute names.
    pub fn at(&self, at_ms: i64) -> (Vec<Line>, Vec<(String, String)>) {
        let window = at_ms - SIGNAL_WINDOW_MS..=at_ms;
        let inside = self.lines.iter().filter(|l| window.contains(&l.at_ms));
        let Some(newest) = inside.map(|l| l.at_ms).max() else {
            return Default::default();
        };
        let lines: Vec<Line> = self
            .lines
            .iter()
            .filter(|l| l.at_ms == newest)
            .cloned()
            .collect();
        let client = |room: &str| {
            let by_then = self
                .clients
                .iter()
                .filter(|(r, posted, _)| r == room && *posted < newest + 60_000);
            let newest = by_then.max_by_key(|(_, posted, _)| *posted)?;
            Some((room.to_string(), newest.2.clone()))
        };
        let clients = lines.iter().filter_map(|l| client(&l.room)).collect();
        (lines, clients)
    }
}
