//! How a note's own dates and declarations change a search: a question that asks for the latest is
//! ordered by when each note was written, and a note another corrects or supersedes says so.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use jiff::civil::Date;

use crate::{Hit, Link};

const LATEST_OF: [&str; 5] = ["decision", "ruling", "note", "change", "update"];

/// Whether `text` asks for the latest decision, ruling, note, change or update, and what it asks
/// about: the words after the first "on", "about" or "for" that follows, or with none of those
/// every word that follows, if any are left.
pub(crate) fn latest(text: &str) -> Option<Option<String>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let plain: Vec<String> = words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect();
    let after = (0..plain.len()).find_map(|i| {
        let from = match plain[i].as_str() {
            "latest" | "newest" => i + 1,
            "recent" if i > 0 && plain[i - 1] == "most" => i + 1,
            _ => return None,
        };
        (from..plain.len().min(from + 3))
            .find(|&j| {
                let word = plain[j].strip_suffix('s').unwrap_or(&plain[j]);
                LATEST_OF.contains(&word)
            })
            .map(|j| j + 1)
    })?;
    let from = (after..plain.len())
        .find(|&i| matches!(plain[i].as_str(), "on" | "about" | "for"))
        .map_or(after, |i| i + 1);
    Some(Some(words[from..].join(" ")).filter(|t| !t.is_empty()))
}

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Whether `text` asks about a time gone: it names a date, a month it was in, a weekday, or says
/// "yesterday", "ago", "last week", "used to" and the like. Anything else asks about now.
pub(crate) fn about_past(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            let w = w.to_lowercase();
            let w = w.trim_end_matches("'s").trim_end_matches("\u{2019}s");
            w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned()
        })
        .collect();
    let at = |i: usize| words.get(i).map_or("", String::as_str);
    let then = |w: &str| WEEKDAYS.contains(&w) || brain_note::is_month(w);
    brain_note::first_date(text).is_some()
        || (0..words.len()).any(|i| match (at(i), at(i + 1)) {
            ("yesterday" | "ago" | "previously" | "originally", _) => true,
            ("in" | "of" | "since", next) => brain_note::is_month(next),
            ("last", next) => matches!(next, "week" | "month" | "year" | "time") || then(next),
            ("used", "to") | ("was", "it") | ("were", "they") => true,
            (w, _) => WEEKDAYS.contains(&w),
        })
}

/// The first of a note's candidate dates that has come.
pub(crate) fn said(candidates: Option<&str>, today: Date) -> Option<Date> {
    candidates?
        .split(' ')
        .filter_map(|d| d.parse().ok())
        .find(|d| *d <= today)
}

/// Orders the dated hits by when they were written, newest first, in the places dated hits already
/// hold; an undated hit keeps its place. Hits arrive in score order and the sort is stable, so
/// score breaks equal dates.
pub(crate) fn newest_first(hits: &mut [Hit]) {
    let places: Vec<usize> = (0..hits.len())
        .filter(|&i| hits[i].said.is_some())
        .collect();
    let mut dated: Vec<Hit> = places.iter().map(|&i| hits[i].clone()).collect();
    dated.sort_by_key(|hit| std::cmp::Reverse(hit.said));
    for (place, hit) in places.into_iter().zip(dated) {
        hits[place] = hit;
    }
}

/// One note as far as a declaration can name it.
pub(crate) struct Named {
    pub record: uuid::Uuid,
    pub path: String,
    pub id: Option<String>,
    pub said: Option<Date>,
    pub corrects: Option<String>,
    pub supersedes: Option<String>,
    /// Whether the search's view holds it.
    pub seen: bool,
    /// The earlier of when its file was made and last written: brain rewrites a file keeping its
    /// time, which on Linux makes it a new one.
    pub file_ns: i64,
}

impl Named {
    /// When the note was written, then its v7 id for two of one millisecond. brain's id says when
    /// it was minted, which a copy or a move leaves alone (an import mints one as it copies); a
    /// note without one has its file's time.
    fn written(&self) -> (i64, Option<uuid::Uuid>) {
        let minted = self
            .id
            .as_deref()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .filter(|id| id.get_version_num() == 7)
            .and_then(|id| {
                let (secs, nanos) = id.get_timestamp()?.to_unix();
                let ms = secs as i64 * 1_000 + i64::from(nanos) / 1_000_000;
                Some((ms, Some(id)))
            });
        minted.unwrap_or((self.file_ns / 1_000_000, None))
    }
}

