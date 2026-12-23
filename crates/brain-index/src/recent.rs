//! How a note's own dates and declarations change a search: a question that asks for the latest is
//! ordered by when each note was written, and a note another corrects or supersedes says so.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use jiff::civil::Date;

use crate::Hit;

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

/// The lowercased file stem of `path`: what a wikilink names a note by.
pub(crate) fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// A name as notes are matched by it: lowercased, with the final sigma written as the plain one,
/// since a name typed either way means the same note.
fn fold(name: &str) -> String {
    name.to_lowercase().replace('ς', "σ")
}

/// What a line of `supersedes` may name, the line itself first and then the link inside it: `[[x]]`,
/// or the `[x]` the flow list parser leaves of an unquoted one.
fn written_names(written: &str) -> impl Iterator<Item = &str> {
    let line = written.trim();
    let link = line
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(']'))
        .map(|link| {
            let link = link
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
                .unwrap_or(link);
            link.split(['|', '#']).next().unwrap_or_default().trim()
        });
    std::iter::once(line).chain(link)
}

/// The stems and the ids of the notes the declarations in `notes` can name: a name answers to a
/// path, an id, a file name or a file stem, and each of those has one of these.
pub(crate) fn named_by(notes: &[Named]) -> (Vec<String>, Vec<String>) {
    let mut stems = HashSet::new();
    let mut ids = HashSet::new();
    let mut take = |name: &str| {
        // A stem is lowercased as a whole name too, since Greek has a final sigma: the name is
        // lowercased before its stem or after it, as it is looked up either way.
        let lower = name.to_lowercase();
        for found in [stem(name), stem(&lower), lower.clone()] {
            // A stored stem ends in the final sigma its file name was lowercased to.
            if let Some(plain) = found.strip_suffix('σ') {
                stems.insert(format!("{plain}ς"));
            }
            stems.insert(found.replace('ς', "σ"));
            stems.insert(found);
        }
        if let Some(file) = Path::new(name).file_name() {
            stems.insert(file.to_string_lossy().to_lowercase());
        }
        ids.insert(lower);
    };
    for n in notes {
        n.corrects.iter().for_each(|c| take(c));
        for name in n
            .supersedes
            .iter()
            .flat_map(|s| s.lines())
            .flat_map(written_names)
        {
            take(name);
        }
    }
    (stems.into_iter().collect(), ids.into_iter().collect())
}

/// The note a name answers to: one that two notes answer to names neither.
fn only(found: &[usize]) -> Option<usize> {
    match found {
        [one] => Some(*one),
        _ => None,
    }
}

/// Each name a note in `notes` declares: the declaring note's place, the places of the notes that
/// answer to the name, and whether it is a correction. A note's correction comes before what it
/// supersedes.
fn answered(notes: &[Named]) -> Vec<(usize, Vec<usize>, bool)> {
    let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
    let mut files: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        for name in [Some(&n.path), n.id.as_ref()].into_iter().flatten() {
            exact.entry(fold(name)).or_default().push(i);
        }
        let path = Path::new(&n.path);
        for name in [path.file_name(), path.file_stem()].into_iter().flatten() {
            let name = fold(&name.to_string_lossy());
            files.entry(name).or_default().push(i);
        }
    }
    let answer = |found: Option<&Vec<usize>>| found.cloned().unwrap_or_default();
    // An id or a path first: a note at the vault root has its file name as its path.
    let named = |name: &str| {
        let key = fold(name);
        answer(exact.get(&key).or_else(|| files.get(&key)))
    };
    let mut names = Vec::new();
    for (over, n) in notes.iter().enumerate() {
        if let Some(name) = n.corrects.as_deref() {
            names.push((over, answer(exact.get(&fold(name))), true));
        }
        for written in n.supersedes.iter().flat_map(|s| s.lines()) {
            let found = written_names(written).map(named).find(|f| !f.is_empty());
            names.push((over, found.unwrap_or_default(), false));
        }
    }
    names
}

/// Every declaration in `notes` that one note answers to, as the declaring note's place and the
/// place of the one it names, and whether it is a correction.
fn declarations(notes: &[Named]) -> HashMap<(usize, usize), bool> {
    let mut declared: HashMap<(usize, usize), bool> = HashMap::new();
    for (over, found, correction) in answered(notes) {
        let Some(target) = only(&found) else {
            continue;
        };
        // A correction is by construction the later note, whatever the two dates say.
        let dates = (notes[over].said, notes[target].said);
        if correction || !matches!(dates, (Some(a), Some(b)) if a < b) {
            declared.entry((over, target)).or_insert(correction);
        }
    }
    declared
}

/// Of one day's notes the later written wins, then by path.
fn rank(n: &Named) -> (Option<Date>, (i64, Option<uuid::Uuid>), &str) {
    (n.said, n.written(), &n.path)
}

