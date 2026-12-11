//! Hybrid search: BM25 over the text, vectors when a model is loaded, and the link graph, fused
//! by weighted reciprocal rank; the cross-encoder reranks the top when asked. A shared-only search
//! reads every lane through `shared_notes`, so a private note never takes a place in the results.

use std::cell::RefMut;
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::Path;

use anyhow::Context;
use brain_note::{Disclosure, Kind, Place, is_post};
use jiff::civil::Date;
use ll_core::embed::EmbeddingProvider;
use ll_core::rerank::rerank;
use ll_core::scoring::{
    FtsConfig, FusionWeights, add_weighted_rrf, fts_escape_or, try_fts_bm25_query,
};
use rusqlite::params;

use crate::Index;
use crate::embed::RECIPE;
use crate::links::Links;
use crate::recent::{self, DeclarationGraph};
use crate::reindex::sha256;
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
/// `TOPIC_WORDS` words; see there for shorter ones). Fitted on Robin's
/// fifteen questions in Part 2's Live check (2026-11-26): vector similarity could not tell an
/// answer from a near topic (the groups overlapped), while a cut at 0 here kept 3 of 4 answerable
/// questions and dropped 8 of 9 the vault cannot answer.
pub const RERANK_FLOOR: f64 = 0.0;

/// With no hit, the lowest score still named as close, and how many. Sessions search by lists of
/// keywords, which the cross-encoder scores low though the note is on the subject: on 26 such
/// searches of Robin's that found nothing (2026-12-04) the best note scored -6.4 or more, and on 11
/// about subjects the vault does not hold, -9.3 or less. It says what is on the subject, never what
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
fn passage(title: &str, body: &str) -> String {
    format!("{title}\n{body}")
}

/// Whether a judged note is a hit: it scored at the floor, or a topic's every word is in it.
fn stands(score: f64, holds_topic: bool) -> bool {
    score >= RERANK_FLOOR || holds_topic
}

