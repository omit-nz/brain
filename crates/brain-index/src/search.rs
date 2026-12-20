//! Hybrid search: BM25 over the text, vectors when a model is loaded, and the link graph, fused
//! by weighted reciprocal rank; the cross-encoder reranks the top when asked. A shared-only search
//! reads every lane through `shared_notes`, so a private note never takes a place in the results.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use brain_note::{Disclosure, Kind, Place, is_post};
use jiff::civil::Date;
use ll_core::embed::EmbeddingProvider;
use ll_core::scoring::{
    FtsConfig, FusionWeights, add_weighted_rrf, dot_product, fts_escape_or, try_fts_bm25_query,
};
use rusqlite::{OptionalExtension, params};

use crate::Index;
use crate::embed::{RECIPE, read_part};
use crate::links::Links;
use crate::matrix::extend_f32;
use crate::recent::{self, Named};
use crate::reindex::sha256;
use anyhow::Context;

use crate::rerank::{Reranker, best_first};
use crate::sharing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every note of the person's own.
    Mine,
    /// What a colleague could see.
    SharedOnly,
}

pub struct Query<'a> {
    pub text: &'a str,
    pub limit: usize,
    pub kinds: Option<&'a [Kind]>,
    pub scope: Scope,
    /// Whether the hits are judged by the cross-encoder, which `search` is then given.
    pub rerank: bool,
    /// Whether room posts are searched. They are read in their rooms, and there are far more of
    /// them than notes.
    pub include_rooms: bool,
    /// The day here, which decides whether a note's date has come.
    pub today: Date,
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub note: uuid::Uuid,
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub disclosure: Disclosure,
    pub place: Place,
    pub score: f64,
    pub snippet: String,
    pub body: String,
    /// The day brain saw the note's words change; `None` until they change after it first saw it.
    pub changed: Option<Date>,
    /// The day brain first saw the note, never when it was written.
    pub first_seen: Date,
    /// The day the note says it was written; `None` when it says none that has come.
    pub said: Option<Date>,
    /// The path of the note that corrects or supersedes this one.
    pub overtaken_by: Option<String>,
    /// The path of a newer hit on the question's subject that was placed above this one: it may
    /// say something else, and only the person's correction says it replaces this.
    pub older_than: Option<String>,
    /// Listed only because it overtakes a hit: the search did not judge it, so it never counts as
    /// an answer.
    pub added: bool,
}

/// A search's hits, and how they were judged.
#[derive(Debug, Clone)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// When the judging left no hit, the closest of what it dropped, each under any note that
    /// overtakes it: not answers, so a gap stays a gap, but the reader can judge them.
    pub near: Vec<Hit>,
    /// Whether any note matched a word of the question, the loose OR fallback included.
    pub words: bool,
    /// Whether the cross-encoder judged the hits, so only those at or above `RERANK_FLOOR` remain,
    /// and, when the person typed `TOPIC_WORDS` or fewer, those holding every word judged.
    pub reranked: bool,
}

/// A word held by more than this many notes, and more than `GROUP_SHARE` of the view, is too
/// common to say two notes are on one subject. Two bounds, so a small vault still groups.
const GROUP_NOTES: usize = 5;
const GROUP_SHARE: f64 = 0.02;

/// The cross-encoder score below which a hit does not answer a question (a search of more than
/// `TOPIC_WORDS` words; see there for shorter ones). Fitted on
/// fifteen questions over one real vault: vector similarity could not tell an answer from a near
/// topic (the groups overlapped), while a cut at 0 here kept 3 of 4 answerable questions and
/// dropped 8 of 9 the vault cannot answer.
pub const RERANK_FLOOR: f64 = 0.0;

/// With no hit, the lowest score still named as close, and how many. Sessions search by lists of
/// keywords, which the cross-encoder scores low though the note is on the subject: on 26 such
/// searches that found nothing the best note scored -6.4 or more, and on 11 about subjects the
/// vault does not hold, -9.3 or less. It says what is on the subject, never what
/// answers: a note near an absent fact scores as high as an answer.
const NEAR_FLOOR: f64 = -7.0;
const NEAR: usize = 3;

/// A search of this many words or fewer is read as a topic, not a question. The cross-encoder
/// judges whether a passage answers a question, and scores most notes about a bare topic below the
/// floor, so for such a search a note holding every word of it that names something stays as well.
const TOPIC_WORDS: usize = 3;

/// Whether what the person typed names a topic. A dash or a stray mark is not a word.
pub(crate) fn is_topic(typed: &str) -> bool {
    let words = typed
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric));
    words.count() <= TOPIC_WORDS
}

/// The FTS expression asking for every word of `text` that names something, or `None` when it holds
/// only words such as "what" and "the". `fts_escape_or` has the one list of those and compares
/// whole tokens, so the marks around each come off first. It joins what is left with OR; a token
/// has no space in it, so only the joins read " OR ".
pub(crate) fn every_word(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    let every = fts_escape_or(&words.join(" ")).replace(" OR ", " ");
    (!every.is_empty()).then_some(every)
}

/// What a search means, decided here once for every door: reranked, a gap when the judging left no
/// hit, whatever words matched, since the loose word fallback matches nearly any question on a
/// large vault; otherwise a gap when no word matched.
pub fn is_gap(found: &Found) -> bool {
    if found.reranked {
        found.hits.is_empty()
    } else {
        !found.words
    }
}

/// What the cross-encoder is given of a note.
pub(crate) fn passage(title: &str, body: &str) -> String {
    format!("{title}\n{}", read_part(body))
}

/// Whether a judged note is a hit: it scored at the floor, or a topic's every word is in it.
fn stands(score: f64, holds_topic: bool) -> bool {
    score >= RERANK_FLOOR || holds_topic
}