/// The note a name answers to: one that two notes answer to names neither.
fn only(found: &[usize]) -> Option<usize> {
    match found {
        [one] => Some(*one),
        _ => None,
    }
}

/// Each note's path and frontmatter id, lowercased: what a `corrects:` line may name.
fn exact(notes: &[Named]) -> HashMap<String, Vec<usize>> {
    let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        for name in [Some(&n.path), n.id.as_ref()].into_iter().flatten() {
            exact.entry(name.to_lowercase()).or_default().push(i);
        }
    }
    exact
}

/// The note a `corrects:` line names, as search reads it.
pub(crate) fn corrected(notes: &[Named], line: &str) -> Option<uuid::Uuid> {
    only(exact(notes).get(&line.to_lowercase())?).map(|i| notes[i].record)
}

/// Each `(note, kind, named)` a note's `corrects:` or `supersedes:` line declares, by the names
/// search resolves them with, whatever the two notes' dates.
pub(crate) fn declared_lines(notes: &[Named]) -> Vec<(usize, Link, usize)> {
    let exact = exact(notes);
    let mut files: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        let path = Path::new(&n.path);
        for name in [path.file_name(), path.file_stem()].into_iter().flatten() {
            let name = name.to_string_lossy().to_lowercase();
            files.entry(name).or_default().push(i);
        }
    }
    let id_or_path = |name: &str| only(exact.get(&name.to_lowercase())?);
    // An id or a path first: a note at the vault root has its file name as its path.
    let named = |name: &str| {
        let key = name.to_lowercase();
        only(exact.get(&key).or_else(|| files.get(&key))?)
    };
    let superseded = |written: &str| {
        named(written.trim()).or_else(|| {
            // `[[x]]`, or the `[x]` the flow list parser leaves of an unquoted one.
            let link = written.trim().strip_prefix('[')?.strip_suffix(']')?;
            let link = link
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
                .unwrap_or(link);
            named(link.split(['|', '#']).next()?.trim())
        })
    };
    let mut lines = Vec::new();
    for (over, n) in notes.iter().enumerate() {
        if let Some(target) = n.corrects.as_deref().and_then(id_or_path) {
            lines.push((over, Link::Corrects, target));
        }
        for target in n
            .supersedes
            .iter()
            .flat_map(|s| s.lines())
            .filter_map(superseded)
        {
            lines.push((over, Link::Supersedes, target));
        }
    }
    lines
}