/// Which note each overtaken note is overtaken by, by path: the newest of those that declare it.
/// Names are resolved over every note, so they mean the same in each view, and a mark stands only
/// when the view holds both its notes.
pub(crate) fn overtakers(notes: &[Named]) -> HashMap<&str, &str> {
    let declared = declarations(notes);
    let mut marks: HashMap<usize, usize> = HashMap::new();
    for &(over, target) in declared.keys() {
        // A pair naming each other marks neither, and so does a note naming itself.
        let mutual = declared.contains_key(&(target, over));
        if mutual || !(notes[over].seen && notes[target].seen) {
            continue;
        }
        let held = marks.entry(target).or_insert(over);
        if rank(&notes[over]) > rank(&notes[*held]) {
            *held = over;
        }
    }
    marks
        .into_iter()
        .map(|(target, over)| (notes[target].path.as_str(), notes[over].path.as_str()))
        .collect()
}

/// What goes with the notes at `kept` for a reader who is to know nothing of them. First, every
/// note that declares one, directly or through others, by a name it answers to among others and
/// whatever the dates say, and every note declaring a name no note answers to, since it may mean
/// one of them. Second, every note that shares a history with any of those: what one of them
/// replaces, whatever else replaces that, and so on to the end of every branch.
pub(crate) fn kept_with<'a>(
    notes: &'a [Named],
    kept: &HashSet<String>,
) -> (HashSet<&'a str>, HashSet<&'a str>) {
    let names = answered(notes);
    // From each declaring note to every note it may mean.
    let declared: Vec<(usize, usize)> = (names.iter())
        .flat_map(|(over, found, _)| found.iter().map(|&target| (*over, target)))
        .collect();
    // `set` and all it leads to over `steps`.
    let grown = |mut set: HashSet<usize>, steps: &[(usize, usize)]| loop {
        let more: Vec<usize> = (steps.iter())
            .filter(|(from, to)| set.contains(from) && !set.contains(to))
            .map(|&(_, to)| to)
            .collect();
        if more.is_empty() {
            return set;
        }
        set.extend(more);
    };
    let up: Vec<(usize, usize)> = declared.iter().map(|&(over, to)| (to, over)).collect();
    let unnamed = (names.iter())
        .filter(|(_, found, _)| found.is_empty())
        .map(|&(over, ..)| over);
    let marked = (0..notes.len())
        .filter(|&i| kept.contains(&notes[i].path))
        .chain(unnamed)
        .collect();
    let held = grown(marked, &up);
    // A history is everything joined to it, by either end, however it branches.
    let shared = grown(held.clone(), &[declared.as_slice(), &up].concat());
    let paths = |set: HashSet<usize>| set.into_iter().map(|i| notes[i].path.as_str()).collect();
    (paths(held), paths(shared))
}

