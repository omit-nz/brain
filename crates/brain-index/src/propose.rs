//! brain proposes a newer note as replacing an older one on its subject when the two disagree on a
//! price or a percentage. It reads only words and numbers the index holds, never asks a model, and
//! never settles a pair: the person accepts or refuses it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use brain_note::is_post;
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::OptionalExtension;
use uuid::Uuid;

use crate::Index;
use crate::recent::{self, Named};
use crate::search::{Scope, config};
use crate::store::{PROPOSALS_READ, Store};
use crate::values::{self, Value};

/// How many touched notes one batch checks.
pub const BATCH: usize = 200;
/// How many proposals one checked note makes, the nearest in date first.
const PER_NOTE: usize = 3;

/// What one batch did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batch {
    pub checked: usize,
    pub written: usize,
    pub dropped: usize,
    /// Whether history holds touched notes this batch left for the next.
    pub more: bool,
}

/// Checks the notes touched since the last batch, at most `limit`, against the notes on their
/// subject, and writes what it proposes and drops with how far it read, at once.
pub fn batch(data: &Path, limit: usize, today: Date, now: Timestamp) -> anyhow::Result<Batch> {
    let idx = Index::open(data)?;
    let mut store = Store::open(data)?;
    let read: i64 = store
        .meta(PROPOSALS_READ)?
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(0);
    // Taken before the touched notes, so a row written between the two is read next time.
    let end: i64 =
        idx.conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM store.history", [], |r| {
                r.get(0)
            })?;
    let touched = store.touched_since(read, limit)?;
    let mut pass = Pass::new(&idx, today)?;
    let (mut propose, mut drop) = (BTreeSet::new(), BTreeSet::new());
    let (mut checked, mut read_to, mut waiting) = (0, read, false);
    for &(row, note) in &touched {
        match pass.state(&note)? {
            State::Gone => {}
            State::Unindexed => {
                waiting = true;
                break;
            }
            State::Held(n) => {
                checked += 1;
                for (newer, older) in pass.proposals(n)? {
                    let pair = (pass.notes[newer].record, pass.notes[older].record);
                    if !propose.contains(&(pair.1, pair.0)) {
                        propose.insert(pair);
                    }
                }
                for (from, to) in pass.open_rows(&note)? {
                    let (Some(&a), Some(&b)) = (pass.at.get(&from), pass.at.get(&to)) else {
                        // A note the index no longer holds keeps its proposal until it is back.
                        continue;
                    };
                    if pass.pair(a, b)? != Some((a, b)) {
                        drop.insert((from, to));
                    }
                }
            }
        }
        read_to = row;
    }
    let more = !waiting && touched.len() == limit;
    if !waiting && !more {
        read_to = read_to.max(end);
    }
    let propose: Vec<(Uuid, Uuid)> = propose.into_iter().collect();
    let drop: Vec<(Uuid, Uuid)> = drop.into_iter().collect();
    if read_to != read || !propose.is_empty() || !drop.is_empty() {
        store.write_proposals(&propose, &drop, read_to, now)?;
    }
    Ok(Batch {
        checked,
        written: propose.len(),
        dropped: drop.len(),
        more,
    })
}

enum State {
    /// The store says the note is gone, or the index chose not to hold it.
    Gone,
    /// The store holds words the index does not hold yet.
    Unindexed,
    /// The note, by its place in `Pass::notes`.
    Held(usize),
}

/// What one note says that a pair is decided on.
struct Said {
    title: String,
    values: BTreeSet<Value>,
    words: HashSet<String>,
}

/// The words of `text` as `subject` splits them, lowercased.
fn words(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(str::to_lowercase)
}

/// One batch's view of the index: every note's names and dates, read once, and each note's words
/// and subject read when a pair first needs them.
struct Pass<'a> {
    idx: &'a Index,
    notes: Vec<Named>,
    at: HashMap<Uuid, usize>,
    by_path: HashMap<String, usize>,
    /// The notes whose title holds each word.
    titled: HashMap<String, Vec<usize>>,
    /// Both ways round, each pair a `corrects:` or `supersedes:` line declares.
    declared: HashSet<(usize, usize)>,
    said: HashMap<usize, Said>,
    subjects: HashMap<usize, Option<HashSet<String>>>,
}