/// Whether a reranked search for `query` would take a note of `title` and `body` as a hit: judged
/// on the query and, when it asks for the latest, on the topic cut out of it. Needs ONNX Runtime;
/// a model that scores nothing answers nothing.
pub fn answers(
    query: &str,
    title: &str,
    body: &str,
    reranker: &dyn Reranker,
) -> anyhow::Result<bool> {
    let doc = [passage(title, body)];
    // Decided on what the person typed, as a search decides it.
    let short = is_topic(query);
    let topic = recent::latest(query).flatten();
    for text in std::iter::once(query).chain(topic.as_deref()) {
        let Some(score) = reranker.score(text, &doc)?[0] else {
            continue;
        };
        let holds = match every_word(text).filter(|_| short) {
            Some(every) => holds_alone(&every, title, body)?,
            None => false,
        };
        if stands(score, holds) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The index's tokenizer, as `migrations/index2` made its table.
const TOKENIZE: &str = "porter unicode61 remove_diacritics 1";

/// Whether the FTS expression `every` matches this note, as the index would match it.
fn holds_alone(every: &str, title: &str, body: &str) -> anyhow::Result<bool> {
    Held::new_note(title, body)?.matches(every)
}

#[cfg(test)]
thread_local!(pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// One text held in a table of its own, asked again and again whether it holds some words as the
/// index reads words.
pub(crate) struct Held(rusqlite::Connection);

impl Held {
    pub(crate) fn new(body: &str) -> anyhow::Result<Held> {
        Held::new_note("", body)
    }

    fn new_note(title: &str, body: &str) -> anyhow::Result<Held> {
        #[cfg(test)]
        BUILT.with(|n| n.set(n.get() + 1));
        let alone = crate::db::open_memory()?;
        alone.execute_batch(&format!(
            "CREATE VIRTUAL TABLE note USING fts5(title, body, tokenize = '{TOKENIZE}')"
        ))?;
        alone.execute("INSERT INTO note VALUES (?1, ?2)", [title, body])?;
        Ok(Held(alone))
    }

    pub(crate) fn matches(&self, every: &str) -> anyhow::Result<bool> {
        Ok(self.0.query_row(
            "SELECT count(*) > 0 FROM note WHERE note MATCH ?1",
            [every],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tokenizer {
    #[test]
    fn a_saved_note_is_matched_as_the_index_matches() {
        let index = include_str!("../migrations/index2/0001_index.sql");
        assert!(index.contains(&format!("tokenize = '{}'", super::TOKENIZE)));
    }
}

/// The hashes of a question and of a note's text as the cross-encoder is given them.
type Pair = ([u8; 32], [u8; 32]);

/// What the cross-encoder scored, by question and note text, for a caller that asks the same
/// questions again. It runs each pair on its own, so a score depends on those two texts alone and
/// a held one is what the model would say again.
#[derive(Default)]
pub struct Scores {
    /// Each pair's score, and whether it was asked for since `keep_asked`.
    held: HashMap<Pair, (f64, bool)>,
    scored: usize,
    /// Set by `forget` on what a recheck left in place of the memory it took out, so what it puts
    /// back is dropped.
    forgotten: bool,
}

impl Scores {
    /// Takes the memory out for a recheck, leaving an empty one to say if it is forgotten meanwhile.
    pub fn take(&mut self) -> Scores {
        std::mem::take(self)
    }

    /// Puts back what `take` took, unless `forget` came between.
    pub fn restore(&mut self, taken: Scores) {
        *self = if self.forgotten {
            Scores::default()
        } else {
            taken
        };
    }

    /// How many pairs the model has scored into this memory since it was made.
    pub fn pairs_scored(&self) -> usize {
        self.scored
    }

    /// Forgets every pair: what is held was scored by a reranker that is no longer the one scoring.
    pub fn forget(&mut self) {
        *self = Scores {
            forgotten: true,
            ..Scores::default()
        };
    }

    /// Forgets each pair not asked for since the last call, so none is held for ever.
    pub fn keep_asked(&mut self) {
        self.held.retain(|_, (_, asked)| std::mem::take(asked));
    }

    /// The place and score of each of `docs` against `text`, best first. Only a pair not held goes
    /// to the model; one it fails on is left out and not held.
    fn ranked(
        &mut self,
        model: &dyn Reranker,
        text: &str,
        docs: &[String],
    ) -> anyhow::Result<Vec<(usize, f64)>> {
        let asked = sha256(text);
        let keys: Vec<Pair> = docs.iter().map(|doc| (asked, sha256(doc))).collect();
        let new: Vec<usize> = (0..docs.len())
            .filter(|&i| !self.held.contains_key(&keys[i]))
            .collect();
        let unscored: Vec<String> = new.iter().map(|&i| docs[i].clone()).collect();
        let scores = model.score(text, &unscored)?;
        for (i, score) in new.into_iter().zip(scores) {
            let Some(score) = score else { continue };
            self.held.insert(keys[i], (score, false));
            self.scored += 1;
        }
        Ok(best_first(keys.iter().map(|key| {
            let (score, asked) = self.held.get_mut(key)?;
            *asked = true;
            Some(*score)
        })))
    }
}

/// The query that reads the notes at a JSON array of paths as hits, each with its place in the
/// array. `CROSS JOIN` keeps the paths the outer loop, so each note is looked up by its own.
/// The caller puts them in order: `ORDER BY` here would sort every body with them.
fn hydrate_select(items: &str) -> String {
    format!(
        "SELECT n.note, n.title, n.kind, {}, c.body, n.place, k.first_seen,
                k.changed, k.told_said, j.key
         FROM json_each(?1) j CROSS JOIN {items} n ON n.path = j.value
         JOIN known k ON k.id = n.id JOIN notes_content c ON c.id = n.id
         {}",
        sharing::EFFECTIVE,
        sharing::join_vault()
    )
}

/// The query that reads notes as `Named`, the ones `filter` keeps.
fn named_select(view: &str, filter: &str) -> String {
    format!(
        "SELECT n.path, n.frontmatter_id, n.told_said, n.corrects, n.supersedes,
                v.id IS NOT NULL, MIN(COALESCE(NULLIF(n.birth_ns, 0), n.mtime_ns), n.mtime_ns)
         FROM known n LEFT JOIN {view} v ON v.id = n.id
         WHERE {filter}"
    )
}

const DECLARES: &str = "n.corrects IS NOT NULL OR n.supersedes IS NOT NULL";

/// What a declaration's names look up: every note that answers to one, and no declaring note. The
/// id match is case-sensitive and exact because reindex stores ids as `Uuid::to_string`, lowercase.
const NAMED: &str = "NOT (n.corrects IS NOT NULL OR n.supersedes IS NOT NULL)
                     AND (n.stem IN (SELECT value FROM json_each(?1))
                          OR n.frontmatter_id IN (SELECT value FROM json_each(?2)))";

const WEIGHTS: &str = "10.0, 5.0, 1.0";

const fn over(items: &'static str) -> FtsConfig {
    FtsConfig::new("notes_fts", "notes_content", items, "id", "path", WEIGHTS)
}

const MINE: FtsConfig = over("(SELECT * FROM visible_notes WHERE path NOT LIKE 'rooms/%')");
const MINE_AND_ROOMS: FtsConfig = over("visible_notes");
const SHARED: FtsConfig = over("(SELECT * FROM shared_notes WHERE path NOT LIKE 'rooms/%')");
const SHARED_AND_ROOMS: FtsConfig = over("shared_notes");

/// What a query searches. Every lane reads its items from here alone, so a note left out takes no
/// place in any pool; a shared-only search reads its view alone.
fn config(q: &Query<'_>) -> &'static FtsConfig {
    match (q.scope, q.include_rooms) {
        (Scope::Mine, false) => &MINE,
        (Scope::Mine, true) => &MINE_AND_ROOMS,
        (Scope::SharedOnly, false) => &SHARED,
        (Scope::SharedOnly, true) => &SHARED_AND_ROOMS,
    }
}

/// The query for the paths among the notes at row `rows` that an FTS expression matches.
fn among(config: &FtsConfig, rows: &[i64]) -> String {
    let (fts, items) = (config.fts_table, config.items_table);
    let rows: Vec<String> = rows.iter().map(i64::to_string).collect();
    format!(
        "SELECT n.path FROM {items} n CROSS JOIN {fts} ON {fts}.rowid = n.id
         WHERE {fts} MATCH ?1 AND n.id IN ({})",
        rows.join(",")
    )
}

/// A note's score and path, ordered so the nearest sorts first and the pool's worst is its top.
/// Copies of a text tie on score and go by path, like every other tie.
struct Nearer(f32, String);

impl Ord for Nearer {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| self.1.cmp(&other.1))
    }
}

impl PartialOrd for Nearer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Nearer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Nearer {}

/// How long each stage of a search took, printed as one line to stderr when
/// `BRAIN_SEARCH_TIMERS` is 1. A search for the latest judges twice, so its stages from `fts` to
/// `rerank` appear twice.
struct Stages {
    on: bool,
    began: Instant,
    at: Cell<Instant>,
    line: RefCell<String>,
}

impl Stages {
    fn start() -> Stages {
        let on = std::env::var_os("BRAIN_SEARCH_TIMERS").is_some_and(|v| v == "1");
        Stages {
            on,
            began: Instant::now(),
            at: Cell::new(Instant::now()),
            line: RefCell::default(),
        }
    }

    fn mark(&self, stage: &str) {
        if self.on {
            let ms = self.at.get().elapsed().as_secs_f64() * 1e3;
            self.line
                .borrow_mut()
                .push_str(&format!(" {stage}={ms:.3}"));
            self.at.set(Instant::now());
        }
    }

    fn print(&self) {
        if self.on {
            eprintln!(
                "brain.search.ms{} total={:.3}",
                self.line.borrow(),
                self.began.elapsed().as_secs_f64() * 1e3
            );
        }
    }
}

/// How many fused candidates the kinds filter and the limit choose from.
const POOL: usize = 200;
/// Vectors from which the model host's held ones are asked: below, a scan costs little.
const HELD_FROM: i64 = 10_000;
/// The most texts asked of the host: past it the scan costs less than the answer.
const HELD_MOST: usize = 3200;
/// How many of the top the cross-encoder reorders.
const RERANK_TOP: usize = 30;
const SEEDS: usize = 5;
const SNIPPET_CHARS: usize = 200;

/// The `n` notes the rankings put first. Notes they score the same go by path, so a search
/// lists the same ones every time.
fn best(fused: HashMap<String, f64>, n: usize) -> Vec<(String, f64)> {
    let mut best: Vec<(String, f64)> = fused.into_iter().collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    best.truncate(n);
    best
}

fn snippet(body: &str) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(SNIPPET_CHARS) {
        Some((i, _)) => format!("{}...", &flat[..i]),
        None => flat,
    }
}

/// Moves a room's posts after its best one below every other hit, in order: a room is one
/// conversation, and its talk about a thing must not bury the note that records it.
fn one_post_per_room(hits: &mut Vec<Hit>) {
    let mut rooms = HashSet::new();
    let (first, rest): (Vec<Hit>, Vec<Hit>) = std::mem::take(hits).into_iter().partition(|h| {
        let room = h
            .path
            .strip_prefix("rooms/")
            .and_then(|p| p.split_once('/'));
        room.is_none_or(|(room, _)| rooms.insert(room.to_owned()))
    });
    *hits = first;
    hits.extend(rest);
}

/// What a search asks its words of: an embedder for the vectors and a reranker for the judging.
#[derive(Clone, Copy)]
struct Models<'a> {
    provider: Option<&'a dyn EmbeddingProvider>,
    reranker: Option<&'a dyn Reranker>,
    stages: &'a Stages,
}

impl Index {
    pub fn search(
        &self,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        reranker: Option<&dyn Reranker>,
    ) -> anyhow::Result<Found> {
        self.search_remembering(q, provider, reranker, &mut Scores::default())
    }

    /// `search`, asking the cross-encoder only for the pairs `scores` does not hold.
    pub fn search_remembering(
        &self,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        reranker: Option<&dyn Reranker>,
        scores: &mut Scores,
    ) -> anyhow::Result<Found> {
        // SQLite reads a NUL as the end of a string, so it parts words as a space does.
        let words = q.text.split(|c: char| c.is_whitespace() || c == '\0');
        let text = words
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            return Ok(Found {
                hits: Vec::new(),
                near: Vec::new(),
                words: false,
                reranked: false,
            });
        }
        let stages = Stages::start();
        let models = Models {
            provider,
            reranker,
            stages: &stages,
        };
        // Decided on what the person typed, never on a topic cut out of it below.
        let short = is_topic(&text);
        let (mut found, judged) = self.judged(&text, short, q, models, &[], scores)?;
        // Asking for the latest: the topic is also asked on its own, since a question's framing
        // can leave every note under the floor, and the answer is ordered by date.
        if found.reranked
            && let Some(topic) = recent::latest(&text)
        {
            if let Some(topic) = topic {
                // The whole question may have found a note the topic alone ranks too low to
                // judge, as in a long note about many things, so those are judged on it too.
                let (about, _) = self.judged(&topic, short, q, models, &judged, scores)?;
                if about.reranked {
                    for hit in about.hits {
                        if !found.hits.iter().any(|h| h.path == hit.path) {
                            found.hits.push(hit);
                        }
                    }
                    found.hits.sort_by(|a, b| b.score.total_cmp(&a.score));
                }
            }
            recent::newest_first(&mut found.hits);
        }
        // "Latest" is already ordered by date, and a question about the past wants its own time.
        if found.reranked && recent::latest(&text).is_none() && !recent::about_past(&text) {
            self.newer_first(&mut found.hits, &text, config(q))?;
        }
        stages.mark("newer");
        let shown = if found.hits.is_empty() {
            &mut found.near
        } else {
            found.near.clear();
            &mut found.hits
        };
        one_post_per_room(shown);
        self.mark_overtaken(shown, q)?;
        stages.mark("overtaken");
        stages.print();
        shown.truncate(q.limit);
        Ok(found)
    }

    /// The `POOL` notes of `items` whose vector lies nearest `qv`, nearest first, copies of a text
    /// by path. A large table is asked of the vectors the model host holds, and read here when
    /// the host does not answer with them.
    fn nearest(&self, items: &str, model: &str, qv: &[f32]) -> anyhow::Result<Vec<(String, f32)>> {
        let rows: Option<i64> = self
            .conn
            .query_row("SELECT max(rowid) FROM vectors", [], |r| r.get(0))?;
        if rows >= Some(HELD_FROM)
            && let Some(near) = self.held_nearest(items, model, qv)?
        {
            return Ok(near);
        }
        self.scan_nearest(items, model, qv)
    }

    /// `nearest` from the held vectors. The host knows texts alone, so which notes of `items` hold
    /// each is looked up here, and more texts are asked for until `POOL` notes are found.
    fn held_nearest(
        &self,
        items: &str,
        model: &str,
        qv: &[f32],
    ) -> anyhow::Result<Option<Vec<(String, f32)>>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.path, lower(hex(n.text_hash)) FROM {items} n
             WHERE n.text_hash IN (SELECT unhex(value) FROM json_each(?1))"
        ))?;
        // Notes are read as they are now, before the host is asked: it can only know of as much
        // or more, so a note edited meanwhile is still found by the text read here.
        let read = self.conn.unchecked_transaction()?;
        read.query_row("SELECT max(rowid) FROM vectors", [], |_| Ok(()))?;
        let mut k = POOL;
        while k <= HELD_MOST {
            let Some(texts) = crate::infer::nearest(&self.data, model, qv, k) else {
                break;
            };
            let all = texts.len() < k;
            let scores: HashMap<String, f32> = texts.into_iter().collect();
            let asked = serde_json::to_string(&scores.keys().collect::<Vec<_>>())?;
            let mut near = st
                .query_map([asked], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .map(|row| row.map(|(path, hash)| Nearer(scores[&hash], path)))
                .collect::<Result<Vec<_>, _>>()?;
            if near.len() >= POOL || all {
                near.sort();
                near.truncate(POOL);
                return Ok(Some(near.into_iter().map(|n| (n.1, n.0)).collect()));
            }
            // Even the most asked for would not fill the view at the share of these it holds.
            if near.len() * (HELD_MOST / k) < POOL {
                break;
            }
            k *= 4;
        }
        Ok(None)
    }

    /// `nearest` read off disk. A row is read in place, and a path copied only when it enters the
    /// pool.
    fn scan_nearest(
        &self,
        items: &str,
        model: &str,
        qv: &[f32],
    ) -> anyhow::Result<Vec<(String, f32)>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.path, v.data FROM vectors v JOIN {items} n ON n.text_hash = v.text_hash
             WHERE v.model = ?1 AND v.recipe = ?2"
        ))?;
        let mut rows = st.query(params![model, RECIPE])?;
        let mut pool: BinaryHeap<Nearer> = BinaryHeap::with_capacity(POOL + 1);
        let mut v: Vec<f32> = Vec::with_capacity(qv.len());
        while let Some(r) = rows.next()? {
            v.clear();
            extend_f32(&mut v, r.get_ref(1)?.as_blob()?);
            let score = dot_product(qv, &v);
            let path = r.get_ref(0)?.as_str()?;
            if pool.len() == POOL {
                let worst = pool.peek().expect("a full pool has a worst");
                let beats = score
                    .total_cmp(&worst.0)
                    .then_with(|| worst.1.as_str().cmp(path));
                if beats.is_le() {
                    continue;
                }
                pool.pop();
            }
            pool.push(Nearer(score, path.to_owned()));
        }
        Ok(pool
            .into_sorted_vec()
            .into_iter()
            .map(|n| (n.1, n.0))
            .collect())
    }

    /// Every hit for `text`, ranked, and judged by the cross-encoder when the query asks, with the
    /// paths it judged: the top of the ranking and each of `also`. A `short` search also keeps the
    /// judged notes holding every word of `text`.
    fn judged(
        &self,
        text: &str,
        short: bool,
        q: &Query<'_>,
        Models {
            provider,
            reranker,
            stages,
        }: Models<'_>,
        also: &[String],
        scores: &mut Scores,
    ) -> anyhow::Result<(Found, Vec<String>)> {
        let mut found = Found {
            hits: Vec::new(),
            near: Vec::new(),
            words: false,
            reranked: false,
        };
        let config = config(q);
        let items = config.items_table;
        let weights = FusionWeights::default();
        let mut fused = HashMap::new();

        let mut bm25 = try_fts_bm25_query(&self.conn, text, POOL + 1, config)?;
        // A tie across the cut is cut in row order, so every match is read then, and only then:
        // a loose search matches most of a vault.
        if bm25.len() > POOL && bm25[POOL - 1].2 == bm25[POOL].2 {
            bm25 = try_fts_bm25_query(&self.conn, text, i64::MAX as usize, config)?;
        }
        // Equal word scores arrive in row order; a rank lane goes by path as the fused one does.
        bm25.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.cmp(&b.1)));
        bm25.truncate(POOL);
        stages.mark("fts");
        found.words = !bm25.is_empty();
        add_weighted_rrf(
            &mut fused,
            weights.bm25,
            bm25.iter().map(|(_, p, _)| p.as_str()),
        );

        if let Some(provider) = provider {
            let qv = provider.embed_query(text)?;
            stages.mark("embed");
            let nearest = self.nearest(items, &provider.config().model_id, &qv)?;
            stages.mark("vec");
            add_weighted_rrf(
                &mut fused,
                weights.vec,
                nearest.iter().map(|(p, _)| p.as_str()),
            );
        }

        let seeds: Vec<String> = best(fused.clone(), SEEDS)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        if !seeds.is_empty() {
            let ranked = self.walked(items, &seeds)?;
            add_weighted_rrf(&mut fused, weights.ppr, ranked.iter().map(String::as_str));
        }
        stages.mark("ppr");

        let mut hits = self.hits(items, &best(fused, POOL), q)?;

        stages.mark("hydrate");
        let mut judged = Vec::new();
        if q.rerank {
            let reranker = reranker.context("reranking needs a reranker")?;
            let mut pool = hits[..hits.len().min(RERANK_TOP)].to_vec();
            let outside: Vec<(String, f64)> = also
                .iter()
                .filter(|path| !pool.iter().any(|h| h.path == **path))
                .map(|path| (path.clone(), 0.0))
                .collect();
            pool.extend(self.hits(items, &outside, q)?);
            let docs: Vec<String> = pool.iter().map(|h| passage(&h.title, &h.body)).collect();
            let order = scores.ranked(reranker, text, &docs)?;
            let holding = match every_word(text).filter(|_| short) {
                Some(every) => {
                    let paths: Vec<&str> = pool.iter().map(|h| h.path.as_str()).collect();
                    self.matching_among(&every, config, &paths)?
                }
                None => HashSet::new(),
            };
            // A cross-encoder that scored nothing leaves the fused order, judged by words as an
            // unreranked search is.
            if pool.is_empty() || !order.is_empty() {
                judged = pool.iter().map(|h| h.path.clone()).collect();
                let mut head: Vec<Option<Hit>> = pool.into_iter().map(Some).collect();
                let scored = order.into_iter().filter_map(|(at, score)| {
                    head[at].take().map(|mut h| {
                        h.score = score;
                        h
                    })
                });
                let (answers, dropped): (Vec<Hit>, Vec<Hit>) =
                    scored.partition(|h| stands(h.score, holding.contains(&h.path)));
                let close = dropped.into_iter().filter(|h| h.score >= NEAR_FLOOR);
                found.near = close.take(NEAR).collect();
                hits = answers;
                found.reranked = true;
            }
        }

        stages.mark("rerank");
        found.hits = hits;
        Ok((found, judged))
    }

    /// Of `paths`, those in the scope's view holding the two rarest words of `text` that name
    /// something, or the one when it names one: none when even those are held by more than
    /// `GROUP_NOTES` notes and `GROUP_SHARE` of the view, so common words never make a subject.
    /// One word alone is not enough: a newer note sharing a client's name may be about another of
    /// their matters. A word is a run of letters and digits, as the index splits it, so "Acme's"
    /// counts as "acme".
    fn subject(
        &self,
        text: &str,
        config: &FtsConfig,
        paths: &[&str],
    ) -> anyhow::Result<HashSet<String>> {
        let mut held: Vec<(usize, String)> = Vec::new();
        let runs = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 1);
        for every in runs.filter_map(every_word) {
            let count = self.matching(&every, config)?;
            if count > 0 {
                held.push((count, every));
            }
        }
        held.sort_by_key(|(count, _)| *count);
        let (count, every) = match held.as_slice() {
            [] => return Ok(HashSet::new()),
            [(count, every)] => (*count, every.clone()),
            [(_, first), (_, second), ..] => {
                let both = format!("{first} {second}");
                (self.matching(&both, config)?, both)
            }
        };
        if count > GROUP_NOTES {
            let view: i64 = self.conn.query_row(
                &format!("SELECT count(*) FROM {}", config.items_table),
                [],
                |r| r.get(0),
            )?;
            if count as f64 > GROUP_SHARE * view as f64 {
                return Ok(HashSet::new());
            }
        }
        self.matching_among(&every, config, paths)
    }

    /// Within the hits on the question's subject, the newest is placed above the older ones that
    /// stood above it, each of which is marked. Posts and notes are kept apart: a post never moves
    /// a note, and the hits keep their judged order otherwise.
    fn newer_first(&self, hits: &mut [Hit], text: &str, config: &FtsConfig) -> anyhow::Result<()> {
        if hits.is_empty() {
            return Ok(());
        }
        let subject = {
            let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
            self.subject(text, config, &paths)?
        };
        for posts in [false, true] {
            let places: Vec<usize> = (0..hits.len())
                .filter(|&i| {
                    subject.contains(&hits[i].path) && is_post(Path::new(&hits[i].path)) == posts
                })
                .collect();
            let said: Vec<Option<Date>> = places.iter().map(|&i| hits[i].said).collect();
            // The first of the newest, and the first hit above it said on an earlier day.
            let Some(newest) = (0..said.len())
                .filter(|&i| said[i].is_some())
                .reduce(|a, b| if said[b] > said[a] { b } else { a })
            else {
                continue;
            };
            let earlier = |i: usize| said[i].is_some() && said[i] < said[newest];
            let Some(from) = (0..newest).find(|&i| earlier(i)) else {
                continue;
            };
            let by = hits[places[newest]].path.clone();
            for i in from..newest {
                if earlier(i) {
                    hits[places[i]].older_than = Some(by.clone());
                }
            }
            let moved = hits[places[newest]].clone();
            for i in (from..newest).rev() {
                hits[places[i + 1]] = hits[places[i]].clone();
            }
            hits[places[from]] = moved;
        }
        Ok(())
    }

    /// How many notes in the scope's view the FTS expression `every` matches.
    fn matching(&self, every: &str, config: &FtsConfig) -> anyhow::Result<usize> {
        let (fts, items) = (config.fts_table, config.items_table);
        let count: i64 = self.conn.query_row(
            &format!(
                "SELECT count(*) FROM {fts} JOIN {items} n ON n.id = {fts}.rowid WHERE {fts} MATCH ?1"
            ),
            [every],
            |r| r.get(0),
        )?;
        Ok(count as usize)
    }

    /// Of `paths`, those in the scope's view that the FTS expression `every` matches. The notes
    /// are probed by row, so a word held by most of a vault is not read through.
    fn matching_among(
        &self,
        every: &str,
        config: &FtsConfig,
        paths: &[&str],
    ) -> anyhow::Result<HashSet<String>> {
        let mut id = self
            .conn
            .prepare_cached("SELECT id FROM visible_notes WHERE path = ?1")?;
        let mut rows = Vec::new();
        for path in paths {
            rows.extend(id.query_row([path], |r| r.get::<_, i64>(0)).optional()?);
        }
        if rows.is_empty() {
            return Ok(HashSet::new());
        }
        let mut st = self.conn.prepare(&among(config, &rows))?;
        let found = st.query_map([every], |r| r.get(0))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// The notes at `asked` as hits, in that order: each the scope's view holds and the query
    /// takes the kind of.
    fn hits(
        &self,
        items: &str,
        asked: &[(String, f64)],
        q: &Query<'_>,
    ) -> anyhow::Result<Vec<Hit>> {
        let paths = serde_json::to_string(&asked.iter().map(|(p, _)| p).collect::<Vec<_>>())?;
        let mut st = self.conn.prepare_cached(&hydrate_select(items))?;
        let mut rows = st.query([paths])?;
        let mut hits: Vec<Option<Hit>> = asked.iter().map(|_| None).collect();
        while let Some(r) = rows.next()? {
            let kind = Kind::parse(&r.get::<_, String>(2)?);
            if q.kinds.is_some_and(|ks| !ks.contains(&kind)) {
                continue;
            }
            let at = r.get::<_, i64>(9)? as usize;
            let (path, score) = &asked[at];
            let body: String = r.get(4)?;
            let changed: Option<String> = r.get(7)?;
            let dates: Option<String> = r.get(8)?;
            hits[at] = Some(Hit {
                note: crate::record_id(r, 0)?,
                path: path.clone(),
                title: r.get(1)?,
                kind,
                disclosure: Disclosure::parse(&r.get::<_, String>(3)?),
                place: Place::parse(&r.get::<_, String>(5)?),
                score: *score,
                snippet: snippet(&body),
                body,
                changed: changed.as_deref().map(str::parse).transpose()?,
                first_seen: r.get::<_, String>(6)?.parse()?,
                said: recent::said(dates.as_deref(), q.today),
                overtaken_by: None,
                older_than: None,
                added: false,
            });
        }
        Ok(hits.into_iter().flatten().collect())
    }

    /// Every note as far as a declaration can name it, `seen` when `view` holds it.
    pub(crate) fn named(&self, view: &str, today: jiff::civil::Date) -> anyhow::Result<Vec<Named>> {
        self.named_where(view, today, "1", [])
    }

    /// The notes `named` holds that `filter` keeps, as `named` reads them.
    fn named_where(
        &self,
        view: &str,
        today: jiff::civil::Date,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> anyhow::Result<Vec<Named>> {
        let mut st = self.conn.prepare_cached(&named_select(view, filter))?;
        let notes = st.query_map(params, |r| {
            Ok(Named {
                path: r.get(0)?,
                id: r.get(1)?,
                said: recent::said(r.get::<_, Option<String>>(2)?.as_deref(), today),
                corrects: r.get(3)?,
                supersedes: r.get(4)?,
                seen: r.get(5)?,
                file_ns: r.get(6)?,
            })
        })?;
        Ok(notes.collect::<Result<_, _>>()?)
    }

    /// The notes that declare a correction or supersession, and every note one of them can name:
    /// what `recent::overtakers` needs for the same marks as over every note, in the time it
    /// takes to read the declarations and look their names up.
    fn declarations(&self, view: &str, today: jiff::civil::Date) -> anyhow::Result<Vec<Named>> {
        let mut notes = self.named_where(view, today, DECLARES, [])?;
        let (stems, ids) = recent::named_by(&notes);
        if stems.is_empty() && ids.is_empty() {
            return Ok(notes);
        }
        let named = self.named_where(
            view,
            today,
            NAMED,
            [serde_json::to_string(&stems)?, serde_json::to_string(&ids)?],
        )?;
        notes.extend(named);
        Ok(notes)
    }

    /// Marks each hit within the limit that another note corrects or supersedes, and lists that
    /// note directly above it: from further down the search's own hits when it is one of them, or
    /// added when the hit it overtakes was itself judged.
    fn mark_overtaken(&self, hits: &mut Vec<Hit>, q: &Query<'_>) -> anyhow::Result<()> {
        let items = config(q).items_table;
        let notes = self.declarations(items, q.today)?;
        if notes.is_empty() {
            return Ok(());
        }
        let marks = recent::overtakers(&notes);
        let mut raised = HashSet::new();
        let mut i = 0;
        while i < hits.len().min(q.limit) {
            let Some(&by) = marks.get(hits[i].path.as_str()) else {
                i += 1;
                continue;
            };
            hits[i].overtaken_by = Some(by.to_string());
            hits[i].older_than = None;
            let listed = hits.iter().position(|h| h.path == by);
            // Nothing to do when it is already above, or when it would be added over a hit the
            // search never judged. Each is raised once, so a ring of declarations ends.
            let settled = listed.map_or(hits[i].added, |at| at < i);
            if settled || !raised.insert(by) {
                i += 1;
                continue;
            }
            let over = match listed {
                Some(at) => Some(hits.remove(at)),
                None => self
                    .hits(items, &[(by.to_string(), hits[i].score)], q)?
                    .pop()
                    .map(|h| Hit { added: true, ..h }),
            };
            // The one just placed here is looked at next: it may be overtaken in turn.
            match over {
                Some(over) => hits.insert(i, over),
                None => i += 1,
            }
        }
        Ok(())
    }

    /// The paths the walk over the links between notes in `items` reaches from `seeds`, best
    /// first. Links go both ways, and a target is resolved by lowercased file stem as wikilinks
    /// are, to the last by path of the notes that answer to it. A note outside `items` is not in
    /// the graph, so it cannot be reached. The graph is read as places among the notes in path
    /// order, so a path is read for no note but a seed and a note the walk reaches.
    fn walked(&self, items: &str, seeds: &[String]) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT id, stem FROM {items} ORDER BY path"))?;
        // Every stem sits in one string, and the notes' ids in path order beside it.
        let mut ids: Vec<i64> = Vec::new();
        let mut stems = String::new();
        let mut ends: Vec<usize> = Vec::new();
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            ids.push(row.get(0)?);
            stems.push_str(row.get_ref(1)?.as_str()?);
            ends.push(stems.len());
        }
        // A place by note id, and by stem: a later place replaces an earlier one, so the last by
        // path answers to its stem.
        let mut at = vec![u32::MAX; ids.iter().max().map_or(0, |&m| m as usize + 1)];
        for (place, &id) in ids.iter().enumerate() {
            at[id as usize] = place as u32;
        }
        let mut by_stem: HashMap<&str, usize> = HashMap::with_capacity(ids.len());
        let mut start = 0;
        for (place, &end) in ends.iter().enumerate() {
            by_stem.insert(&stems[start..end], place);
            start = end;
        }
        let mut links = Links::new(ids.len());
        let mut st = self.conn.prepare("SELECT source_id, target FROM links")?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            let source = at
                .get(row.get::<_, i64>(0)? as usize)
                .filter(|&&p| p != u32::MAX);
            let target = by_stem.get(row.get_ref(1)?.as_str()?);
            if let (Some(&source), Some(&target)) = (source, target)
                && target != source as usize
            {
                links.join(source as usize, target);
            }
        }
        let mut note = self
            .conn
            .prepare_cached(&format!("SELECT id FROM {items} WHERE path = ?1"))?;
        let mut from: Vec<usize> = Vec::new();
        for seed in seeds {
            let id: Option<i64> = note.query_row([seed], |r| r.get(0)).optional()?;
            from.extend(
                id.and_then(|id| at.get(id as usize))
                    .filter(|&&p| p != u32::MAX)
                    .map(|&p| p as usize),
            );
        }
        let reached = links.walk(&from);
        // Read through the view walked, which is the caller's: a note removed, hidden from the
        // caller or gone from the scope, such as one made private under a shared-only search,
        // since the graph was read has no path left to give.
        let mut st = self
            .conn
            .prepare_cached(&format!("SELECT path FROM {items} WHERE id = ?1"))?;
        reached
            .into_iter()
            .filter_map(|at| st.query_row([ids[at]], |r| r.get(0)).optional().transpose())
            .map(|path| Ok(path?))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_reranker_is_given_no_more_of_a_note_than_the_embedder() {
        let body = format!("aaaa{}", "ü€𝒳 ".repeat(20_000));
        let given = super::passage("t", &body);
        assert!(given.len() <= 2 + 64 * 1024, "{}", given.len());
        assert!(body.starts_with(&given[2..]) && given.len() > 64 * 1024 - 2);
    }

    use super::*;
    use crate::infer::{InferHost, Limits};
    use std::sync::Arc;

    fn empty(data: &tempfile::TempDir) -> Index {
        crate::db::open(
            &data.path().join(crate::files::BRAIN),
            crate::store::MIGRATIONS,
            crate::db::Durability::Full,
        )
        .unwrap();
        let index = crate::db::open(
            &data.path().join(crate::files::CACHE),
            crate::db::INDEX_MIGRATIONS,
            crate::db::Durability::Normal,
        )
        .unwrap();
        Index::with_store(index, data.path(), false).unwrap()
    }

    fn plan_of(idx: &Index, sql: &str, param: &str) -> String {
        let mut st = idx
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let rows = st.query_map([param], |r| r.get::<_, String>(3)).unwrap();
        rows.map(Result::unwrap).collect::<Vec<_>>().join("\n")
    }

    /// The judged notes that hold a word are looked up by row, the word's list read at those
    /// rows only: a word most of a vault holds has a list as long as the vault.
    #[test]
    fn the_judged_notes_are_probed_by_row() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        for config in [&MINE, &SHARED] {
            let plan = plan_of(&idx, &among(config, &[1, 2, 3]), "word");
            // The notes are looked up first, the word's list then read at their rows.
            let at = |what: &str| plan.lines().position(|l| l.contains(what));
            let (notes, words) = (at("INTEGER PRIMARY KEY"), at("notes_fts"));
            assert!(notes.is_some() && notes < words, "{plan}");
        }
    }

    /// `from.md` linking `to.md`, both indexed, with `links` read as `graph` holds it. Once the walk
    /// has read its notes it reads the links, and `turn` runs then: what another process does
    /// between the walk's reads.
    fn walk_with(idx: &Index, turn: impl Fn() + Send + std::panic::UnwindSafe + 'static) {
        idx.conn
            .create_scalar_function(
                "mid_walk",
                0,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |_| {
                    turn();
                    Ok(true)
                },
            )
            .unwrap();
        idx.conn
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO notes (id, note, path, hash, size, mtime_ns, title, tags, kind,
                     place, disclosure, text_hash, stem, no_ai)
                 VALUES (1, 'n1', 'from.md', x'00', 0, 0, 'from', '', 'knowledge', 'kept',
                     'shared', x'00', 'from', 0),
                        (2, 'n2', 'to.md', x'00', 0, 0, 'to', '', 'knowledge', 'kept',
                     'shared', x'00', 'to', 0);
                 CREATE TEMP TABLE graph(source_id INTEGER, target TEXT);
                 INSERT INTO graph VALUES (1, 'to');",
            )
            .unwrap();
    }

    /// `links` as the graph holds it, with `turn` run as the walk reads it or not at all.
    fn links_read(idx: &Index, turning: bool) {
        let filter = if turning { "WHERE mid_walk()" } else { "" };
        idx.conn
            .execute_batch(&format!(
                "DROP VIEW IF EXISTS temp.links;
                 CREATE TEMP VIEW links AS SELECT source_id, target FROM graph {filter};"
            ))
            .unwrap();
    }

    /// A flag `turn` sets, and the view `now`: the notes of `over` but `to.md` once it is set.
    fn leaving(idx: &Index, over: &str) -> Arc<std::sync::atomic::AtomicBool> {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let left = Arc::new(AtomicBool::new(false));
        let read = Arc::clone(&left);
        idx.conn
            .create_scalar_function(
                "left_view",
                0,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |_| Ok(read.load(SeqCst)),
            )
            .unwrap();
        idx.conn
            .execute_batch(&format!(
                "CREATE TEMP VIEW now AS
                 SELECT * FROM {over} WHERE NOT (path = 'to.md' AND left_view())"
            ))
            .unwrap();
        left
    }

    /// The walk reads each path after the graph, so another process can remove the note between.
    #[test]
    fn a_note_removed_after_the_graph_was_read_is_left_out_of_the_walk() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        let file = data.path().join(crate::files::CACHE);
        // Another process removes the row.
        walk_with(&idx, move || {
            let other = crate::db::open_copy(&file).unwrap();
            other
                .execute("DELETE FROM notes WHERE path = 'to.md'", [])
                .unwrap();
        });
        idx.as_person();
        links_read(&idx, false);
        let walk = || idx.walked("visible_notes", &["from.md".into()]).unwrap();
        assert_eq!(walk(), ["to.md"]);
        links_read(&idx, true);
        assert_eq!(walk(), Vec::<String>::new());
    }

    /// The walk reads each path through the view it walked, the caller's, so a note hidden from
    /// the caller since the graph was read is not reached, and takes no place in the pool.
    #[test]
    fn a_note_hidden_after_the_graph_was_read_is_left_out_of_the_walk() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data).with_floors(true).unwrap();
        let hidden = Arc::clone(&idx.hidden);
        // As a stamp read afresh would: `to.md` is held above the caller.
        walk_with(&idx, move || {
            let mut h = hidden.write().unwrap_or_else(|e| e.into_inner());
            h.stamped_paths_insert("to.md");
        });
        idx.as_person();
        links_read(&idx, false);
        let walk = || idx.walked("visible_notes", &["from.md".into()]).unwrap();
        assert_eq!(walk(), ["to.md"]);
        links_read(&idx, true);
        assert_eq!(walk(), Vec::<String>::new());
    }

    /// The last of the walk's reads is of the view it walked: a note made private while a
    /// shared-only search walks, still in the person's own view, takes no place in its pool.
    #[test]
    fn a_note_that_leaves_a_shared_only_view_mid_walk_takes_no_place() {
        use std::sync::atomic::Ordering::SeqCst;
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        let left = leaving(&idx, "visible_notes");
        let set = Arc::clone(&left);
        walk_with(&idx, move || set.store(true, SeqCst));
        idx.as_person();
        links_read(&idx, false);
        assert_eq!(idx.walked("now", &["from.md".into()]).unwrap(), ["to.md"]);
        links_read(&idx, true);
        let reached = idx.walked("now", &["from.md".into()]).unwrap();
        // The person's view holds it still: only the walked view says it left.
        assert!(idx.sees("to.md"));
        assert_eq!(reached, Vec::<String>::new());
    }

    /// What a search of a vault of any size reads to mark what a note overtakes: the declaring
    /// notes through their index, and the notes a name can mean through the stem's or the id's.
    #[test]
    fn what_marks_are_read_from_is_looked_up_not_scanned() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        let plan = |filter: &str, params: Vec<&str>| -> String {
            let sql = format!(
                "EXPLAIN QUERY PLAN {}",
                named_select(MINE.items_table, filter)
            );
            let mut st = idx.conn.prepare(&sql).unwrap();
            let rows = st
                .query_map(rusqlite::params_from_iter(params), |r| {
                    r.get::<_, String>(3)
                })
                .unwrap();
            rows.map(Result::unwrap).collect::<Vec<_>>().join("\n")
        };
        let (declaring, named) = (plan(DECLARES, vec![]), plan(NAMED, vec!["[]", "[]"]));
        assert!(declaring.contains("notes_declares"), "{declaring}");
        for index in ["notes_stem", "notes_frontmatter_id"] {
            assert!(named.contains(index), "{named}");
        }
        // Only the declaring notes' own index is walked; every other table is looked up in.
        for plan in [&declaring, &named] {
            let walked = |l: &&str| {
                l.contains("SCAN") && !l.contains("json_each") && !l.contains("notes_declares")
            };
            assert!(plan.lines().find(walked).is_none(), "{plan}");
        }
    }

    /// A pool is looked up path by path, whatever the size of the vault, in every view, and no
    /// note's text is sorted: a sorter that outgrows its memory writes it to a temporary file.
    #[test]
    fn a_pool_is_hydrated_by_looking_up_not_scanning() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        for config in [&MINE, &MINE_AND_ROOMS, &SHARED, &SHARED_AND_ROOMS] {
            let sql = format!("EXPLAIN QUERY PLAN {}", hydrate_select(config.items_table));
            let mut st = idx.conn.prepare(&sql).unwrap();
            let plan = st
                .query_map(["[]"], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join("\n");
            let walked = |l: &&str| l.contains("SCAN") && !l.contains("VIRTUAL TABLE");
            assert!(plan.lines().find(walked).is_none(), "{plan}");
            assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        }
    }

    /// The scan as it was: every row read into a vector and a path, all sorted, then cut.
    fn scanned(idx: &Index, items: &str, qv: &[f32]) -> Vec<(String, f32)> {
        let mut st = idx
            .conn
            .prepare(&format!(
                "SELECT n.path, v.data FROM vectors v JOIN {items} n ON n.text_hash = v.text_hash
                 WHERE v.model = ?1 AND v.recipe = ?2"
            ))
            .unwrap();
        let mut scored: Vec<(String, f32)> = st
            .query_map(params!["m", RECIPE], |r| {
                let data: Vec<u8> = r.get(1)?;
                let v: Vec<f32> = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                Ok((r.get(0)?, dot_product(qv, &v)))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        scored.truncate(POOL);
        scored
    }

    /// A vault of `notes` notes, `per_text` to a text, so the groups of equal score straddle the
    /// cut at `POOL`. Every fifth note is a room post and every seventh is private.
    fn filled(data: &tempfile::TempDir, notes: u32, per_text: u32, rooms: u32) -> Index {
        let idx = empty(data);
        idx.conn
            .execute_batch(
                "INSERT INTO meta (key, value) VALUES ('vault', 'v');
                 INSERT INTO store.vaults VALUES ('v', '/v', NULL, 'Saved', '', 1);
                 BEGIN;",
            )
            .unwrap();
        for i in 0..notes {
            let room = i < rooms || i % 5 == 0;
            add(&idx, i, i / per_text, room, i % 7 == 3);
        }
        idx.conn.execute_batch("COMMIT").unwrap();
        idx
    }

    /// Note `i`, holding the text `group`, whose vector turns further from the first axis the
    /// higher the group.
    fn add(idx: &Index, i: u32, group: u32, room: bool, private: bool) {
        let path = format!("{}n{i:06}.md", if room { "rooms/" } else { "" });
        let mut hash = [0u8; 32];
        hash[..4].copy_from_slice(&group.to_le_bytes());
        let disclosure = if private { "private" } else { "shared" };
        idx.conn
            .prepare_cached(
                "INSERT INTO notes (id, note, path, hash, size, mtime_ns, title, tags, kind,
                     place, disclosure, text_hash, no_ai) VALUES (?1, ?2, ?3, x'00', 0, 0, '',
                     '', 'knowledge', 'kept', ?4, ?5, 0)",
            )
            .unwrap()
            .execute(params![i + 1, format!("note{i}"), path, disclosure, hash])
            .unwrap();
        let (sin, cos) = (group as f32 * 0.0007).sin_cos();
        // Of length one, as a model's vectors are.
        let flat = 0.9f32.sqrt();
        let v: Vec<u8> = [cos * flat, sin * flat, 0.1, 0.3]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        idx.conn
            .prepare_cached("INSERT OR IGNORE INTO vectors VALUES ('m', ?1, ?2, ?3, '')")
            .unwrap()
            .execute(params![RECIPE, hash, v])
            .unwrap();
    }

    const ASKED: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.6, 0.8, 0.0, 0.0],
    ];

    fn hosted(data: &tempfile::TempDir) -> InferHost {
        InferHost::start(
            data.path(),
            Arc::new(crate::HashEmbedder::new(4)),
            Arc::new(Numbered),
            1,
            Limits::default(),
        )
        .unwrap()
    }

    /// The held vectors' answer, once they are built.
    fn held(idx: &Index, items: &str, qv: &[f32]) -> Vec<(String, f32)> {
        let began = Instant::now();
        loop {
            if let Some(near) = idx.held_nearest(items, "m", qv).unwrap() {
                return near;
            }
            assert!(
                began.elapsed().as_secs() < 120,
                "the vectors were never held"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Both paths give what a full sort keeps, in every view.
    fn same_in_every_view(idx: &Index) {
        for qv in ASKED {
            for config in [&MINE, &MINE_AND_ROOMS, &SHARED, &SHARED_AND_ROOMS] {
                let items = config.items_table;
                let want = scanned(idx, items, &qv);
                assert_eq!(want.len(), POOL, "{items}");
                assert_eq!(idx.nearest(items, "m", &qv).unwrap(), want, "{items}");
                assert_eq!(held(idx, items, &qv), want, "{items}");
            }
        }
    }

    #[test]
    fn the_nearest_notes_are_those_a_full_sort_keeps_in_its_order() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 300, 6, 0);
        let _host = hosted(&data);
        same_in_every_view(&idx);
    }

    /// A vector written after the held ones were built is in the very next answer, and a table
    /// built again is not answered from what the old one held.
    #[test]
    fn held_vectors_follow_the_table() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 300, 1, 0);
        let host = hosted(&data);
        same_in_every_view(&idx);
        assert_eq!(host.held_vectors(), 300);

        // Nearer to the second query than all that came before.
        add(&idx, 300, 2000, false, false);
        let second = idx
            .held_nearest(MINE.items_table, "m", &ASKED[1])
            .unwrap()
            .expect("new rows are read at once, not built again");
        assert_eq!(second[0].0, "n000300.md");
        assert_eq!(host.held_vectors(), 301);
        same_in_every_view(&idx);

        idx.conn
            .execute_batch(
                "DELETE FROM vectors;
                 INSERT INTO vectors
                 SELECT 'm', 1, text_hash, x'0000803f000000000000000000000000', ''
                 FROM notes ORDER BY id DESC;",
            )
            .unwrap();
        same_in_every_view(&idx);
    }

    /// The nearest texts may all be out of the view, so more are asked for.
    #[test]
    fn a_view_that_leaves_out_the_nearest_texts_is_still_filled() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 1400, 1, 170);
        let _host = hosted(&data);
        same_in_every_view(&idx);
    }

    /// A view with next to none of the nearest texts would have the host send most of the table.
    #[test]
    fn a_view_holding_few_of_the_nearest_texts_is_scanned() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 1400, 1, 900);
        let _host = hosted(&data);
        held(&idx, MINE_AND_ROOMS.items_table, &ASKED[0]);
        let items = MINE.items_table;
        assert_eq!(idx.held_nearest(items, "m", &ASKED[0]).unwrap(), None);
        let want = scanned(&idx, items, &ASKED[0]);
        assert_eq!(idx.nearest(items, "m", &ASKED[0]).unwrap(), want);
    }

    /// Two texts can share a vector, so a tie at the cut can be between rows of the matrix.
    #[test]
    fn texts_that_tie_at_the_cut_are_all_returned() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 0, 1, 0);
        for i in 0..199 {
            add(&idx, i, i, false, false);
        }
        for i in (199..205).rev() {
            add(&idx, i, 500 + i, false, false);
        }
        idx.conn
            .execute_batch(
                "UPDATE vectors SET data = (SELECT data FROM vectors ORDER BY rowid DESC LIMIT 1)
                 WHERE rowid > 199",
            )
            .unwrap();
        let _host = hosted(&data);
        let want = scanned(&idx, MINE.items_table, &ASKED[0]);
        assert_eq!(want[199].0, "n000199.md");
        assert_eq!(held(&idx, MINE.items_table, &ASKED[0]), want);
    }

    /// A note edited while the host answers is still found by the text it held when asked.
    #[test]
    fn a_note_edited_while_the_host_answers_keeps_its_place() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 10, 1, 0);
        let server = brain_platform::ipc::Server::bind(data.path()).unwrap();
        let cache = data.path().join(crate::files::CACHE);
        let host = std::thread::spawn(move || {
            let mut stream = server.accept().unwrap();
            brain_platform::ipc::read_frame(&mut stream).unwrap();
            crate::db::open_copy(&cache)
                .unwrap()
                .execute("UPDATE notes SET text_hash = zeroblob(31) WHERE id = 1", [])
                .unwrap();
            let first = "0".repeat(64);
            let near = crate::infer::Response::Nearest(Some(vec![(first, 1.0)]));
            let bytes = serde_json::to_vec(&near).unwrap();
            brain_platform::ipc::write_frame(&mut stream, &bytes).unwrap();
        });
        let got = idx
            .held_nearest(MINE_AND_ROOMS.items_table, "m", &ASKED[0])
            .unwrap();
        host.join().unwrap();
        assert_eq!(got, Some(vec![("rooms/n000000.md".to_string(), 1.0)]));
    }

    #[test]
    fn the_host_is_asked_only_for_a_large_table() {
        let data = tempfile::tempdir().unwrap();
        let idx = filled(&data, 300, 1, 0);
        let host = hosted(&data);
        idx.nearest(MINE.items_table, "m", &ASKED[0]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(host.held_vectors(), 0);
        idx.conn
            .execute(
                "INSERT INTO vectors(rowid, model, recipe, text_hash, data, used)
                 VALUES (?1, 'other', 1, x'ff', x'00', '')",
                [HELD_FROM],
            )
            .unwrap();
        let began = Instant::now();
        while host.held_vectors() != 300 {
            assert!(began.elapsed().as_secs() < 60, "the host was never asked");
            idx.nearest(MINE.items_table, "m", &ASKED[0]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Vaults of the sizes brain is to search. Run in a release build with `--ignored`.
    #[test]
    #[ignore = "minutes in a debug build"]
    fn the_held_vectors_match_the_scan_on_a_large_vault() {
        // A text a note at the first, and six to a text at the second.
        for (notes, per_text) in [(150_000, 1), (312_000, 6)] {
            let data = tempfile::tempdir().unwrap();
            let idx = filled(&data, notes, per_text, 0);
            let _host = hosted(&data);
            same_in_every_view(&idx);
        }
    }

    /// Hydration as it was: one row asked for at a time.
    fn one_by_one(idx: &Index, items: &str, asked: &[(String, f64)], q: &Query<'_>) -> Vec<Hit> {
        let mut hits = Vec::new();
        for (path, score) in asked {
            let mut st = idx
                .conn
                .prepare_cached(&format!(
                    "SELECT n.note, n.title, n.kind, {}, c.body, n.place, k.first_seen,
                            k.changed, k.told_said
                     FROM {items} n JOIN known k ON k.id = n.id
                     JOIN notes_content c ON c.id = n.id
                     {}
                     WHERE n.path = ?1",
                    sharing::EFFECTIVE,
                    sharing::join_vault()
                ))
                .unwrap();
            let mut rows = st.query([path]).unwrap();
            let Some(r) = rows.next().unwrap() else {
                continue;
            };
            let text = |i| r.get::<_, String>(i).unwrap();
            let maybe = |i| r.get::<_, Option<String>>(i).unwrap();
            let kind = Kind::parse(&text(2));
            if q.kinds.is_some_and(|ks| !ks.contains(&kind)) {
                continue;
            }
            hits.push(Hit {
                note: crate::record_id(r, 0).unwrap(),
                path: path.clone(),
                title: text(1),
                kind,
                disclosure: Disclosure::parse(&text(3)),
                place: Place::parse(&text(5)),
                score: *score,
                snippet: snippet(&text(4)),
                body: text(4),
                changed: maybe(7).map(|d| d.parse().unwrap()),
                first_seen: text(6).parse().unwrap(),
                said: recent::said(maybe(8).as_deref(), q.today),
                overtaken_by: None,
                older_than: None,
                added: false,
            });
        }
        hits
    }

    /// A pool read in one query is, hit for hit, the one read a note at a time: in the pool's
    /// order, in every view, without what the view or the query's kinds leave out.
    #[test]
    fn a_pool_is_hydrated_in_its_order_without_what_the_view_leaves_out() {
        let data = tempfile::tempdir().unwrap();
        let idx = empty(&data);
        idx.conn
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO meta (key, value) VALUES ('vault', 'v');
                 INSERT INTO store.vaults VALUES ('v', '/v', NULL, 'Saved', '', 1);",
            )
            .unwrap();
        let mut asked = Vec::new();
        for i in 0..60u32 {
            let odd = ["", " \"q\"", " \\b", " é 名 𝒳", " a\u{0}b"][i as usize % 7 % 5];
            let path = format!("{}n{i:02}{odd}.md", if i % 5 == 0 { "rooms/" } else { "" });
            let note = format!("00000000-0000-0000-0000-{i:012}");
            let kind = if i % 4 == 0 { "rule" } else { "knowledge" };
            let shared = if i % 3 == 0 { "private" } else { "shared" };
            idx.conn
                .execute(
                    "INSERT INTO notes (id, note, path, hash, size, mtime_ns, title, tags, kind,
                         place, disclosure, text_hash, no_ai)
                     VALUES (?1, ?2, ?3, x'00', 0, 0, ?3, '', ?4, 'kept', ?5, x'00', 0)",
                    params![i + 1, note, path, kind, shared],
                )
                .unwrap();
            idx.conn
                .execute(
                    "INSERT INTO notes_content VALUES (?1, ?2, '', ?3)",
                    params![i + 1, path, format!("body {i}")],
                )
                .unwrap();
            idx.conn
                .execute(
                    "INSERT INTO store.notes (id, source, path, size, mtime_ns, file_hash,
                         words_hash, here, first_seen, changed, said)
                     VALUES (?1, 1, ?2, 0, 0, x'00', x'00', 1, '2026-01-01', '2026-02-02',
                         '2026-03-03')",
                    params![note, path],
                )
                .unwrap();
            asked.push((path, f64::from(i)));
        }
        // Not the order of the rows, and a path no note holds.
        asked.reverse();
        asked.insert(7, ("gone.md".to_string(), 0.5));
        let today = jiff::civil::date(2026, 6, 1);
        let rules = [Kind::Rule];
        for config in [&MINE, &MINE_AND_ROOMS, &SHARED, &SHARED_AND_ROOMS] {
            for kinds in [None, Some(&rules[..])] {
                let q = Query {
                    text: "",
                    limit: 10,
                    kinds,
                    scope: Scope::Mine,
                    rerank: false,
                    include_rooms: false,
                    today,
                };
                let got = idx.hits(config.items_table, &asked, &q).unwrap();
                let want = one_by_one(&idx, config.items_table, &asked, &q);
                assert!(!want.is_empty() && want.len() < asked.len());
                assert_eq!(format!("{got:#?}"), format!("{want:#?}"));
                let order: Vec<f64> = got.iter().map(|h| h.score).collect();
                assert!(order.is_sorted_by(|a, b| a > b), "{order:?}");
            }
        }
    }

    /// Scores a passage by the number it holds, and fails on one that holds none.
    struct Numbered;

    impl Reranker for Numbered {
        fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            Ok(passages.iter().map(|p| p.parse().ok()).collect())
        }

        fn fingerprint(&self) -> &str {
            "numbered"
        }
    }

    #[test]
    fn forgotten_pairs_are_scored_again() {
        let docs = ["1", "2"].map(String::from);
        let mut scores = Scores::default();
        scores.ranked(&Numbered, "q", &docs).unwrap();
        scores.forget();
        scores.ranked(&Numbered, "q", &docs).unwrap();
        assert_eq!(scores.pairs_scored(), 2);
        assert_eq!(scores.held.len(), 2);
    }

    #[test]
    fn pairs_taken_for_a_recheck_are_dropped_when_forgotten_meanwhile() {
        let docs = ["1", "2"].map(String::from);
        let mut memory = Scores::default();
        let mut taken = memory.take();
        taken.ranked(&Numbered, "q", &docs).unwrap();
        memory.forget();
        memory.restore(taken);
        assert_eq!(memory.held.len(), 0);
        let mut taken = memory.take();
        taken.ranked(&Numbered, "q", &docs).unwrap();
        memory.restore(taken);
        assert_eq!(memory.held.len(), 2);
    }

    #[test]
    fn a_forget_before_the_take_does_not_drop_what_was_taken() {
        let docs = ["1", "2"].map(String::from);
        let mut memory = Scores::default();
        memory.forget();
        let mut taken = memory.take();
        taken.ranked(&Numbered, "q", &docs).unwrap();
        memory.restore(taken);
        assert_eq!(memory.held.len(), 2);
    }

    #[test]
    fn a_pair_the_model_fails_on_is_left_out_and_asked_again() {
        let docs = ["1", "no score", "2"].map(String::from);
        let mut scores = Scores::default();
        for _ in 0..2 {
            let order = scores.ranked(&Numbered, "q", &docs).unwrap();
            assert_eq!(order, [(2, 2.0), (0, 1.0)]);
        }
        assert_eq!(scores.pairs_scored(), 2);
        assert_eq!(scores.held.len(), 2);
    }

    #[test]
    fn notes_the_rankings_score_the_same_go_by_path() {
        let fused: HashMap<String, f64> = (0..40).map(|i| (format!("n{i:02}.md"), 0.5)).collect();
        let kept: Vec<String> = best(fused, 3).into_iter().map(|(p, _)| p).collect();
        assert_eq!(kept, ["n00.md", "n01.md", "n02.md"]);
    }
}
