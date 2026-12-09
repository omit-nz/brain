//! Hybrid search: BM25 over the text, vectors when a model is loaded, and the link graph, fused
//! by weighted reciprocal rank; the cross-encoder reranks the top when asked. A shared-only search
//! reads every lane through `shared_notes`, so a private note never takes a place in the results.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Context;
use brain_note::{Disclosure, Kind, Place, is_post};
use jiff::civil::Date;
use ll_core::embed::EmbeddingProvider;
use ll_core::rerank::rerank;
use ll_core::scoring::{
    FtsConfig, FusionWeights, add_weighted_rrf, dot_product, fts_escape_or, try_fts_bm25_query,
};
use rusqlite::{OptionalExtension, params};

use crate::Index;
use crate::embed::RECIPE;
use crate::links::Links;
use crate::recent::{self, Named};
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
    /// The day the person last said it is still true.
    pub confirmed: Option<Date>,
    /// Its title or body changed since that day.
    pub changed_since_confirmed: bool,
    /// Open or done, as the record holds it, and the day that was set.
    pub status: Option<brain_note::Status>,
    pub status_at: Option<Date>,
    /// The hash of its title and body as the record holds them, read with `body`. A pass
    /// records a batch's words before it indexes their bodies, so between the two this can be of
    /// newer words than `body`.
    pub words_hash: [u8; 32],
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
        for r in rerank(text, &unscored, unscored.len()) {
            self.held.insert(keys[new[r.index]], (r.score, false));
            self.scored += 1;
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

const MINE: FtsConfig =
    FtsConfig::new("notes_fts", "notes_content", "notes", "id", "path", WEIGHTS);

const SHARED: FtsConfig = FtsConfig::new(
    "notes_fts",
    "notes_content",
    "shared_notes",
    "id",
    "path",
    WEIGHTS,
);

/// The tables a scope searches; a shared-only search reads its view alone.
pub(crate) fn config(scope: Scope) -> &'static FtsConfig {
    match scope {
        Scope::Mine => &MINE,
        Scope::SharedOnly => &SHARED,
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

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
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
        let (mut found, judged) = self.judged(&text, short, q, provider, &[], scores)?;
        // Asking for the latest: the topic is also asked on its own, since a question's framing
        // can leave every note under the floor, and the answer is ordered by date.
        if found.reranked
            && let Some(topic) = recent::latest(&text)
        {
            if let Some(topic) = topic {
                // The whole question may have found a note the topic alone ranks too low to
                // judge, as in a long note about many things, so those are judged on it too.
                let (about, _) = self.judged(&topic, short, q, provider, &judged, scores)?;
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
        if recent::latest(&text).is_none() && !recent::about_past(&text) {
            if found.reranked {
                self.newer_first(&mut found.hits, &text, config(q.scope))?;
            }
            self.place_proposed(&mut found.hits, q)?;
        }
        let shown = if found.hits.is_empty() {
            &mut found.near
        } else {
            found.near.clear();
            &mut found.hits
        };
        one_post_per_room(shown);
        self.mark_overtaken(shown, q)?;
        shown.truncate(q.limit);
        Ok(found)
    }

    /// Every hit for `text`, ranked, and judged by the cross-encoder when the query asks, with the
    /// paths it judged: the top of the ranking and each of `also`. A `short` search also keeps the
    /// judged notes `holding_all` of `text`.
    fn judged(
        &self,
        text: &str,
        short: bool,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        also: &[String],
        scores: &mut Scores,
    ) -> anyhow::Result<(Found, Vec<String>)> {
        let mut found = Found {
            hits: Vec::new(),
            near: Vec::new(),
            words: false,
            reranked: false,
        };
        let config = config(q.scope);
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
            let mut st = self.conn.prepare(&format!(
                "SELECT n.path, v.data FROM vectors v JOIN {items} n ON n.text_hash = v.text_hash
                 WHERE v.model = ?1 AND v.recipe = ?2"
            ))?;
            let mut scored: Vec<(String, f32)> = st
                .query_map(params![provider.config().model_id, RECIPE], |r| {
                    let data: Vec<u8> = r.get(1)?;
                    let v: Vec<f32> = data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                    Ok((r.get(0)?, dot_product(&qv, &v)))
                })?
                .collect::<Result<_, _>>()?;
            // Copies of a text tie here too, and go by path like every other tie.
            scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            scored.truncate(POOL);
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
            let links = self.links(items)?;
            let ranked = links.walk(&seeds);
            add_weighted_rrf(&mut fused, weights.ppr, ranked.into_iter());
        }

        let mut hits = Vec::new();
        for (path, score) in best(fused, POOL) {
            hits.extend(self.hit(items, path, score, q)?);
        }

        let mut judged = Vec::new();
        if q.rerank {
            let mut pool = hits[..hits.len().min(RERANK_TOP)].to_vec();
            for path in also {
                if !pool.iter().any(|h| h.path == *path) {
                    pool.extend(self.hit(items, path.clone(), 0.0, q)?);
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
            }
        }

        found.hits = hits;
        Ok((found, judged))
    }

    /// The paths in the scope's view holding the two rarest words of `text` that name something,
    /// or the one when it names one: none when even those are held by more than `GROUP_NOTES`
    /// notes and `GROUP_SHARE` of the view, so common words never make a subject. One word alone
    /// is not enough: a newer note sharing a client's name may be about another of their matters.
    /// A word is a run of letters and digits, as the index splits it, so "Acme's" counts as "acme".
    fn subject(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>> {
        self.subject_of(&self.held_words(text, config)?, config)
    }

    /// For each word of `text` some note in the scope's view holds, the paths holding it, the
    /// rarest first.
    pub(crate) fn held_words(
        &self,
        text: &str,
        config: &FtsConfig,
    ) -> anyhow::Result<Vec<HashSet<String>>> {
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
        Ok(held)
    }

    /// `subject` of the words `held_words` found.
    pub(crate) fn subject_of<H: Borrow<HashSet<String>>>(
        &self,
        held: &[H],
        config: &FtsConfig,
    ) -> anyhow::Result<HashSet<String>> {
        let rarest = match held {
            [] => None,
            [one] => Some(one.borrow().clone()),
            [first, second, ..] => Some(
                first
                    .borrow()
                    .intersection(second.borrow())
                    .cloned()
                    .collect(),
            ),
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
    /// stood above it, each of which is marked unless the person refused that pair. Posts and
    /// notes are kept apart: a post never moves a note, and the hits keep their judged order
    /// otherwise.
    fn newer_first(&self, hits: &mut [Hit], text: &str, config: &FtsConfig) -> anyhow::Result<()> {
        let subject = self.subject(text, config)?;
        let refused: HashSet<_> = self
            .supersedes_rows("refused", config.items_table)?
            .into_iter()
            .collect();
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
            // A pair the person said is not a replacement is never marked.
            let by = hits[places[newest]].path.clone();
            let earlier: Vec<bool> = (0..places.len())
                .map(|i| {
                    let at = hits[places[i]].path.clone();
                    said[i].is_some()
                        && said[i] < said[newest]
                        && !refused.contains(&(by.clone(), at.clone()))
                        && !refused.contains(&(at, by.clone()))
                })
                .collect();
            let Some(from) = (0..newest).find(|&i| earlier[i]) else {
                continue;
            };
            for i in from..newest {
                if earlier[i] {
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
    pub(crate) fn holding_all(&self, text: &str, config: &FtsConfig) -> anyhow::Result<HashSet<String>> {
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

    /// The note at `path` as a hit, when the scope's view holds it and the query takes its kind.
    fn hit(
        &self,
        items: &str,
        path: String,
        score: f64,
        q: &Query<'_>,
    ) -> anyhow::Result<Option<Hit>> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT n.note, n.title, n.kind, {}, c.body, n.place, k.first_seen,
                    k.changed, k.told_said, k.confirmed,
                    k.confirmed IS NOT NULL AND k.confirmed_hash IS NOT k.told_words,
                    k.status, k.status_at, k.told_words
             FROM {items} n JOIN known k ON k.id = n.id JOIN notes_content c ON c.id = n.id
             {}
             WHERE n.path = ?1",
            sharing::EFFECTIVE,
            sharing::join_vault()
        ))?;
        let row = st
            .query_row([&path], |r| {
                Ok((
                    crate::record_id(r, 0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    Columns {
                        confirmed: r.get(9)?,
                        changed_since: r.get(10)?,
                        status: r.get(11)?,
                        status_at: r.get(12)?,
                        words_hash: r.get(13)?,
                    },
                ))
            })
            .optional()?;
        // A path the view does not hold is not a hit; any other failure is an error.
        let Some((note, title, kind, disclosure, body, place, first_seen, changed, dates, told)) =
            row
        else {
            return Ok(None);
        };
        let kind = Kind::parse(&kind);
        if q.kinds.is_some_and(|ks| !ks.contains(&kind)) {
            return Ok(None);
        }
        Ok(Some(Hit {
            note,
            path,
            title,
            kind,
            disclosure: Disclosure::parse(&disclosure),
            place: Place::parse(&place),
            score,
            snippet: snippet(&body),
            body,
            changed: changed.as_deref().map(str::parse).transpose()?,
            first_seen: first_seen.parse()?,
            said: recent::said(dates.as_deref(), q.today),
            overtaken_by: None,
            older_than: None,
            confirmed: told.confirmed.as_deref().map(str::parse).transpose()?,
            changed_since_confirmed: told.changed_since,
            status: told.status.as_deref().and_then(brain_note::Status::parse),
            status_at: told.status_at.as_deref().map(str::parse).transpose()?,
            words_hash: told.words_hash,
            added: false,
        }))
    }

    /// Every note as far as a declaration can name it, `seen` when `view` holds it.
    pub(crate) fn named(&self, view: &str, today: jiff::civil::Date) -> anyhow::Result<Vec<Named>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT n.path, n.frontmatter_id, n.told_said, n.corrects, n.supersedes,
                    v.id IS NOT NULL, MIN(COALESCE(NULLIF(n.birth_ns, 0), n.mtime_ns), n.mtime_ns),
                    n.note
             FROM known n LEFT JOIN {view} v ON v.id = n.id"
        ))?;
        let notes = st.query_map([], |r| {
            Ok(Named {
                record: crate::record_id(r, 7)?,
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

    /// The `(newer, older)` paths of the supersedes rows in `state` whose notes `items` both
    /// holds, oldest row first.
    fn supersedes_rows(&self, state: &str, items: &str) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT a.path, b.path FROM store.supersessions s
             JOIN {items} a ON a.note = s.from_note JOIN {items} b ON b.note = s.to_note
             WHERE s.kind = 'supersedes' AND s.state = ?1 ORDER BY s.id"
        ))?;
        let rows = st.query_map([state], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Lists the newer note of each open proposal directly above the older hit, and marks the
    /// older `older_than`: brain guessed the newer replaces it, and only the person can say so.
    fn place_proposed(&self, hits: &mut Vec<Hit>, q: &Query<'_>) -> anyhow::Result<()> {
        let items = config(q.scope).items_table;
        let refused: HashSet<_> = self
            .supersedes_rows("refused", items)?
            .into_iter()
            .collect();
        // The latest proposal over each older note, unless the person refused it the other way.
        let proposed: HashMap<String, String> = self
            .supersedes_rows("proposed", items)?
            .into_iter()
            .filter(|(newer, older)| !refused.contains(&(older.clone(), newer.clone())))
            .map(|(newer, older)| (older, newer))
            .collect();
        let marks = proposed
            .iter()
            .map(|(older, newer)| (older.as_str(), newer.as_str()))
            .collect();
        self.raise(hits, q, &marks, |hit, by| hit.older_than = Some(by))
    }

    /// Marks each hit within the limit that another note corrects or supersedes, and lists that
    /// note directly above it.
    fn mark_overtaken(&self, hits: &mut Vec<Hit>, q: &Query<'_>) -> anyhow::Result<()> {
        let items = config(q.scope).items_table;
        let declares: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes
                           WHERE corrects IS NOT NULL OR supersedes IS NOT NULL)",
            [],
            |r| r.get(0),
        )?;
        let rows = self.links_told()?;
        if !declares && rows.is_empty() {
            return Ok(());
        }
        let notes = self.named(items, q.today)?;
        let marks = recent::overtakers(&notes, &rows);
        self.raise(hits, q, &marks, |hit, by| {
            hit.overtaken_by = Some(by);
            hit.older_than = None;
        })
    }

    /// For each hit within the limit that `marks` names a note over, marks it with `mark` and
    /// lists that note directly above it: from further down the search's own hits when it is one
    /// of them, or added when the hit it is placed over was itself judged.
    fn raise(
        &self,
        hits: &mut Vec<Hit>,
        q: &Query<'_>,
        marks: &HashMap<&str, &str>,
        mark: impl Fn(&mut Hit, String),
    ) -> anyhow::Result<()> {
        let items = config(q.scope).items_table;
        let mut raised = HashSet::new();
        let mut i = 0;
        while i < hits.len().min(q.limit) {
            let Some(&by) = marks.get(hits[i].path.as_str()) else {
                i += 1;
                continue;
            };
            mark(&mut hits[i], by.to_string());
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
                    .hit(items, by.to_string(), hits[i].score, q)?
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

    /// Links between notes in `items`, both ways, with targets resolved by lowercased file stem
    /// as wikilinks are. A note outside `items` is not in the graph, so it cannot be reached.
    fn links(&self, items: &str) -> anyhow::Result<Links> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT path FROM {items} ORDER BY path"))?;
        let paths: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let at: HashMap<&str, usize> = paths.iter().map(String::as_str).zip(0..).collect();
        let by_stem: HashMap<String, usize> = paths.iter().map(|p| stem(p)).zip(0..).collect();
        let mut st = self.conn.prepare(&format!(
            "SELECT n.path, l.target FROM links l JOIN {items} n ON n.id = l.source_id"
        ))?;
        let mut joins = Vec::new();
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (source, target) = row?;
            let (Some(&source), Some(&target)) = (at.get(source.as_str()), by_stem.get(&target))
            else {
                continue;
            };
            if target != source {
                joins.push((source, target));
            }
        }
        drop(at);
        let mut links = Links::new(paths);
        for (source, target) in joins {
            links.join(source, target);
        }
        Ok(links)
    }
}

/// What the record was told of a hit, as its columns hold it.
struct Columns {
    confirmed: Option<String>,
    changed_since: bool,
    status: Option<String>,
    status_at: Option<String>,
    words_hash: [u8; 32],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_the_rankings_score_the_same_go_by_path() {
        let fused: HashMap<String, f64> = (0..40).map(|i| (format!("n{i:02}.md"), 0.5)).collect();
        let kept: Vec<String> = best(fused, 3).into_iter().map(|(p, _)| p).collect();
        assert_eq!(kept, ["n00.md", "n01.md", "n02.md"]);
    }
}