impl<'a> Pass<'a> {
    fn new(idx: &'a Index, today: Date) -> anyhow::Result<Pass<'a>> {
        let notes = idx.named(config(Scope::Mine).items_table, today)?;
        let at: HashMap<Uuid, usize> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.record, i))
            .collect();
        let by_path = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.clone(), i))
            .collect();
        let mut titled: HashMap<String, Vec<usize>> = HashMap::new();
        {
            let mut st = idx.conn.prepare("SELECT note, title FROM main.notes")?;
            let rows = st.query_map([], |r| {
                Ok((crate::record_id(r, 0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (note, title) = row?;
                let Some(&i) = at.get(&note) else { continue };
                for w in words(&title).collect::<HashSet<_>>() {
                    titled.entry(w).or_default().push(i);
                }
            }
        }
        let declared = recent::declared_lines(&notes)
            .into_iter()
            .flat_map(|(a, _, b)| [(a, b), (b, a)])
            .collect();
        Ok(Pass {
            idx,
            notes,
            at,
            by_path,
            titled,
            declared,
            said: HashMap::new(),
            subjects: HashMap::new(),
        })
    }

    fn state(&self, note: &Uuid) -> anyhow::Result<State> {
        let row: Option<(bool, bool)> = self
            .idx
            .conn
            .query_row(
                "SELECT s.here = 1 AND s.missed = 0
                          AND NOT EXISTS(SELECT 1 FROM main.skipped k WHERE k.path = s.path),
                        EXISTS(SELECT 1 FROM main.notes n
                               WHERE n.note = s.id AND n.hash = s.file_hash)
                 FROM store.notes s WHERE s.id = ?1",
                [note.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match (row, self.at.get(note)) {
            (Some((true, true)), Some(&i)) => State::Held(i),
            (Some((true, false)), _) => State::Unindexed,
            _ => State::Gone,
        })
    }

    fn said(&mut self, i: usize) -> anyhow::Result<&Said> {
        if !self.said.contains_key(&i) {
            let (title, body): (String, String) = self.idx.conn.query_row(
                "SELECT n.title, c.body FROM main.notes n JOIN notes_content c ON c.id = n.id
                 WHERE n.note = ?1",
                [self.notes[i].record.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let text = format!("{title}\n{body}");
            let said = Said {
                values: values::values(&text),
                words: words(&text).collect(),
                title,
            };
            self.said.insert(i, said);
        }
        Ok(&self.said[&i])
    }

    /// The notes on `i`'s subject by its title: none when fewer than two of its words are held.
    fn subject(&mut self, i: usize) -> anyhow::Result<Option<&HashSet<String>>> {
        if !self.subjects.contains_key(&i) {
            let title = self.said(i)?.title.clone();
            let config = config(Scope::Mine);
            let held = self.idx.held_words(&title, config)?;
            let subject = if held.len() < 2 {
                None
            } else {
                Some(self.idx.subject_of(&held, config)?)
            };
            self.subjects.insert(i, subject);
        }
        Ok(self.subjects[&i].as_ref())
    }

    /// The pair rule: `(newer, older)` when brain proposes the newer replaces the older, by the
    /// plan's ordered list.
    fn pair(&mut self, a: usize, b: usize) -> anyhow::Result<Option<(usize, usize)>> {
        let (Some(said_a), Some(said_b)) = (self.notes[a].said, self.notes[b].said) else {
            return Ok(None);
        };
        if said_a == said_b {
            return Ok(None);
        }
        let (newer, older) = if said_a > said_b { (a, b) } else { (b, a) };
        let post = |i: usize| is_post(Path::new(&self.notes[i].path));
        if post(newer) != post(older) {
            return Ok(None);
        }
        let older_path = self.notes[older].path.clone();
        if !self
            .subject(newer)?
            .is_some_and(|s| s.contains(&older_path))
        {
            return Ok(None);
        }
        if self.declared.contains(&(newer, older)) {
            return Ok(None);
        }
        let old = self.said(older)?.values.clone();
        let new = &self.said(newer)?.values;
        Ok(values::differing(&old, new).map(|_| (newer, older)))
    }

    /// The pairs `n` makes with notes on its subject that no row names either way, the nearest
    /// in date first, as `(newer, older)`.
    fn proposals(&mut self, n: usize) -> anyhow::Result<Vec<(usize, usize)>> {
        let subject = self.subject(n)?.cloned().unwrap_or_default();
        let mut candidates: BTreeSet<usize> = subject
            .iter()
            .filter_map(|path| self.by_path.get(path).copied())
            .collect();
        candidates.extend(self.later_titles_held(n)?);
        let rowed = self.rowed(&self.notes[n].record)?;
        let mut found = Vec::new();
        for c in candidates {
            if c == n || rowed.contains(&self.notes[c].record) {
                continue;
            }
            if let Some((newer, older)) = self.pair(n, c)?
                && let (Some(a), Some(b)) = (self.notes[n].said, self.notes[c].said)
            {
                let apart = a.until(b)?.get_days().abs();
                found.push((apart, self.notes[c].path.clone(), (newer, older)));
            }
        }
        found.sort();
        Ok(found
            .into_iter()
            .take(PER_NOTE)
            .map(|(_, _, p)| p)
            .collect())
    }

    /// The later notes whose subject may hold `n`: a subject is notes holding two words of the
    /// title, so `n` holds at least two of theirs. Their own subject decides, in `pair`; this
    /// finds them when `n` arrives after they were checked.
    fn later_titles_held(&mut self, n: usize) -> anyhow::Result<Vec<usize>> {
        let Some(said) = self.notes[n].said else {
            return Ok(Vec::new());
        };
        let mut held: HashMap<usize, usize> = HashMap::new();
        self.said(n)?;
        for w in &self.said[&n].words {
            for &c in self.titled.get(w).into_iter().flatten() {
                *held.entry(c).or_default() += 1;
            }
        }
        Ok(held
            .into_iter()
            .filter(|&(c, count)| count >= 2 && self.notes[c].said.is_some_and(|d| d > said))
            .map(|(c, _)| c)
            .collect())
    }

    /// The notes any supersessions row joins to `note`, either way and in any state.
    fn rowed(&self, note: &Uuid) -> anyhow::Result<HashSet<Uuid>> {
        let mut st = self.idx.conn.prepare(
            "SELECT to_note FROM store.supersessions WHERE from_note = ?1
             UNION SELECT from_note FROM store.supersessions WHERE to_note = ?1",
        )?;
        let rows = st.query_map([note.to_string()], |r| crate::record_id(r, 0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The proposed rows with `note` on either side, as `(newer, older)`.
    fn open_rows(&self, note: &Uuid) -> anyhow::Result<Vec<(Uuid, Uuid)>> {
        let mut st = self.idx.conn.prepare(
            "SELECT from_note, to_note FROM store.supersessions
             WHERE state = 'proposed' AND kind = 'supersedes' AND (from_note = ?1 OR to_note = ?1)",
        )?;
        let rows = st.query_map([note.to_string()], |r| {
            Ok((crate::record_id(r, 0)?, crate::record_id(r, 1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