/// Which note each overtaken note is overtaken by, by path: the newest of those that declare it,
/// in a file's line or in a row the person told brain (`rows`, `(from, kind, to)`). Names are
/// resolved over every note, so they mean the same in each view, and a mark or a row stands only
/// when the view holds both its notes. A note with a `corrects` row means what the row says, so
/// its `corrects:` line is not resolved again. A copy takes the mark of what it copies, never one
/// by a note on its own copy chain or by one it says it overtakes.
pub(crate) fn overtakers<'a>(
    notes: &'a [Named],
    rows: &[(uuid::Uuid, Link, uuid::Uuid)],
) -> HashMap<&'a str, &'a str> {
    let at: HashMap<uuid::Uuid, usize> = notes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.record, i))
        .collect();
    // A row to a note the index no longer holds still says what its note's line means.
    let told_corrects: HashSet<usize> = rows
        .iter()
        .filter(|(_, kind, _)| *kind == Link::Corrects)
        .filter_map(|(from, _, _)| at.get(from).copied())
        .collect();
    let rows: Vec<(usize, Link, usize)> = rows
        .iter()
        .filter_map(|(from, kind, to)| Some((*at.get(from)?, *kind, *at.get(to)?)))
        .collect();
    let mut lines: HashSet<(usize, usize)> = HashSet::new();
    for (over, kind, target) in declared_lines(notes) {
        let stands = match kind {
            // A correction is by construction the later note, whatever the two dates say.
            Link::Corrects => !told_corrects.contains(&over),
            _ => !matches!((notes[over].said, notes[target].said), (Some(a), Some(b)) if a < b),
        };
        if stands {
            lines.insert((over, target));
        }
    }
    // What the person told brain needs no date: they said which is current, so a line saying
    // the reverse is the older word.
    let told: HashSet<(usize, usize)> = rows
        .iter()
        .filter(|(_, kind, _)| *kind != Link::CopyOf)
        .map(|&(from, _, to)| (from, to))
        .collect();
    let declared: HashSet<(usize, usize)> = lines
        .into_iter()
        .filter(|&(over, target)| !told.contains(&(target, over)))
        .chain(told.iter().copied())
        .collect();
    // Of one day's notes the later written wins, then by path.
    let rank = |i: usize| (notes[i].said, notes[i].written(), &notes[i].path);
    let mut direct: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(over, target) in &declared {
        // A pair naming each other marks neither, and so does a note naming itself.
        let mutual = declared.contains(&(target, over));
        if !mutual && notes[over].seen && notes[target].seen {
            direct.entry(target).or_default().push(over);
        }
    }
    let mut copies: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(copy, kind, of) in &rows {
        if kind == Link::CopyOf && notes[copy].seen && notes[of].seen {
            copies.entry(copy).or_default().push(of);
        }
    }
    // Everything `i` copies, through any number of copies, and `i` itself.
    let chain = |i: usize| {
        let mut seen = HashSet::from([i]);
        let mut next = vec![i];
        while let Some(c) = next.pop() {
            for &of in copies.get(&c).into_iter().flatten() {
                if seen.insert(of) {
                    next.push(of);
                }
            }
        }
        seen
    };
    (0..notes.len())
        .filter_map(|i| {
            let own = chain(i);
            // The direct marks of the note and of all it copies, but never one by a note on its
            // chain or by one it declares it overtakes; a ring ends as `chain` does.
            own.iter()
                .flat_map(|c| direct.get(c).into_iter().flatten().copied())
                .filter(|over| !own.contains(over) && !declared.contains(&(i, *over)))
                .max_by(|a, b| rank(*a).cmp(&rank(*b)))
                .map(|over| (notes[i].path.as_str(), notes[over].path.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{about_past, latest};

    #[test]
    fn only_the_trigger_phrases_trigger() {
        for yes in [
            "what was the latest decision we made on watering",
            "Newest rulings, please",
            "most recent change to the plan",
            "the latest watering decisions",
            "any latest updates?",
            // The third word after is the furthest that counts.
            "latest watering rota change",
        ] {
            assert!(latest(yes).is_some(), "{yes}");
        }
        for no in [
            "the latest.json file has a note",
            "how does the current vent setup work",
            "current decision on watering",
            "most recent version of the plan",
            "latest watering and planting decision",
            "a recent decision on watering",
            "latest watering and planting direction decision",
            "decision on the latest model",
        ] {
            assert_eq!(latest(no), None, "{no}");
        }
    }

    #[test]
    fn the_frame_is_removed_up_to_the_topic() {
        let topic = |q| latest(q).flatten();
        assert_eq!(
            topic("what was the latest decision we made on watering / planting direction for the orchard")
                .as_deref(),
            Some("watering / planting direction for the orchard")
        );
        assert_eq!(
            topic("most recent ruling about Sam").as_deref(),
            Some("Sam")
        );
        assert_eq!(topic("latest decision on"), None);
        assert_eq!(topic("latest decision?"), None);
        assert_eq!(
            topic("latest decision, orchard watering").as_deref(),
            Some("orchard watering")
        );
        assert_eq!(
            topic("latest decision orchard watering planting direction").as_deref(),
            Some("orchard watering planting direction")
        );
    }

    #[test]
    fn a_question_naming_a_past_time_is_about_the_past() {
        for q in [
            "what were the contract rates in October",
            "price on 2026-11-20",
            "price on 27 Nov 2026",
            "what did we say on Tuesday",
            "the plan yesterday",
            "last week's rota",
            "the rota last month",
            "what we used to charge",
            "was it a flat fee",
            "the price two weeks ago",
            "what we charged previously",
        ] {
            assert!(about_past(q), "{q}");
        }
    }

    #[test]
    fn a_question_about_now_is_not_about_the_past() {
        for q in [
            "what is the price now",
            "the plan today",
            "this week's rota",
            "price offer minimum floor",
            "may we book the hall",
            "what did we decide on hall rental",
            "what were the terms",
            "the last step of the setup",
            "meet consent screen before joining a call",
            "the latest decision on rental",
        ] {
            assert!(!about_past(q), "{q}");
        }
    }
}
