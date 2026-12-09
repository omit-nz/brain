//! brain proposes a newer note as replacing an older one on its subject when the two disagree on a
//! price or a percentage. It reads only words and numbers the index holds, never asks a model, and
//! never settles a pair: the person accepts or refuses it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use brain_note::is_post;
use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::OptionalExtension;
use uuid::Uuid;

use crate::Index;
use crate::recent::{self, Named};
use crate::search::{Scope, config, every_word};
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
    debug_assert!(limit > 0, "a batch of no notes never ends");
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
                    propose.insert((pass.notes[newer].record, pass.notes[older].record));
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
}

/// One batch's view of the index: every note's names and dates, read once, and each note's words
/// and subject read when a pair first needs them.
struct Pass<'a> {
    idx: &'a Index,
    notes: Vec<Named>,
    at: HashMap<Uuid, usize>,
    by_path: HashMap<String, usize>,
    /// The notes whose title holds each stem a subject can be made of, made when first asked.
    titled: Option<HashMap<String, Vec<usize>>>,
    /// Both ways round, each pair a `corrects:` or `supersedes:` line declares.
    declared: HashSet<(usize, usize)>,
    said: HashMap<usize, Said>,
    subjects: HashMap<usize, Option<HashSet<String>>>,
    /// The notes holding each title word, matched once a batch: titles share their words.
    holding: HashMap<String, Rc<HashSet<String>>>,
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
        let declared = recent::declared_lines(&notes)
            .into_iter()
            .flat_map(|(a, _, b)| [(a, b), (b, a)])
            .collect();
        Ok(Pass {
            idx,
            notes,
            at,
            by_path,
            titled: None,
            declared,
            said: HashMap::new(),
            subjects: HashMap::new(),
            holding: HashMap::new(),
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
            (Some((_, true)), Some(&i)) => State::Held(i),
            (Some((true, _)), _) => State::Unindexed,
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
                title,
            };
            self.said.insert(i, said);
        }
        Ok(&self.said[&i])
    }

    /// The notes on `i`'s subject by its title: none when fewer than two of its words are held.
    fn subject(&mut self, i: usize) -> anyhow::Result<Option<&HashSet<String>>> {
        if !self.subjects.contains_key(&i) {
            let title = self.said(i)?.title.to_lowercase();
            // A word the title repeats is one word.
            let mut seen = HashSet::new();
            let title: Vec<&str> = title
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| seen.insert(*w))
                .collect();
            let config = config(Scope::Mine);
            // As `held_words` finds them, each word matched once a batch.
            let mut held = Vec::new();
            for word in title.into_iter().filter(|w| w.chars().count() > 1) {
                if !self.holding.contains_key(word) {
                    let notes = self.idx.holding_all(word, config)?;
                    self.holding.insert(word.to_string(), Rc::new(notes));
                }
                let notes = &self.holding[word];
                if !notes.is_empty() {
                    held.push(Rc::clone(notes));
                }
            }
            held.sort_by_key(|h| h.len());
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
        let old = self.said(older)?.values.clone();
        if values::differing(&old, &self.said(newer)?.values).is_none() {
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
        Ok(Some((newer, older)))
    }

    /// The pairs `n` makes with notes on its subject that no row names either way, the nearest
    /// in date first, as `(newer, older)`.
    fn proposals(&mut self, n: usize) -> anyhow::Result<Vec<(usize, usize)>> {
        // A note stating no price or percentage disagrees with none.
        if self.said(n)?.values.is_empty() {
            return Ok(Vec::new());
        }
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
        let title = self.said(n)?.title.clone();
        let text = format!("{title}\n{}", self.body(n)?);
        let stems = self.stems(&text)?;
        let titled = self.titled()?;
        let mut held: HashMap<usize, usize> = HashMap::new();
        for stem in &stems {
            for &c in titled.get(stem).into_iter().flatten() {
                *held.entry(c).or_default() += 1;
            }
        }
        Ok(held
            .into_iter()
            .filter(|&(c, count)| count >= 2 && self.notes[c].said.is_some_and(|d| d > said))
            .map(|(c, _)| c)
            .collect())
    }

    fn body(&self, i: usize) -> anyhow::Result<String> {
        Ok(self.idx.conn.query_row(
            "SELECT c.body FROM main.notes n JOIN notes_content c ON c.id = n.id
             WHERE n.note = ?1",
            [self.notes[i].record.to_string()],
            |r| r.get(0),
        )?)
    }

    /// The stems of `text` as the index splits and stems a note's words.
    fn stems(&self, text: &str) -> anyhow::Result<HashSet<String>> {
        self.stemmer()?;
        let c = &self.idx.conn;
        c.execute(
            "INSERT INTO temp.propose_text(rowid, t) VALUES (1, ?1)",
            [text],
        )?;
        let stems = c
            .prepare("SELECT term FROM temp.propose_text_vocab")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>();
        c.execute("DELETE FROM temp.propose_text", [])?;
        Ok(stems?)
    }

    /// For each stem of a title word a subject can be made of, the notes whose title holds it.
    fn titled(&mut self) -> anyhow::Result<&HashMap<String, Vec<usize>>> {
        if self.titled.is_none() {
            self.stemmer()?;
            let c = &self.idx.conn;
            let tx = c.unchecked_transaction()?;
            c.execute("DELETE FROM temp.propose_titles", [])?;
            {
                let mut st = c.prepare("SELECT note, title FROM main.notes")?;
                let mut put =
                    c.prepare("INSERT INTO temp.propose_titles(rowid, t) VALUES (?1, ?2)")?;
                let rows = st.query_map([], |r| {
                    Ok((crate::record_id(r, 0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (note, title) = row?;
                    let Some(&i) = self.at.get(&note) else {
                        continue;
                    };
                    // Only the words `subject` looks up: a word such as "the" makes none.
                    let words: Vec<&str> = title
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|w| w.chars().count() > 1 && every_word(w).is_some())
                        .collect();
                    put.execute(rusqlite::params![i as i64 + 1, words.join(" ")])?;
                }
            }
            tx.commit()?;
            let mut titled: HashMap<String, Vec<usize>> = HashMap::new();
            let mut st = c.prepare("SELECT DISTINCT term, doc FROM temp.propose_titles_vocab")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (term, doc) = row?;
                titled.entry(term).or_default().push(doc as usize - 1);
            }
            self.titled = Some(titled);
        }
        Ok(self.titled.as_ref().unwrap())
    }

    /// Tables that split and stem words with the tokenizer `notes_fts` is made with.
    fn stemmer(&self) -> anyhow::Result<()> {
        self.idx.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS temp.propose_titles
                 USING fts5(t, tokenize = 'porter unicode61 remove_diacritics 1');
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.propose_titles_vocab
                 USING fts5vocab(temp, propose_titles, instance);
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.propose_text
                 USING fts5(t, tokenize = 'porter unicode61 remove_diacritics 1');
             CREATE VIRTUAL TABLE IF NOT EXISTS temp.propose_text_vocab
                 USING fts5vocab(temp, propose_text, row);",
        )?;
        Ok(())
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

/// One side of an open proposal, as `due` names it.
#[derive(Debug, Clone)]
pub struct Proposed {
    pub note: Uuid,
    pub path: String,
    pub title: String,
    pub said: Date,
    /// The values of the disagreeing class this note states and the other does not.
    pub values: Vec<String>,
}

/// brain's guess that `newer` replaces `older`, open until the person answers it.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub newer: Proposed,
    pub older: Proposed,
}

impl Index {
    /// The open proposals whose notes the index both holds and still disagree, the newest first.
    pub fn open_proposals(&self, today: Date) -> anyhow::Result<Vec<Proposal>> {
        let mut st = self.conn.prepare(
            "SELECT a.note, a.path, a.title, a.told_said, c.body,
                    b.note, b.path, b.title, b.told_said, d.body
             FROM store.supersessions s
             JOIN known a ON a.note = s.from_note JOIN notes_content c ON c.id = a.id
             JOIN known b ON b.note = s.to_note JOIN notes_content d ON d.id = b.id
             WHERE s.kind = 'supersedes' AND s.state = 'proposed'
             ORDER BY s.id DESC",
        )?;
        let side = |r: &rusqlite::Row, at: usize| -> rusqlite::Result<_> {
            Ok((
                crate::record_id(r, at)?,
                r.get::<_, String>(at + 1)?,
                r.get::<_, String>(at + 2)?,
                r.get::<_, Option<String>>(at + 3)?,
                r.get::<_, String>(at + 4)?,
            ))
        };
        let rows = st.query_map([], |r| Ok((side(r, 0)?, side(r, 5)?)))?;
        let mut open = Vec::new();
        for row in rows {
            let ((note, path, title, said, body), older) = row?;
            let said_on = |d: &Option<String>| recent::said(d.as_deref(), today);
            let (Some(newer_said), Some(older_said)) = (said_on(&said), said_on(&older.3)) else {
                continue;
            };
            let value = |title: &str, body: &str| values::values(&format!("{title}\n{body}"));
            // An edit since the pass can make them agree: then there is nothing to ask.
            let Some((old, new)) =
                values::differing(&value(&older.2, &older.4), &value(&title, &body))
            else {
                continue;
            };
            open.push(Proposal {
                newer: Proposed {
                    note,
                    path,
                    title,
                    said: newer_said,
                    values: new,
                },
                older: Proposed {
                    note: older.0,
                    path: older.1,
                    title: older.2,
                    said: older_said,
                    values: old,
                },
            });
        }
        // Stable, so one day's proposals stay newest row first.
        open.sort_by_key(|p| std::cmp::Reverse(p.newer.said));
        Ok(open)
    }
}