/// The notes of `paths` that stand now. One that declares another, directly or through notes of
/// any name, shares its history, and so do two that correct one note. The newest that none of them
/// declares stands for a history. Superseding a common note outside `paths` joins nothing.
pub(crate) fn standing<'a>(notes: &[Named], paths: &[&'a str]) -> Vec<&'a str> {
    let at: HashMap<&str, usize> = notes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.seen)
        .map(|(i, n)| (n.path.as_str(), i))
        .collect();
    let declared = declarations(notes);
    let mut names: HashMap<usize, Vec<(usize, bool)>> = HashMap::new();
    for (&(over, target), &correction) in &declared {
        if !declared.contains_key(&(target, over)) && notes[over].seen && notes[target].seen {
            names.entry(over).or_default().push((target, correction));
        }
    }
    let places: Vec<Option<usize>> = paths.iter().map(|p| at.get(p).copied()).collect();
    // Each path's note and every note it declares, or only corrects, directly or through others.
    let reach = |place: Option<usize>, corrections_only: bool| {
        let mut seen = HashSet::new();
        let mut left: Vec<usize> = place.into_iter().collect();
        while let Some(i) = left.pop() {
            if seen.insert(i) {
                left.extend(
                    (names.get(&i).into_iter().flatten())
                        .filter(|(_, correction)| *correction || !corrections_only)
                        .map(|&(target, _)| target),
                );
            }
        }
        seen
    };
    let reached: Vec<HashSet<usize>> = places.iter().map(|&p| reach(p, false)).collect();
    let corrected: Vec<HashSet<usize>> = places.iter().map(|&p| reach(p, true)).collect();
    // Each path's history, by the first path found in it.
    let mut history: Vec<usize> = (0..paths.len()).collect();
    for i in 0..paths.len() {
        for j in 0..i {
            let declares = |a: usize, b: usize| places[b].is_some_and(|p| reached[a].contains(&p));
            let one_original = !corrected[i].is_disjoint(&corrected[j]);
            if one_original || declares(i, j) || declares(j, i) {
                let (from, to) = (history[i], history[j]);
                history.iter_mut().for_each(|h| {
                    if *h == from {
                        *h = to;
                    }
                });
            }
        }
    }
    let overtaken = |i: usize| {
        places[i].is_some_and(|p| (0..paths.len()).any(|j| j != i && reached[j].contains(&p)))
    };
    let mut stands: HashMap<usize, usize> = HashMap::new();
    for i in (0..paths.len()).filter(|&i| !overtaken(i)) {
        let held = stands.entry(history[i]).or_insert(i);
        if places[i].map(|p| rank(&notes[p])) > places[*held].map(|p| rank(&notes[p])) {
            *held = i;
        }
    }
    // A history that declares itself round has no newest, so all of it stands.
    (0..paths.len())
        .filter(|&i| stands.get(&history[i]).is_none_or(|&s| s == i))
        .map(|i| paths[i])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Named, about_past, latest, standing};

    /// A note at `path`, written at `ns`, that declares it corrects `corrects`.
    fn note(path: &str, ns: i64, corrects: Option<&str>) -> Named {
        Named {
            path: path.into(),
            id: None,
            said: None,
            corrects: corrects.map(Into::into),
            supersedes: None,
            seen: true,
            file_ns: ns * 1_000_000,
        }
    }

    #[test]
    fn a_superseding_note_stands_for_what_it_supersedes() {
        let mut new = note("new.md", 2, None);
        new.supersedes = Some("old.md".into());
        let notes = [note("old.md", 1, None), new];
        assert_eq!(standing(&notes, &["new.md", "old.md"]), ["new.md"]);
    }

    #[test]
    fn a_history_runs_through_a_note_of_another_name() {
        let notes = [
            note("a.md", 1, None),
            note("between.md", 2, Some("a.md")),
            note("c.md", 3, Some("between.md")),
        ];
        assert_eq!(standing(&notes, &["a.md", "c.md"]), ["c.md"]);
    }

    #[test]
    fn one_note_declaring_two_of_a_name_does_not_join_them() {
        let mut over = note("over.md", 3, None);
        over.supersedes = Some("a.md\nb.md".into());
        let notes = [note("a.md", 1, None), note("b.md", 2, None), over];
        assert_eq!(standing(&notes, &["a.md", "b.md"]), ["a.md", "b.md"]);
    }

    #[test]
    fn notes_that_declare_each_other_or_a_circle_all_stand() {
        let pair = [note("a.md", 1, Some("b.md")), note("b.md", 2, Some("a.md"))];
        assert_eq!(standing(&pair, &["a.md", "b.md"]), ["a.md", "b.md"]);
        let circle = [
            note("a.md", 1, Some("c.md")),
            note("b.md", 2, Some("a.md")),
            note("c.md", 3, Some("b.md")),
        ];
        let all = ["a.md", "b.md", "c.md"];
        assert_eq!(standing(&circle, &all), all);
    }

    #[test]
    fn corrections_of_a_placeholder_stay_two() {
        let notes = [note("a.md", 1, Some("")), note("b.md", 2, Some(""))];
        assert_eq!(standing(&notes, &["a.md", "b.md"]), ["a.md", "b.md"]);
    }

    #[test]
    fn corrections_meet_through_notes_of_another_name() {
        let notes = [
            note("o.md", 1, None),
            note("c1.md", 2, Some("o.md")),
            note("c2.md", 3, Some("o.md")),
            note("d.md", 4, Some("c1.md")),
        ];
        assert_eq!(standing(&notes, &["c2.md", "d.md"]), ["d.md"]);
    }

    #[test]
    fn a_hidden_correction_stands_for_nothing() {
        let mut between = note("between.md", 2, Some("a.md"));
        between.seen = false;
        let notes = [
            note("a.md", 1, None),
            between,
            note("c.md", 3, Some("between.md")),
        ];
        assert_eq!(standing(&notes, &["a.md", "c.md"]), ["a.md", "c.md"]);
    }

    #[test]
    fn two_notes_that_supersede_a_third_of_another_name_stay_two() {
        let mut one = note("one.md", 2, None);
        one.supersedes = Some("card.md".into());
        let mut two = note("two.md", 3, None);
        two.supersedes = Some("card.md".into());
        let notes = [note("card.md", 1, None), one, two];
        assert_eq!(
            standing(&notes, &["one.md", "two.md"]),
            ["one.md", "two.md"]
        );
    }

    #[test]
    fn a_pair_declaring_each_other_overtakes_neither() {
        let mut a = note("a.md", 2, None);
        a.supersedes = Some("b.md\nd.md".into());
        let notes = [a, note("b.md", 3, Some("a.md")), note("d.md", 1, None)];
        assert_eq!(
            standing(&notes, &["a.md", "b.md", "d.md"]),
            ["a.md", "b.md"]
        );
    }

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
            "what were the opening hours in October",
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
            "kiln shelf minimum gap",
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