/// Whether a reranked search for `query` would take a note of `title` and `body` as a hit: judged
/// on the query and, when it asks for the latest, on the topic cut out of it. Needs ONNX Runtime;
/// a model that scores nothing answers nothing.
pub fn answers(query: &str, title: &str, body: &str) -> anyhow::Result<bool> {
    let doc = [(String::new(), passage(title, body))];
    // Decided on what the person typed, as a search decides it.
    let short = is_topic(query);
    let topic = recent::latest(query).flatten();
    for text in std::iter::once(query).chain(topic.as_deref()) {
        let Some(judged) = rerank(text, &doc, 1).into_iter().next() else {
            continue;
        };
        let holds = match every_word(text).filter(|_| short) {
            Some(every) => holds_alone(&every, title, body)?,
            None => false,
        };
        if stands(judged.score, holds) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The index's tokenizer, as `migrations/index2` made its table.
const TOKENIZE: &str = "porter unicode61 remove_diacritics 1";

/// Whether the FTS expression `every` matches this note, as the index would match it.
fn holds_alone(every: &str, title: &str, body: &str) -> anyhow::Result<bool> {
    let alone = crate::db::open_memory()?;
    alone.execute_batch(&format!(
        "CREATE VIRTUAL TABLE note USING fts5(title, body, tokenize = '{TOKENIZE}')"
    ))?;
    alone.execute("INSERT INTO note VALUES (?1, ?2)", [title, body])?;
    Ok(alone.query_row(
        "SELECT count(*) > 0 FROM note WHERE note MATCH ?1",
        [every],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tokenizer {
    #[test]
    fn a_saved_note_is_matched_as_the_index_matches() {
        let index = include_str!("../migrations/index2/0001_index.sql");
        assert!(index.contains(&format!("tokenize = '{}'", super::TOKENIZE)));
    }
}

#[cfg(test)]
type ProbeHook = Box<dyn FnOnce() + Send>;

/// What a search read, for the tests that hold it to reading no more than it must.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct SearchProbes {
    pub(crate) hydration_queries: usize,
    pub(crate) hydrated_rows: usize,
    pub(crate) links_loads: usize,
    pub(crate) declaration_loads: usize,
    /// Run once, as the link graph is about to be read from the index.
    pub(crate) between_generation_and_load: Option<ProbeHook>,
    /// The same as the declarations are about to be.
    pub(crate) between_generation_and_declarations: Option<ProbeHook>,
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
    /// A model that would not load: it scores nothing, whatever is asked.
    #[cfg(test)]
    force_empty: bool,
}

impl Scores {
    /// How many pairs the model has scored into this memory since it was made.
    pub fn pairs_scored(&self) -> usize {
        self.scored
    }

    /// Forgets each pair not asked for since the last call, so none is held for ever.
    pub fn keep_asked(&mut self) {
        self.held.retain(|_, (_, asked)| std::mem::take(asked));
    }

    /// The place and score of each of `docs` against `text`, best first. Only a pair not held goes
    /// to the model; one it fails on is left out and not held.
    fn ranked(&mut self, text: &str, docs: &[(String, String)]) -> Vec<(usize, f64)> {
        let asked = sha256(text);
        let keys: Vec<Pair> = docs.iter().map(|(_, doc)| (asked, sha256(doc))).collect();
        let new: Vec<usize> = (0..docs.len())
            .filter(|&i| !self.held.contains_key(&keys[i]))
            .collect();
        let unscored: Vec<(String, String)> = new.iter().map(|&i| docs[i].clone()).collect();
        // Nothing to ask is nothing to load the model for.
        if !unscored.is_empty() {
            #[cfg(test)]
            if self.force_empty {
                return Vec::new();
            }
            for r in rerank(text, &unscored, unscored.len()) {
                self.held.insert(keys[new[r.index]], (r.score, false));
                self.scored += 1;
            }
        }
        let mut order: Vec<(usize, f64)> = keys
            .iter()
            .enumerate()
            .filter_map(|(i, key)| {
                let (score, asked) = self.held.get_mut(key)?;
                *asked = true;
                Some((i, *score))
            })
            .collect();
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        order
    }
}

const WEIGHTS: &str = "10.0, 5.0, 1.0";

const fn over(items: &'static str) -> FtsConfig {
    FtsConfig::new("notes_fts", "notes_content", items, "id", "path", WEIGHTS)
}

const MINE: FtsConfig = over("(SELECT * FROM notes WHERE path NOT LIKE 'rooms/%')");
const MINE_AND_ROOMS: FtsConfig = over("notes");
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

/// How many fused candidates the kinds filter and the limit choose from.
const POOL: usize = 200;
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

/// The dot product of `query` with the little-endian `f32`s of `blob`, summed as
/// `ll_core::scoring::dot_product` sums them. A blob of any other length is not a vector of this
/// model, and has no score.
pub(crate) fn dot_le_bytes(query: &[f32], blob: &[u8]) -> Option<f32> {
    if blob.len() != query.len() * 4 {
        return None;
    }
    Some(
        query
            .iter()
            .zip(blob.as_chunks::<4>().0)
            .map(|(&q, b)| q * f32::from_le_bytes(*b))
            .sum(),
    )
}

/// A path and its score, ordered so the worst of a pool is the greatest: the lowest score, and of
/// equal scores the last path.
struct WorstFirst {
    score: f32,
    path: String,
}

impl Ord for WorstFirst {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then_with(|| self.path.cmp(&other.path))
    }
}

impl PartialOrd for WorstFirst {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for WorstFirst {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for WorstFirst {}

/// The `cap` best of the scored paths pushed, one entry for each path: what sorting them all and
/// cutting gives, without keeping the rest. A path is copied only once it makes the pool.
struct TopPool {
    cap: usize,
    heap: BinaryHeap<WorstFirst>,
}

impl TopPool {
    fn new(cap: usize) -> TopPool {
        TopPool {
            cap,
            heap: BinaryHeap::with_capacity(cap + 1),
        }
    }

    fn push(&mut self, score: f32, path: &str) {
        if self.heap.len() >= self.cap {
            let Some(worst) = self.heap.peek() else {
                return;
            };
            let better = score
                .total_cmp(&worst.score)
                .then_with(|| worst.path.as_str().cmp(path));
            if better != Ordering::Greater {
                return;
            }
            self.heap.pop();
        }
        self.heap.push(WorstFirst {
            score,
            path: path.to_owned(),
        });
    }

    /// Best first, equal scores by path.
    fn into_sorted(self) -> Vec<(String, f32)> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|w| (w.path, w.score))
            .collect()
    }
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
    one_post_per_room_by(hits, |h| h.path.as_str());
}

/// `one_post_per_room` for anything that has a path.
fn one_post_per_room_by<T>(items: &mut Vec<T>, path_of: impl Fn(&T) -> &str) {
    let mut rooms = HashSet::new();
    let (first, rest): (Vec<T>, Vec<T>) = std::mem::take(items).into_iter().partition(|item| {
        let room = path_of(item)
            .strip_prefix("rooms/")
            .and_then(|p| p.split_once('/'));
        room.is_none_or(|(room, _)| rooms.insert(room.to_owned()))
    });
    *items = first;
    items.extend(rest);
}

fn file_stem(path: &str) -> &str {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

impl Index {
    pub fn search(
        &self,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
    ) -> anyhow::Result<Found> {
        self.search_remembering(q, provider, &mut Scores::default())
    }

    /// `search`, asking the cross-encoder only for the pairs `scores` does not hold.
    pub fn search_remembering(
        &self,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        scores: &mut Scores,
    ) -> anyhow::Result<Found> {
        if q.rerank {
            crate::embed::runtime().context("reranking needs ONNX Runtime")?;
        }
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
        // Decided on what the person typed, never on a topic cut out of it below.
        let short = is_topic(&text);
        let (mut found, judged, tail) = self.judged(&text, short, q, provider, &[], scores)?;
        // Asking for the latest: the topic is also asked on its own, since a question's framing
        // can leave every note under the floor, and the answer is ordered by date.
        if found.reranked
            && let Some(topic) = recent::latest(&text)
        {
            if let Some(topic) = topic {
                // The whole question may have found a note the topic alone ranks too low to
                // judge, as in a long note about many things, so those are judged on it too.
                let (about, ..) = self.judged(&topic, short, q, provider, &judged, scores)?;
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
        let shown = if found.hits.is_empty() {
            &mut found.near
        } else {
            found.near.clear();
            &mut found.hits
        };
        one_post_per_room(shown);
        self.mark_overtaken(shown, &tail, q)?;
        shown.truncate(q.limit);
        Ok(found)
    }

    /// Every hit for `text`, ranked, and judged by the cross-encoder when the query asks, with the
    /// paths it judged: the top of the ranking and each of `also`. A `short` search also keeps the
    /// judged notes `holding_all` of `text`. Only the top `limit` hits, and at least `RERANK_TOP`,
    /// are read from the index; the score of each pooled note left below them comes last, for a
    /// note that overtakes a hit to be read when it is needed.
    fn judged(
        &self,
        text: &str,
        short: bool,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        also: &[String],
        scores: &mut Scores,
    ) -> anyhow::Result<(Found, Vec<String>, HashMap<String, f64>)> {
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
        found.words = !bm25.is_empty();
        add_weighted_rrf(
            &mut fused,
            weights.bm25,
            bm25.iter().map(|(_, p, _)| p.as_str()),
        );

        if let Some(provider) = provider {
            let qv = provider.embed_query(text)?;
            let mut st = self.conn.prepare_cached(&format!(
                "SELECT n.path, v.data FROM vectors v JOIN {items} n ON n.text_hash = v.text_hash
                 WHERE v.model = ?1 AND v.recipe = ?2"
            ))?;
            let mut rows = st.query(params![provider.config().model_id, RECIPE])?;
            let mut top = TopPool::new(POOL);
            while let Some(r) = rows.next()? {
                // A vector that is not this model's width, or not a blob, is a note not yet
                // embedded: the next embed pass finds it pending and writes it again.
                let Some(score) = r
                    .get_ref(1)?
                    .as_blob()
                    .ok()
                    .and_then(|b| dot_le_bytes(&qv, b))
                else {
                    continue;
                };
                top.push(score, r.get_ref(0)?.as_str()?);
            }
            // Copies of a text tie here too, and go by path like every other tie.
            let scored = top.into_sorted();
            add_weighted_rrf(
                &mut fused,
                weights.vec,
                scored.iter().map(|(p, _)| p.as_str()),
            );
        }

        let seeds: Vec<String> = best(fused.clone(), SEEDS)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        if !seeds.is_empty() {
            self.with_links(items, |links| {
                add_weighted_rrf(&mut fused, weights.ppr, links.walk(&seeds).into_iter());
            })?;
        }

        let need = q.limit.max(RERANK_TOP);
        let mut candidates = best(fused, POOL);
        if let Some(kinds) = q.kinds {
            candidates = self.filter_kinds(items, candidates, kinds)?;
        }
        if !q.rerank {
            one_post_per_room_by(&mut candidates, |(p, _)| p.as_str());
        }
        let tail = candidates.split_off(candidates.len().min(need));
        let mut asked = candidates.clone();
        if q.rerank {
            for path in also {
                if !asked.iter().any(|(p, _)| p == path) {
                    asked.push((path.clone(), 0.0));
                }
            }
        }
        let mut by_path: HashMap<String, Hit> = self
            .hits_batch(items, &asked, q)?
            .into_iter()
            .map(|h| (h.path.clone(), h))
            .collect();
        let mut hits: Vec<Hit> = candidates
            .iter()
            .filter_map(|(p, _)| by_path.get(p).cloned())
            .collect();

        let mut judged = Vec::new();
        let mut tail_scores = HashMap::new();
        if q.rerank {
            let mut pool = hits[..hits.len().min(RERANK_TOP)].to_vec();
            for path in also {
                if !pool.iter().any(|h| h.path == *path) {
                    pool.extend(by_path.get(path).cloned());
                }
            }
            let docs: Vec<(String, String)> = pool
                .iter()
                .map(|h| (h.path.clone(), passage(&h.title, &h.body)))
                .collect();
            let order = scores.ranked(text, &docs);
            let holding = if short {
                self.holding_all(text, config)?
            } else {
                HashSet::new()
            };
            // A cross-encoder that scored nothing (its model would not load) leaves the fused
            // order, judged by words as an unreranked search is.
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
            } else {
                // A room's posts go below every other hit, as in an unreranked search, so a note
                // behind more posts than are read is not left out.
                let mut all = candidates;
                all.extend(tail);
                one_post_per_room_by(&mut all, |(p, _)| p.as_str());
                let tail = all.split_off(all.len().min(need));
                let moved: Vec<(String, f64)> = all
                    .iter()
                    .filter(|(p, _)| !by_path.contains_key(p))
                    .cloned()
                    .collect();
                by_path.extend(
                    self.hits_batch(items, &moved, q)?
                        .into_iter()
                        .map(|h| (h.path.clone(), h)),
                );
                hits = all
                    .iter()
                    .filter_map(|(p, score)| {
                        by_path.get(p).map(|h| Hit {
                            score: *score,
                            ..h.clone()
                        })
                    })
                    .collect();
                tail_scores = tail.into_iter().collect();
            }
        } else {
            tail_scores = tail.into_iter().collect();
        }

        found.hits = hits;
        Ok((found, judged, tail_scores))
    }

    /// The paths in the scope's view holding the two rarest words of `text` that name something,
    /// or the one when it names one: none when even those are held by more than `GROUP_NOTES`
    /// notes and `GROUP_SHARE` of the view, so common words never make a subject. One word alone
    /// is not enough: a newer note sharing a client's name may be about another of their matters.
    /// A word is a run of letters and digits, as the index splits it, so "Acme's" counts as "acme".
    fn subject(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>> {
        let mut held: Vec<HashSet<String>> = Vec::new();
        let runs = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 1);
        for word in runs {
            let holding = self.holding_all(word, config)?;
            if !holding.is_empty() {
                held.push(holding);
            }
        }
        held.sort_by_key(HashSet::len);
        let rarest = match held.as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [first, second, ..] => Some(first.intersection(second).cloned().collect()),
        };
        let Some(subject) = rarest else {
            return Ok(HashSet::new());
        };
        let view: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM {}", config.items_table),
            [],
            |r| r.get(0),
        )?;
        let common =
            subject.len() > GROUP_NOTES && subject.len() as f64 > GROUP_SHARE * view as f64;
        Ok(if common { HashSet::new() } else { subject })
    }

    /// Within the hits on the question's subject, the newest is placed above the older ones that
    /// stood above it, each of which is marked. Posts and notes are kept apart: a post never moves
    /// a note, and the hits keep their judged order otherwise.
    fn newer_first(&self, hits: &mut [Hit], text: &str, config: &FtsConfig) -> anyhow::Result<()> {
        let subject = self.subject(text, config)?;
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

    /// The paths in the scope's view of the notes holding every word of `text` that names
    /// something: none when it holds only words such as "what" and "the".
    fn holding_all(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>> {
        let Some(every) = every_word(text) else {
            return Ok(HashSet::new());
        };
        let (fts, items) = (config.fts_table, config.items_table);
        let mut st = self.conn.prepare(&format!(
            "SELECT n.path FROM {fts} JOIN {items} n ON n.id = {fts}.rowid WHERE {fts} MATCH ?1"
        ))?;
        let paths = st.query_map([every], |r| r.get(0))?;
        Ok(paths.collect::<Result<_, _>>()?)
    }

    /// The candidates the scope's view holds a note of a kind in `kinds` for, in their order.
    fn filter_kinds(
        &self,
        items: &str,
        candidates: Vec<(String, f64)>,
        kinds: &[Kind],
    ) -> anyhow::Result<Vec<(String, f64)>> {
        let paths: Vec<&str> = candidates.iter().map(|(p, _)| p.as_str()).collect();
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT n.path, n.kind FROM {items} n
             WHERE n.path IN (SELECT value FROM json_each(?1))"
        ))?;
        let rows = st.query_map([serde_json::to_string(&paths)?], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut allowed = HashSet::new();
        for row in rows {
            let (path, kind) = row?;
            if kinds.contains(&Kind::parse(&kind)) {
                allowed.insert(path);
            }
        }
        Ok(candidates
            .into_iter()
            .filter(|(p, _)| allowed.contains(p))
            .collect())
    }

    /// The notes at the paths of `scored` as hits with the score beside each, in its order, in one
    /// query: those the scope's view holds and the query takes the kind of. A path the view does
    /// not hold is not a hit; any other failure is an error.
    fn hits_batch(
        &self,
        items: &str,
        scored: &[(String, f64)],
        q: &Query<'_>,
    ) -> anyhow::Result<Vec<Hit>> {
        let paths: Vec<&str> = scored.iter().map(|(p, _)| p.as_str()).collect();
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT n.path, n.note, n.title, n.kind, {}, c.body, n.place, k.first_seen,
                    k.changed, k.told_said
             FROM {items} n JOIN known k ON k.id = n.id JOIN notes_content c ON c.id = n.id
             {}
             WHERE n.path IN (SELECT value FROM json_each(?1))",
            sharing::EFFECTIVE,
            sharing::join_vault()
        ))?;
        let mut rows = st.query([serde_json::to_string(&paths)?])?;
        let by_score: HashMap<&str, f64> = scored.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        let mut found = HashMap::new();
        #[cfg(test)]
        let mut read = 0;
        while let Some(r) = rows.next()? {
            #[cfg(test)]
            {
                read += 1;
            }
            let kind = Kind::parse(&r.get::<_, String>(3)?);
            if q.kinds.is_some_and(|ks| !ks.contains(&kind)) {
                continue;
            }
            let path: String = r.get(0)?;
            let body: String = r.get(5)?;
            let changed: Option<String> = r.get(8)?;
            let dates: Option<String> = r.get(9)?;
            found.insert(
                path.clone(),
                Hit {
                    note: crate::record_id(r, 1)?,
                    title: r.get(2)?,
                    kind,
                    disclosure: Disclosure::parse(&r.get::<_, String>(4)?),
                    place: Place::parse(&r.get::<_, String>(6)?),
                    score: by_score[path.as_str()],
                    snippet: snippet(&body),
                    body,
                    changed: changed.as_deref().map(str::parse).transpose()?,
                    first_seen: r.get::<_, String>(7)?.parse()?,
                    said: recent::said(dates.as_deref(), q.today),
                    overtaken_by: None,
                    older_than: None,
                    added: false,
                    path,
                },
            );
        }
        #[cfg(test)]
        {
            let mut probes = self.probes.borrow_mut();
            probes.hydration_queries += 1;
            probes.hydrated_rows += read;
        }
        Ok(scored.iter().filter_map(|(p, _)| found.remove(p)).collect())
    }

    /// Marks each hit within the limit that another note corrects or supersedes, and lists that
    /// note directly above it: from further down the search's own hits when it is one of them, or
    /// added when the hit it overtakes was itself judged.
    fn mark_overtaken(
        &self,
        hits: &mut Vec<Hit>,
        tail_scores: &HashMap<String, f64>,
        q: &Query<'_>,
    ) -> anyhow::Result<()> {
        let items = config(q).items_table;
        self.with_declarations(items, q.today, |marks| {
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
                let below = listed.is_none() && tail_scores.contains_key(by);
                // Nothing to do when it is already above, or when it would be added over a hit the
                // search never judged. A hit ranked below those read is not added: it is the search's
                // own, as if it were listed. Each is raised once, so a ring of declarations ends.
                let settled = match listed {
                    Some(at) => at < i,
                    None => !below && hits[i].added,
                };
                if settled || !raised.insert(by) {
                    i += 1;
                    continue;
                }
                let over = match listed {
                    Some(at) => Some(hits.remove(at)),
                    None => match tail_scores.get(by) {
                        Some(&score) => self
                            .hits_batch(items, &[(by.to_string(), score)], q)?
                            .into_iter()
                            .next(),
                        None => self
                            .hits_batch(items, &[(by.to_string(), hits[i].score)], q)?
                            .into_iter()
                            .next()
                            .map(|h| Hit { added: true, ..h }),
                    },
                };
                // The one just placed here is looked at next: it may be overtaken in turn.
                match over {
                    Some(over) => hits.insert(i, over),
                    None => i += 1,
                }
            }
            Ok(())
        })
    }

    /// What the database had been through when it was read: commits by other connections to the
    /// index and to the store, and this connection's own writes.
    fn generation(&self) -> anyhow::Result<DbGeneration> {
        let version = |schema: &str| {
            self.conn
                .query_row(&format!("PRAGMA {schema}.data_version"), [], |r| r.get(0))
        };
        Ok(DbGeneration {
            main_version: version("main")?,
            store_version: version("store")?,
            local_changes: self.conn.total_changes(),
        })
    }

    /// The cache, emptied if the database has changed since what it holds was read. The
    /// generation is read first, so what is read after it is held under it: a commit that lands
    /// in between is held under the older one and read again next time.
    fn current_cache(&self) -> anyhow::Result<RefMut<'_, SearchCache>> {
        let generation = self.generation()?;
        let mut cache = self.search_cache.borrow_mut();
        if cache.generation != Some(generation) {
            *cache = SearchCache {
                generation: Some(generation),
                ..Default::default()
            };
        }
        Ok(cache)
    }

    /// Runs `f` on the links between notes in `items`, read again only when the database has
    /// changed since they were.
    fn with_links<R>(&self, items: &'static str, f: impl FnOnce(&Links) -> R) -> anyhow::Result<R> {
        let mut cache = self.current_cache()?;
        let links = match cache.links.entry(items) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(room) => {
                #[cfg(test)]
                self.probe_load(|p| (&mut p.links_loads, &mut p.between_generation_and_load));
                room.insert(self.load_links(items)?)
            }
        };
        Ok(f(links))
    }

    /// Runs `f` on which note each note is overtaken by on `today`, as `view` holds the notes. What
    /// the declarations say is read again only when the database has changed since; the day is
    /// not part of it, so a mark that comes with a date is found without reading them again.
    fn with_declarations<R>(
        &self,
        view: &'static str,
        today: Date,
        f: impl FnOnce(&HashMap<&str, &str>) -> anyhow::Result<R>,
    ) -> anyhow::Result<R> {
        let mut cache = self.current_cache()?;
        let cache = &mut *cache;
        let graph = match &mut cache.declarations {
            Some(held) => held,
            empty => {
                #[cfg(test)]
                self.probe_load(|p| {
                    (
                        &mut p.declaration_loads,
                        &mut p.between_generation_and_declarations,
                    )
                });
                empty.insert(recent::load_declarations(&self.conn)?)
            }
        };
        let seen = match cache.declaration_seen.entry(view) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(room) => room.insert(recent::seen_in(&self.conn, view, graph)?),
        };
        f(&recent::resolve_overtakers(graph, today, seen))
    }

    /// Counts a read of the index, and runs what a test wants done as it is about to be read:
    /// `which` picks the counter and the thing to run.
    #[cfg(test)]
    fn probe_load(&self, which: fn(&mut SearchProbes) -> (&mut usize, &mut Option<ProbeHook>)) {
        let mut probes = self.probes.borrow_mut();
        let (loads, hook) = which(&mut probes);
        *loads += 1;
        if let Some(write) = hook.take() {
            write();
        }
    }

    /// Which note each note is overtaken by, by path, on `today` in `view`.
    pub(crate) fn overtakers_for(
        &self,
        view: &'static str,
        today: Date,
    ) -> anyhow::Result<HashMap<String, String>> {
        self.with_declarations(view, today, |marks| {
            Ok(marks
                .iter()
                .map(|(target, over)| (target.to_string(), over.to_string()))
                .collect())
        })
    }

    /// Links between notes in `items`, both ways, with targets resolved by lowercased file stem
    /// as wikilinks are. A note outside `items` is not in the graph, so it cannot be reached, and
    /// a note that no link in the graph names is left out: it would score nothing.
    fn load_links(&self, items: &str) -> anyhow::Result<Links> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT l.source_id, l.target FROM links l JOIN {items} n ON n.id = l.source_id"
        ))?;
        let edges: Vec<(i64, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        if edges.is_empty() {
            return Ok(Links::new(Vec::new()));
        }
        let sources: HashSet<i64> = edges.iter().map(|(source, _)| *source).collect();
        let targets: HashSet<&str> = edges.iter().map(|(_, target)| target.as_str()).collect();

        // Paths come in order, so the last note of a stem is the one a link to it reaches.
        let mut st = self
            .conn
            .prepare_cached(&format!("SELECT id, path FROM {items} ORDER BY path"))?;
        let mut paths = Vec::new();
        let mut at: HashMap<i64, usize> = HashMap::new();
        let mut by_stem: HashMap<String, usize> = HashMap::new();
        let mut lowered = String::new();
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (id, path) = (r.get::<_, i64>(0)?, r.get_ref(1)?.as_str()?);
            let stem = file_stem(path);
            recent::lower_into(&mut lowered, stem);
            let source = sources.contains(&id);
            let target = targets.contains(lowered.as_str());
            if !source && !target {
                continue;
            }
            if source {
                at.insert(id, paths.len());
            }
            if target {
                by_stem.insert(lowered.clone(), paths.len());
            }
            paths.push(path.to_owned());
        }
        let mut links = Links::new(paths);
        for (source, target) in &edges {
            let (Some(&source), Some(&target)) = (at.get(source), by_stem.get(target.as_str()))
            else {
                continue;
            };
            if target != source {
                links.join(source, target);
            }
        }
        Ok(links)
    }
}

/// What a search held between calls, valid for one generation of the database.
#[derive(Default)]
pub(crate) struct SearchCache {
    generation: Option<DbGeneration>,
    /// The links of each items table.
    links: HashMap<&'static str, Links>,
    /// Who declares which notes, read over every note, and which of them each view holds.
    declarations: Option<DeclarationGraph>,
    declaration_seen: HashMap<&'static str, Vec<bool>>,
}

/// The state of the database that a held answer was read in.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DbGeneration {
    main_version: i64,
    store_version: i64,
    local_changes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, Durability};
    use crate::files;
    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, write_atomic};

    #[test]
    fn notes_the_rankings_score_the_same_go_by_path() {
        let fused: HashMap<String, f64> = (0..40).map(|i| (format!("n{i:02}.md"), 0.5)).collect();
        let kept: Vec<String> = best(fused, 3).into_iter().map(|(p, _)| p).collect();
        assert_eq!(kept, ["n00.md", "n01.md", "n02.md"]);
    }

    #[test]
    fn dot_le_bytes_matches_ll_core_dot_product_bit_for_bit() {
        let unit = |f: fn(f32) -> f32, k: f32| -> Vec<f32> {
            let v: Vec<f32> = (0..384).map(|i| f(i as f32 * k) / 15.0).collect();
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.into_iter().map(|x| x / norm).collect()
        };
        let q = unit(f32::sin, 0.137);
        let v = unit(f32::cos, 0.271);
        let blob: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(
            dot_le_bytes(&q, &blob).unwrap().to_bits(),
            ll_core::scoring::dot_product(&q, &v).to_bits()
        );
    }

    #[test]
    fn dot_le_bytes_returns_none_on_mismatched_and_non_multiple_of_4_blobs() {
        let q = vec![1.0_f32, 0.0, 0.0, 0.0];
        let valid: Vec<u8> = q.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert!(dot_le_bytes(&q, &valid).is_some());
        let mut unaligned = valid.clone();
        unaligned.extend_from_slice(&[0xDE, 0xAD, 0xBE]);
        assert_eq!(dot_le_bytes(&q, &unaligned), None);
        assert_eq!(dot_le_bytes(&q, &valid[..12]), None);
        let mut longer = valid;
        longer.extend_from_slice(&0.0_f32.to_le_bytes());
        assert_eq!(dot_le_bytes(&q, &longer), None);
    }

    #[test]
    fn top_pool_matches_full_sort_with_ties_and_nans() {
        let mut rows: Vec<(String, f32)> = (0..500)
            .rev()
            .map(|i| {
                let score = match i {
                    17 => f32::NAN,
                    42 => -0.0,
                    43 => 0.0,
                    _ => ((i % 25) as f32) * 0.04,
                };
                (format!("n{i:03}.md"), score)
            })
            .collect();
        let mut top = TopPool::new(POOL);
        for (p, s) in &rows {
            top.push(*s, p);
        }
        rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows.truncate(POOL);
        let got = top.into_sorted();
        assert_eq!(got.len(), rows.len());
        for (g, w) in got.iter().zip(&rows) {
            assert_eq!(g.0, w.0);
            assert_eq!(g.1.to_bits(), w.1.to_bits());
        }
    }

    /// A vault and an index of their own in two temporary folders, as the integration tests'
    /// fixture makes them, for the tests that look at what a search reads.
    struct TestIndex {
        vault: tempfile::TempDir,
        data: tempfile::TempDir,
    }

    impl TestIndex {
        fn new() -> TestIndex {
            TestIndex {
                vault: tempfile::tempdir().unwrap(),
                data: tempfile::tempdir().unwrap(),
            }
        }

        fn put(&self, rel: &str, text: &str) {
            write_atomic(
                self.vault.path(),
                Path::new(rel),
                text.as_bytes(),
                Privacy::Normal,
            )
            .unwrap();
        }

        /// A second connection to the index file, as another process holds it.
        fn sql(&self) -> rusqlite::Connection {
            db::open(
                &self.data.path().join(files::INDEX),
                db::INDEX_MIGRATIONS,
                Durability::Normal,
            )
            .unwrap()
        }

        fn index(&self) -> Index {
            let store = crate::store::MIGRATIONS;
            drop(
                db::open(
                    &self.data.path().join(files::STORE),
                    store,
                    Durability::Full,
                )
                .unwrap(),
            );
            let index = db::INDEX_MIGRATIONS;
            drop(
                db::open(
                    &self.data.path().join(files::INDEX),
                    index,
                    Durability::Normal,
                )
                .unwrap(),
            );
            Index::open(self.data.path()).unwrap()
        }

        fn pass(&self, idx: &mut Index) {
            let vault = Vault::open(self.vault.path()).unwrap();
            idx.reindex(&vault, SystemClock.now()).unwrap();
        }
    }

    fn query(text: &str) -> Query<'_> {
        Query {
            text,
            limit: 5,
            kinds: None,
            scope: Scope::Mine,
            rerank: false,
            include_rooms: false,
            today: SystemClock.today(),
        }
    }

    #[test]
    fn hits_batch_hydrates_in_one_query_capped_at_limit_max_rerank_top() {
        let t = TestIndex::new();
        for i in 0..80 {
            t.put(&format!("n{i:02}.md"), "cobalt glaze\n");
        }
        let mut idx = t.index();
        t.pass(&mut idx);
        let found = idx.search(&query("cobalt"), None).unwrap();
        assert_eq!(found.hits.len(), 5);
        let probes = idx.probes.borrow();
        assert_eq!(probes.hydration_queries, 1);
        assert_eq!(probes.hydrated_rows, RERANK_TOP);
    }

    /// Holds the model's score for `title` and `body` against `query`, as if it had been asked.
    fn hold_score(scores: &mut Scores, query: &str, title: &str, body: &str, score: f64) {
        scores.held.insert(
            (sha256(query), sha256(&passage(title, body))),
            (score, false),
        );
    }

    #[test]
    fn hydration_reads_only_notes_of_the_kinds_asked_for() {
        let t = TestIndex::new();
        for i in 0..45 {
            t.put(&format!("k{i:02}.md"), "cobalt cobalt cobalt\n");
        }
        for i in 0..3 {
            t.put(&format!("r{i}.md"), "---\nkind: rule\n---\ncobalt\n");
        }
        let mut idx = t.index();
        t.pass(&mut idx);
        let q = Query {
            kinds: Some(&[Kind::Rule]),
            ..query("cobalt")
        };
        let found = idx.search(&q, None).unwrap();
        assert_eq!(found.hits.len(), 3);
        let probes = idx.probes.borrow();
        assert_eq!(probes.hydration_queries, 1);
        assert_eq!(probes.hydrated_rows, 3);
    }

    #[test]
    fn an_overtaker_below_those_read_is_read_alone() {
        let t = TestIndex::new();
        t.put("old.md", "amber amber amber amber\n");
        for i in 0..40 {
            t.put(&format!("f{i:02}.md"), "amber amber\n");
        }
        t.put("new.md", "---\nsupersedes: old\n---\namber\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let found = idx.search(&query("amber"), None).unwrap();
        assert_eq!(found.hits[0].path, "new.md");
        let probes = idx.probes.borrow();
        assert_eq!(probes.hydration_queries, 2);
        assert_eq!(probes.hydrated_rows, RERANK_TOP + 1);
    }

    /// Holds a score for each of `paths`, as the model would give it for the question `text`.
    fn hold_all(idx: &Index, q: &Query<'_>, scores: &mut Scores, text: &str, held: &[(&str, f64)]) {
        let asked: Vec<(String, f64)> = held.iter().map(|(p, _)| (p.to_string(), 0.0)).collect();
        for (hit, (_, score)) in idx
            .hits_batch(config(q).items_table, &asked, q)
            .unwrap()
            .iter()
            .zip(held)
        {
            hold_score(scores, text, &hit.title, &hit.body, *score);
        }
    }

    #[test]
    fn judged_rerank_batches_pool_and_also_and_handles_model_fallback() {
        let t = TestIndex::new();
        for i in 0..40 {
            t.put(&format!("n{i:02}.md"), "orchard harvest\n");
        }
        t.put("extra1.md", "unrelated\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let q = Query {
            limit: 40,
            rerank: true,
            ..query("orchard")
        };
        let also = vec!["extra1.md".to_string(), "n35.md".to_string()];
        let mut held: Vec<(String, f64)> = (0..30).map(|i| (format!("n{i:02}.md"), -1.0)).collect();
        held[0].1 = 1.0;
        held.extend([("extra1.md".to_string(), 2.5), ("n35.md".to_string(), 2.0)]);
        let held: Vec<(&str, f64)> = held.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        let mut scores = Scores::default();
        hold_all(&idx, &q, &mut scores, "orchard", &held);
        *idx.probes.borrow_mut() = SearchProbes::default();
        let (found, judged, tail) = idx
            .judged("orchard", false, &q, None, &also, &mut scores)
            .unwrap();
        assert!(found.reranked);
        let paths: Vec<&str> = found.hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["extra1.md", "n35.md", "n00.md"]);
        assert_eq!(judged.len(), RERANK_TOP + 2);
        assert_eq!(idx.probes.borrow().hydration_queries, 1);
        assert!(tail.is_empty());

        // A model that would not load leaves the fused order, with the posts of one room below
        // the notes.
        let t = TestIndex::new();
        for i in 0..35 {
            t.put(
                &format!("rooms/noisy/p{i:02}.md"),
                "orchard orchard orchard\n",
            );
        }
        t.put("real.md", &format!("orchard {}\n", "crate ".repeat(30)));
        let mut idx = t.index();
        t.pass(&mut idx);
        let q = Query {
            rerank: true,
            include_rooms: true,
            ..query("orchard")
        };
        for also in [vec![], vec!["real.md".to_string()]] {
            let mut scores = Scores {
                force_empty: true,
                ..Scores::default()
            };
            let (found, judged, tail) = idx
                .judged("orchard", false, &q, None, &also, &mut scores)
                .unwrap();
            assert!(!found.reranked);
            assert!(judged.is_empty());
            assert!(found.hits[0].path.starts_with("rooms/noisy/"));
            assert_eq!(found.hits[1].path, "real.md");
            assert!(found.hits[1].score > 0.0);
            assert_eq!(found.hits.len(), RERANK_TOP);
            assert_eq!(tail.len(), 6);
            assert!(tail.keys().all(|p| p.starts_with("rooms/noisy/")));

            // The fallback is the unreranked search: the same hits, in the same order, the same
            // scores to the bit.
            let plain = idx
                .search(
                    &Query {
                        rerank: false,
                        limit: RERANK_TOP,
                        include_rooms: true,
                        ..query("orchard")
                    },
                    None,
                )
                .unwrap();
            let bits = |hits: &[Hit]| -> Vec<(String, u64)> {
                hits.iter()
                    .map(|h| (h.path.clone(), h.score.to_bits()))
                    .collect()
            };
            assert_eq!(bits(&found.hits), bits(&plain.hits));
        }
    }

    fn found(idx: &Index, scope: Scope) -> Vec<String> {
        let q = Query {
            scope,
            ..query("quince")
        };
        idx.search(&q, None)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.path)
            .collect()
    }

    fn link_a_to(t: &TestIndex, target: &str) {
        t.sql()
            .execute(
                "INSERT INTO links(source_id, target)
                 VALUES ((SELECT id FROM notes WHERE path = 'a.md'), ?1)",
                [target],
            )
            .unwrap();
    }

    #[test]
    fn search_cache_reuses_links_and_invalidates_on_mutations() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste\n");
        t.put("b.md", "orchard notes\n");
        t.put("c.md", "cellar shelves\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let loads = |idx: &Index| idx.probes.borrow().links_loads;
        for _ in 0..3 {
            assert_eq!(found(&idx, Scope::Mine), ["a.md"]);
        }
        assert_eq!(loads(&idx), 1);

        // A pass of this index.
        t.put("a.md", "quince paste [[b]]\n");
        t.pass(&mut idx);
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md"]);
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md"]);
        assert_eq!(loads(&idx), 2);

        // A write by another connection.
        link_a_to(&t, "c");
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md", "c.md"]);
        assert_eq!(loads(&idx), 3);

        // The folder shared is chosen in the store.
        crate::store::test_set_shared_folder(t.data.path(), Some(""));
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md", "c.md"]);
        assert_eq!(loads(&idx), 4);
        assert_eq!(found(&idx, Scope::SharedOnly), ["a.md", "b.md", "c.md"]);
        assert_eq!(loads(&idx), 5);
        assert_eq!(found(&idx, Scope::SharedOnly), ["a.md", "b.md", "c.md"]);
        assert_eq!(loads(&idx), 5);
    }

    /// A commit between reading the generation and reading the graph is held under the older
    /// generation, so the next search reads the graph again.
    #[test]
    fn the_generation_is_read_before_the_graph() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste\n");
        t.put("b.md", "orchard notes\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let second = t.sql();
        idx.probes.borrow_mut().between_generation_and_load = Some(Box::new(move || {
            second
                .execute(
                    "INSERT INTO links(source_id, target)
                     VALUES ((SELECT id FROM notes WHERE path = 'a.md'), 'b')",
                    [],
                )
                .unwrap();
        }));
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md"]);
        assert_eq!(idx.probes.borrow().links_loads, 1);
        assert_eq!(found(&idx, Scope::Mine), ["a.md", "b.md"]);
        assert_eq!(idx.probes.borrow().links_loads, 2);
    }

    fn overtaken_by(idx: &Index, today: Date) -> Vec<(String, Option<String>)> {
        let q = Query {
            today,
            ..query("quince")
        };
        let mut hits: Vec<_> = idx
            .search(&q, None)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| (h.path, h.overtaken_by))
            .collect();
        hits.sort();
        hits
    }

    /// Two notes naming each other mark neither until the later one's date has come; the
    /// declarations are read from the index once, whatever day the search is for.
    #[test]
    fn search_cache_reuses_declarations_and_skips_reload_across_dates() {
        let t = TestIndex::new();
        t.put(
            "a.md",
            "---\ndate: 2026-12-05\nsupersedes: b\n---\nquince alpha\n",
        );
        t.put(
            "b.md",
            "---\ndate: 2026-12-01\nsupersedes: a\n---\nquince beta\n",
        );
        t.put("c.md", "quince gamma\n");
        t.put("d.md", "quince delta\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let loads = |idx: &Index| idx.probes.borrow().declaration_loads;
        let day = |d| jiff::civil::date(2026, 12, d);
        let plain = vec![
            ("a.md".to_string(), None),
            ("b.md".to_string(), None),
            ("c.md".to_string(), None),
            ("d.md".to_string(), None),
        ];
        assert_eq!(overtaken_by(&idx, day(2)), plain);
        assert_eq!(overtaken_by(&idx, day(2)), plain);
        assert_eq!(loads(&idx), 1);

        let mut later = plain.clone();
        later[1].1 = Some("a.md".to_string());
        assert_eq!(overtaken_by(&idx, day(10)), later);
        assert_eq!(loads(&idx), 1);

        // A write by another connection.
        t.sql()
            .execute("UPDATE notes SET corrects = 'd.md' WHERE path = 'c.md'", [])
            .unwrap();
        let mut corrected = later.clone();
        corrected[3].1 = Some("c.md".to_string());
        assert_eq!(overtaken_by(&idx, day(10)), corrected);
        assert_eq!(loads(&idx), 2);
        assert_eq!(overtaken_by(&idx, day(2)), {
            let mut early = plain.clone();
            early[3].1 = Some("c.md".to_string());
            early
        });
        assert_eq!(loads(&idx), 2);
    }

    /// A commit between reading the generation and reading the declarations is held under the
    /// older generation, so the next search reads them again.
    #[test]
    fn the_generation_is_read_before_the_declarations() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste\n");
        t.put("b.md", "quince notes\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let second = t.sql();
        idx.probes.borrow_mut().between_generation_and_declarations = Some(Box::new(move || {
            second
                .execute("UPDATE notes SET corrects = 'b.md' WHERE path = 'a.md'", [])
                .unwrap();
        }));
        let today = jiff::civil::date(2026, 12, 10);
        let marked = vec![
            ("a.md".to_string(), None),
            ("b.md".to_string(), Some("a.md".to_string())),
        ];
        assert_eq!(overtaken_by(&idx, today), marked);
        assert_eq!(idx.probes.borrow().declaration_loads, 1);
        assert_eq!(overtaken_by(&idx, today), marked);
        assert_eq!(idx.probes.borrow().declaration_loads, 2);
    }

    /// A note a declaration names that is deleted after the notes were scanned does not break the
    /// load: the declarations are one snapshot, not three reads a commit can come between. The
    /// note is gone from the view, so nothing is marked on it.
    #[test]
    fn a_target_deleted_mid_load_is_read_from_the_same_snapshot() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste\n");
        t.put("b.md", "quince notes\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        t.sql()
            .execute("UPDATE notes SET corrects = 'b.md' WHERE path = 'a.md'", [])
            .unwrap();
        let second = t.sql();
        recent::test_between_declaration_reads(Box::new(move || {
            second
                .execute("DELETE FROM notes WHERE path = 'b.md'", [])
                .unwrap();
        }));
        let today = jiff::civil::date(2026, 12, 10);
        assert_eq!(
            overtaken_by(&idx, today),
            vec![("a.md".to_string(), None), ("b.md".to_string(), None)]
        );
    }

    /// A note's link to itself is no link: it would take a share of the note's weight as a seed.
    #[test]
    fn a_note_linking_to_itself_weighs_as_if_it_did_not() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste [[b]] [[a]]\n");
        t.put("b.md", "orchard notes\n");
        t.put("f.md", "quince paste [[g]]\n");
        t.put("g.md", "cellar shelves\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        let got = found(&idx, Scope::Mine);
        assert_eq!(&got[2..], ["b.md", "g.md"], "{got:?}");
    }

    /// A note that no link in the graph names, or leaves from, would score nothing and is not read
    /// into it.
    #[test]
    fn the_graph_holds_only_notes_a_link_names() {
        let t = TestIndex::new();
        t.put("a.md", "quince paste [[b]]\n");
        t.put("b.md", "orchard notes\n");
        t.put("c.md", "cellar shelves\n");
        let mut idx = t.index();
        t.pass(&mut idx);
        assert_eq!(idx.load_links("notes").unwrap().nodes(), 2);
        link_a_to(&t, "gone");
        assert_eq!(idx.load_links("notes").unwrap().nodes(), 2);
    }
}
