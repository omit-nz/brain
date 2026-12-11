//! A frozen copy of the search pipeline as it stood before the performance work, and a seeded
//! vault it is held against. `Index::search` must give what this reference gives: the same hits in
//! the same order with the same scores, marks and snippets. The reference reads the index through
//! a connection of its own, so it shares no code with the crate it checks.
//!
//! Rerank, "latest" and "newer first" need the cross-encoder, so every query here is unreranked.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use brain_index::{HashEmbedder, Hit, Index, Query, Scope, is_gap};
use brain_note::sharing::Sharing;
use brain_note::{Disclosure, Kind, Place};
use jiff::civil::Date;
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use ll_core::scoring::{
    FtsConfig, FusionWeights, add_weighted_rrf, dot_product, try_fts_bm25_query,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

use super::Fixture;

const POOL: usize = 200;
const SEEDS: usize = 5;
const SNIPPET_CHARS: usize = 200;
const WEIGHTS: &str = "10.0, 5.0, 1.0";
const DAMPING: f32 = 0.85;
const REACHED: f64 = 1e-6;
const THIS_VAULT: &str = "(SELECT value FROM main.meta WHERE key = 'vault')";
const EFFECTIVE: &str =
    "effective_disclosure(n.path, n.disclosure, v.shared_folder, v.save_folder)";

const fn over(items: &'static str) -> FtsConfig {
    FtsConfig::new("notes_fts", "notes_content", items, "id", "path", WEIGHTS)
}

const MINE: FtsConfig = over("(SELECT * FROM notes WHERE path NOT LIKE 'rooms/%')");
const MINE_AND_ROOMS: FtsConfig = over("notes");
const SHARED: FtsConfig = over("(SELECT * FROM shared_notes WHERE path NOT LIKE 'rooms/%')");
const SHARED_AND_ROOMS: FtsConfig = over("shared_notes");

fn ref_config(q: &Query<'_>) -> &'static FtsConfig {
    match (q.scope, q.include_rooms) {
        (Scope::Mine, false) => &MINE,
        (Scope::Mine, true) => &MINE_AND_ROOMS,
        (Scope::SharedOnly, false) => &SHARED,
        (Scope::SharedOnly, true) => &SHARED_AND_ROOMS,
    }
}

/// What the reference reads the index through: the index file with the store attached, and the
/// views and the function the index makes for itself (`lib.rs` `known`, `sharing.rs`
/// `shared_notes`).
fn ref_conn(f: &Fixture) -> Connection {
    let conn = Connection::open(f.db()).unwrap();
    conn.execute(
        "ATTACH DATABASE ?1 AS store",
        [f.store_db().to_string_lossy()],
    )
    .unwrap();
    conn.execute_batch(
        "CREATE TEMP VIEW known AS
         SELECT n.*, COALESCE(s.owner, n.owner) AS told_owner, s.review AS told_review,
                s.confirmed,
                s.confirmed_hash, s.kept, s.status, s.status_at, s.first_seen, s.changed,
                s.changed_file_ns, s.said AS told_said, s.birth_ns
         FROM main.notes n JOIN store.notes s ON s.id = n.note",
    )
    .unwrap();
    conn.create_scalar_function(
        "effective_disclosure",
        4,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let path: String = ctx.get(0)?;
            let own: String = ctx.get(1)?;
            let chosen = Sharing {
                shared: ctx.get::<Option<String>>(2)?.map(PathBuf::from),
                save: ctx.get::<Option<String>>(3)?.unwrap_or_default().into(),
            };
            Ok(chosen
                .effective(Path::new(&path), Disclosure::parse(&own))
                .as_str())
        },
    )
    .unwrap();
    conn.execute_batch(&format!(
        "CREATE TEMP VIEW shared_notes AS
         SELECT n.* FROM main.notes n JOIN store.vaults v ON v.id = {THIS_VAULT}
         WHERE {EFFECTIVE} = 'shared'"
    ))
    .unwrap();
    conn
}

/// The word lane: `POOL` rows, every match read when the cut falls in a tie, ties by path.
fn ref_bm25(conn: &Connection, text: &str, config: &FtsConfig) -> Vec<(i64, String, f64)> {
    let mut bm25 = try_fts_bm25_query(conn, text, POOL + 1, config).unwrap();
    if bm25.len() > POOL && bm25[POOL - 1].2 == bm25[POOL].2 {
        bm25 = try_fts_bm25_query(conn, text, i64::MAX as usize, config).unwrap();
    }
    bm25.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.cmp(&b.1)));
    bm25.truncate(POOL);
    bm25
}

/// The vector lane: every vector of the model, decoded and dotted with the query's, best `POOL`.
fn ref_vec(conn: &Connection, items: &str, qv: &[f32], model_id: &str) -> Vec<(String, f32)> {
    let mut st = conn
        .prepare(&format!(
            "SELECT n.path, v.data FROM vectors v JOIN {items} n ON n.text_hash = v.text_hash
             WHERE v.model = ?1 AND v.recipe = 1"
        ))
        .unwrap();
    let mut scored: Vec<(String, f32)> = st
        .query_map([model_id], |r| {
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

fn ref_best(fused: HashMap<String, f64>, n: usize) -> Vec<(String, f64)> {
    let mut best: Vec<(String, f64)> = fused.into_iter().collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    best.truncate(n);
    best
}

fn ref_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// `links.rs`: which notes link which, in either direction.
struct RefLinks {
    paths: Vec<String>,
    to: Vec<Vec<u32>>,
}

impl RefLinks {
    fn new(paths: Vec<String>) -> Self {
        let to = vec![Vec::new(); paths.len()];
        RefLinks { paths, to }
    }

    fn join(&mut self, a: usize, b: usize) {
        self.to[a].push(b as u32);
        self.to[b].push(a as u32);
    }

    fn walk(&self, seeds: &[String]) -> Vec<&str> {
        let from = self.places(seeds);
        let mut scores = self.scores(&from);
        for &i in &from {
            scores[i] = 0.0;
        }
        let mut reached: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] > REACHED).collect();
        reached.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        reached.truncate(ll_core::TOP_K);
        reached
            .into_iter()
            .map(|i| self.paths[i].as_str())
            .collect()
    }

    fn places(&self, seeds: &[String]) -> Vec<usize> {
        let wanted: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        (0..self.paths.len())
            .filter(|&i| wanted.contains(self.paths[i].as_str()))
            .collect()
    }

    fn scores(&self, seeds: &[usize]) -> Vec<f64> {
        let mut from: Vec<(usize, f64)> = seeds
            .iter()
            .filter(|&&i| !self.to[i].is_empty())
            .map(|&i| (i, 1.0 / (self.to[i].len() as f64 + 1.0)))
            .collect();
        let total: f64 = from.iter().map(|(_, w)| w).sum();
        for (_, w) in &mut from {
            *w /= total;
        }

        let d = f64::from(DAMPING);
        let mut scores = vec![0.0; self.paths.len()];
        let mut next = scores.clone();
        for &(i, w) in &from {
            scores[i] = w;
        }
        for _ in 0..ll_core::PAGERANK_ITERS {
            next.fill(0.0);
            for &(i, w) in &from {
                next[i] += (1.0 - d) * w;
            }
            for (to, &score) in self.to.iter().zip(&scores) {
                if score > 0.0 {
                    let share = d * score / to.len() as f64;
                    for &n in to {
                        next[n as usize] += share;
                    }
                }
            }
            std::mem::swap(&mut scores, &mut next);
        }
        scores
    }
}

/// `search.rs` `links`: the notes of `items` and the links between them, targets by file stem.
fn ref_links(conn: &Connection, items: &str) -> RefLinks {
    let mut st = conn
        .prepare(&format!("SELECT path FROM {items} ORDER BY path"))
        .unwrap();
    let paths: Vec<String> = st
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let at: HashMap<&str, usize> = paths.iter().map(String::as_str).zip(0..).collect();
    let by_stem: HashMap<String, usize> = paths.iter().map(|p| ref_stem(p)).zip(0..).collect();
    let mut st = conn
        .prepare(&format!(
            "SELECT n.path, l.target FROM links l JOIN {items} n ON n.id = l.source_id"
        ))
        .unwrap();
    let mut joins = Vec::new();
    for row in st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
    {
        let (source, target) = row.unwrap();
        let (Some(&source), Some(&target)) = (at.get(source.as_str()), by_stem.get(&target)) else {
            continue;
        };
        if target != source {
            joins.push((source, target));
        }
    }
    drop(at);
    let mut links = RefLinks::new(paths);
    for (source, target) in joins {
        links.join(source, target);
    }
    links
}

#[derive(Debug, Clone)]
struct RefHit {
    note: uuid::Uuid,
    path: String,
    title: String,
    kind: Kind,
    disclosure: Disclosure,
    place: Place,
    score: f64,
    snippet: String,
    body: String,
    changed: Option<Date>,
    first_seen: Date,
    said: Option<Date>,
    overtaken_by: Option<String>,
    older_than: Option<String>,
    added: bool,
}

fn ref_snippet(body: &str) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(SNIPPET_CHARS) {
        Some((i, _)) => format!("{}...", &flat[..i]),
        None => flat,
    }
}

/// The first of a note's candidate dates that has come.
fn ref_said(candidates: Option<&str>, today: Date) -> Option<Date> {
    candidates?
        .split(' ')
        .filter_map(|d| d.parse().ok())
        .find(|d| *d <= today)
}

/// The note at `path` as a hit, when the view holds it and the query takes its kind.
fn ref_hit(
    conn: &Connection,
    items: &str,
    path: String,
    score: f64,
    q: &Query<'_>,
) -> Option<RefHit> {
    let mut st = conn
        .prepare(&format!(
            "SELECT n.note, n.title, n.kind, {EFFECTIVE}, c.body, n.place, k.first_seen,
                    k.changed, k.told_said
             FROM {items} n JOIN known k ON k.id = n.id JOIN notes_content c ON c.id = n.id
             LEFT JOIN store.vaults v ON v.id = {THIS_VAULT}
             WHERE n.path = ?1"
        ))
        .unwrap();
    let row = st
        .query_row([&path], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })
        .optional()
        .unwrap();
    let (note, title, kind, disclosure, body, place, first_seen, changed, dates) = row?;
    let kind = Kind::parse(&kind);
    if q.kinds.is_some_and(|ks| !ks.contains(&kind)) {
        return None;
    }
    Some(RefHit {
        note: note.parse().unwrap(),
        path,
        title,
        kind,
        disclosure: Disclosure::parse(&disclosure),
        place: Place::parse(&place),
        score,
        snippet: ref_snippet(&body),
        body,
        changed: changed.as_deref().map(|d| d.parse().unwrap()),
        first_seen: first_seen.parse().unwrap(),
        said: ref_said(dates.as_deref(), q.today),
        overtaken_by: None,
        older_than: None,
        added: false,
    })
}

/// A room's posts after its best one go below every other hit, in order.
fn ref_one_post_per_room(hits: &mut Vec<RefHit>) {
    let mut rooms = HashSet::new();
    let (first, rest): (Vec<RefHit>, Vec<RefHit>) =
        std::mem::take(hits).into_iter().partition(|h| {
            let room = h
                .path
                .strip_prefix("rooms/")
                .and_then(|p| p.split_once('/'));
            room.is_none_or(|(room, _)| rooms.insert(room.to_owned()))
        });
    *hits = first;
    hits.extend(rest);
}

/// `recent.rs` `Named`: one note as far as a declaration can name it.
struct RefNamed {
    path: String,
    id: Option<String>,
    said: Option<Date>,
    corrects: Option<String>,
    supersedes: Option<String>,
    seen: bool,
    file_ns: i64,
}

impl RefNamed {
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

fn ref_only(found: &[usize]) -> Option<usize> {
    match found {
        [one] => Some(*one),
        _ => None,
    }
}

fn ref_overtakers(notes: &[RefNamed]) -> HashMap<&str, &str> {
    let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
    let mut files: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        for name in [Some(&n.path), n.id.as_ref()].into_iter().flatten() {
            exact.entry(name.to_lowercase()).or_default().push(i);
        }
        let path = Path::new(&n.path);
        for name in [path.file_name(), path.file_stem()].into_iter().flatten() {
            let name = name.to_string_lossy().to_lowercase();
            files.entry(name).or_default().push(i);
        }
    }
    let id_or_path = |name: &str| ref_only(exact.get(&name.to_lowercase())?);
    let named = |name: &str| {
        let key = name.to_lowercase();
        ref_only(exact.get(&key).or_else(|| files.get(&key))?)
    };
    let superseded = |written: &str| {
        named(written.trim()).or_else(|| {
            let link = written.trim().strip_prefix('[')?.strip_suffix(']')?;
            let link = link
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
                .unwrap_or(link);
            named(link.split(['|', '#']).next()?.trim())
        })
    };
    let mut declared: HashSet<(usize, usize)> = HashSet::new();
    for (over, n) in notes.iter().enumerate() {
        if let Some(target) = n.corrects.as_deref().and_then(id_or_path) {
            declared.insert((over, target));
        }
        for target in n
            .supersedes
            .iter()
            .flat_map(|s| s.lines())
            .filter_map(superseded)
        {
            let earlier = matches!((n.said, notes[target].said), (Some(a), Some(b)) if a < b);
            if !earlier {
                declared.insert((over, target));
            }
        }
    }
    let mut marks: HashMap<usize, usize> = HashMap::new();
    for &(over, target) in &declared {
        let mutual = declared.contains(&(target, over));
        if mutual || !(notes[over].seen && notes[target].seen) {
            continue;
        }
        let rank = |i: usize| (notes[i].said, notes[i].written(), &notes[i].path);
        let held = marks.entry(target).or_insert(over);
        if rank(over) > rank(*held) {
            *held = over;
        }
    }
    marks
        .into_iter()
        .map(|(target, over)| (notes[target].path.as_str(), notes[over].path.as_str()))
        .collect()
}

/// Every note as far as a declaration can name it, `seen` when `items` holds it.
fn ref_named(conn: &Connection, items: &str, today: Date) -> Vec<RefNamed> {
    let mut st = conn
        .prepare(&format!(
            "SELECT n.path, n.frontmatter_id, n.told_said, n.corrects, n.supersedes,
                    v.id IS NOT NULL, MIN(COALESCE(NULLIF(n.birth_ns, 0), n.mtime_ns), n.mtime_ns)
             FROM known n LEFT JOIN {items} v ON v.id = n.id"
        ))
        .unwrap();
    st.query_map([], |r| {
        Ok(RefNamed {
            path: r.get(0)?,
            id: r.get(1)?,
            said: ref_said(r.get::<_, Option<String>>(2)?.as_deref(), today),
            corrects: r.get(3)?,
            supersedes: r.get(4)?,
            seen: r.get(5)?,
            file_ns: r.get(6)?,
        })
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn ref_mark_overtaken(conn: &Connection, hits: &mut Vec<RefHit>, q: &Query<'_>) {
    let items = ref_config(q).items_table;
    let declares: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM notes
                           WHERE corrects IS NOT NULL OR supersedes IS NOT NULL)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if !declares {
        return;
    }
    let notes = ref_named(conn, items, q.today);
    let marks = ref_overtakers(&notes);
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
        let settled = listed.map_or(hits[i].added, |at| at < i);
        if settled || !raised.insert(by) {
            i += 1;
            continue;
        }
        let over = match listed {
            Some(at) => Some(hits.remove(at)),
            None => ref_hit(conn, items, by.to_string(), hits[i].score, q)
                .map(|h| RefHit { added: true, ..h }),
        };
        match over {
            Some(over) => hits.insert(i, over),
            None => i += 1,
        }
    }
}

struct RefFound {
    hits: Vec<RefHit>,
    words: bool,
}

/// Everything `Index::search` did before the performance work, for an unreranked query.
fn ref_search(
    conn: &Connection,
    q: &Query<'_>,
    provider: Option<&dyn EmbeddingProvider>,
) -> RefFound {
    let words = q.text.split(|c: char| c.is_whitespace() || c == '\0');
    let text = words
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return RefFound {
            hits: Vec::new(),
            words: false,
        };
    }
    let config = ref_config(q);
    let items = config.items_table;
    let weights = FusionWeights::default();
    let mut fused = HashMap::new();

    let bm25 = ref_bm25(conn, &text, config);
    let words = !bm25.is_empty();
    add_weighted_rrf(
        &mut fused,
        weights.bm25,
        bm25.iter().map(|(_, p, _)| p.as_str()),
    );

    if let Some(provider) = provider {
        let qv = provider.embed_query(&text).unwrap();
        let scored = ref_vec(conn, items, &qv, &provider.config().model_id);
        add_weighted_rrf(
            &mut fused,
            weights.vec,
            scored.iter().map(|(p, _)| p.as_str()),
        );
    }

    let seeds: Vec<String> = ref_best(fused.clone(), SEEDS)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    if !seeds.is_empty() {
        let links = ref_links(conn, items);
        let ranked = links.walk(&seeds);
        add_weighted_rrf(&mut fused, weights.ppr, ranked.into_iter());
    }

    let mut hits = Vec::new();
    for (path, score) in ref_best(fused, POOL) {
        hits.extend(ref_hit(conn, items, path, score, q));
    }
    ref_one_post_per_room(&mut hits);
    ref_mark_overtaken(conn, &mut hits, q);
    hits.truncate(q.limit);
    RefFound { hits, words }
}

/// A small deterministic generator, so the vault is the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self, m: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % m
    }
}

const FOLDERS: [&str; 5] = ["pub", "team", "solo", "0-inbox", "work"];
const VOCAB: [&str; 24] = [
    "quince", "plan", "kiln", "glaze", "roadmap", "what", "is", "the", "orchard", "ledger",
    "invoice", "harvest", "weekly", "rota", "bond", "cleaning", "market", "vent", "water",
    "season", "boiler", "audit", "supplier", "yield",
];

/// The id of the `n`th declaring note: a v7 one, later for a greater `n`.
fn id(n: usize) -> String {
    format!("0195f2{:02x}-0000-7000-8000-{:012x}", n, n)
}

const NOTES: usize = 350;

/// 350 notes: five folders, all three kinds, shared and private, a room of 35 posts and another
/// of five, chains and cycles of links, notes sharing a stem, declarations of every shape, and
/// 205 notes of one text whose vectors tie.
fn seed(f: &Fixture) {
    let count = std::cell::Cell::new(0);
    let put = |rel: &str, text: &str| {
        f.put(rel, text);
        count.set(count.get() + 1);
    };
    for i in 0..205 {
        let folder = ["pub", "team", "solo"][i % 3];
        let visibility = if folder == "solo" {
            "visibility: private\n"
        } else {
            ""
        };
        put(
            &format!("{folder}/tied/t{i:03}.md"),
            &format!("---\ntitle: Tied\n{visibility}---\ntiedword same body\n"),
        );
    }
    for i in 0..35 {
        put(
            &format!(
                "rooms/kiln/202612{:02}T{:02}0000Z-glaze.md",
                1 + i / 24,
                i % 24
            ),
            &format!("kiln glaze firing schedule post {i}\n"),
        );
    }
    for i in 0..5 {
        put(
            &format!("rooms/bench/20261203T0{i}0000Z-glaze.md"),
            &format!("bench note on kiln glaze number {i}\n"),
        );
    }
    put(
        "pub/kiln-record.md",
        "kiln glaze record: the one note that records the firing,\n\n\
         with a body long enough that its snippet is cut at the limit and the\n\
         line breaks and   runs of spaces flatten, cone ten in reduction, the\n\
         shelf of test tiles on the left and the slow cool overnight to follow\n",
    );
    // A chain of four hops, one of its notes the only one holding the word.
    put("pub/chain/c1.md", "zephyr starts here, see [[c2]]\n");
    put("pub/chain/c2.md", "second step to [[c3]]\n");
    put("pub/chain/c3.md", "third step to [[c4]]\n");
    put("pub/chain/c4.md", "fourth step to [[c5|the end]]\n");
    put("pub/chain/c5.md", "the end of the chain\n");
    put("team/chain/d1.md", "zephyr again, see [[d2#top]]\n");
    put("team/chain/d2.md", "[[d3]]\n");
    put("team/chain/d3.md", "no further\n");
    put("solo/chain/d4.md", "[[d1]] from a private note\n");
    put("work/chain/d5.md", "[[c1]] from another folder\n");
    // A cycle of four, and two notes that link each other.
    put("pub/cycle/y1.md", "ouroboros begins, [[y2]]\n");
    put("pub/cycle/y2.md", "[[y3]]\n");
    put("pub/cycle/y3.md", "[[y4]]\n");
    put("pub/cycle/y4.md", "[[y1]]\n");
    put("pub/bi/ba.md", "bidirect one, [[bb]]\n");
    put("pub/bi/bb.md", "back to [[ba]]\n");
    // Three notes with one stem, and a note linking it.
    put("pub/dup.md", "first of the same name, [[hub]]\n");
    put("team/dup.md", "second of the same name\n");
    put(
        "solo/Dup.md",
        "---\nvisibility: private\n---\nthird of the same name\n",
    );
    put("pub/hub.md", "dupword hub, see [[dup]] and [[DUP]]\n");
    // Declarations: a chain of supersedes, a correction, a stem two notes share, a pair naming
    // each other, a date not come, an earlier date, a link, and a Greek path.
    let (v1, v2, v3, old) = (id(1), id(2), id(3), id(4));
    put(
        "pub/plan/roadmap-v1.md",
        &format!("---\nid: {v1}\ndate: 2026-10-01\n---\nroadmap first draft quince\n"),
    );
    put(
        "pub/plan/roadmap-v2.md",
        &format!(
            "---\nid: {v2}\ndate: 2026-10-15\nsupersedes: roadmap-v1\n---\nroadmap second draft\n"
        ),
    );
    put(
        "pub/plan/roadmap-v3.md",
        &format!(
            "---\nid: {v3}\ndate: 2026-11-01\nsupersedes: roadmap-v2.md\n---\nroadmap third draft\n"
        ),
    );
    put(
        "pub/plan/old-plan.md",
        &format!("---\nid: {old}\ndate: 2026-09-01\n---\noldplan to be corrected\n"),
    );
    put(
        "team/correction.md",
        &format!(
            "---\nid: {}\ndate: 2026-11-02\ncorrects: {old}\n---\ndone already\n",
            id(5)
        ),
    );
    // A correction of a correction: each of the two is listed only because it overtakes.
    put(
        "pub/correction-again.md",
        &format!(
            "---\ndate: 2026-11-05\ncorrects: {}\n---\nreplaced again\n",
            id(5)
        ),
    );
    put(
        "pub/amb.md",
        "---\nsupersedes: dup\n---\nambiguous: two notes answer to dup\n",
    );
    put(
        "team/by-path.md",
        "---\ndate: 2026-11-03\nsupersedes: team/dup.md\n---\nnames its target by path\n",
    );
    put(
        "pub/m1.md",
        "---\nsupersedes: m2\n---\nroadmap mutual one\n",
    );
    put(
        "pub/m2.md",
        "---\nsupersedes: m1\n---\nroadmap mutual two\n",
    );
    // A ring of three, each naming the next.
    for (i, next) in [(1, 2), (2, 3), (3, 1)] {
        put(
            &format!("pub/ring/r{i}.md"),
            &format!("---\nsupersedes: r{next}\n---\nroadmap ring {i}\n"),
        );
    }
    put(
        "pub/future.md",
        "---\ndate: 2027-03-01\nsupersedes: roadmap-v3\n---\nnot come yet\n",
    );
    put(
        "pub/earlier.md",
        "---\ndate: 2026-01-01\nsupersedes: roadmap-v3\n---\nolder than what it names\n",
    );
    put(
        "pub/linked.md",
        "---\ndate: 2026-11-10\nsupersedes: \"[[roadmap-v1|the first]]\"\n---\nnames by link\n",
    );
    put(
        "greek/\u{39f}\u{394}\u{39f}\u{3a3}.md",
        &format!(
            "---\nid: {}\ndate: 2026-10-20\n---\n\u{3bf}\u{3b4}\u{3bf}\u{3c2} the road\n",
            id(6)
        ),
    );
    put(
        "greek/newer.md",
        "---\ndate: 2026-11-10\nsupersedes: greek/\u{39f}\u{394}\u{39f}\u{3a3}.md\n---\nsays something else\n",
    );
    put(
        "greek/\u{3a3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}.md",
        "\u{3c3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2} and the stone\n",
    );
    // The rest: notes of words from a small vocabulary, some linked, of all three kinds.
    let mut rng = Rng(7);
    let rest = NOTES - count.get();
    assert!(rest > 40, "the fixed notes leave {rest} for the rest");
    for i in 0..rest {
        let folder = FOLDERS[i % FOLDERS.len()];
        let kind = match i {
            i if i % 7 == 0 => "kind: rule\n",
            i if i % 11 == 0 => "kind: history\n",
            _ => "",
        };
        let visibility = if folder == "solo" || folder == "work" {
            "visibility: private\n"
        } else {
            ""
        };
        let mut body: Vec<String> = (0..6 + rng.next(10))
            .map(|_| VOCAB[rng.next(VOCAB.len())].to_string())
            .collect();
        if rng.next(10) < 4 {
            body.push(format!("[[f{:03}]]", rng.next(rest)));
        }
        put(
            &format!("{folder}/f{i:03}.md"),
            &format!("---\n{kind}{visibility}---\n{}\n", body.join(" ")),
        );
    }
    assert_eq!(count.get(), NOTES);
}

struct Case {
    text: &'static str,
    scope: Scope,
    rooms: bool,
    kinds: Option<&'static [Kind]>,
    hybrid: bool,
    limit: usize,
}

const RULES: &[Kind] = &[Kind::Rule];
const TODAY: Date = jiff::civil::date(2026, 11, 28);

const fn case(
    text: &'static str,
    scope: Scope,
    rooms: bool,
    kinds: Option<&'static [Kind]>,
    hybrid: bool,
    limit: usize,
) -> Case {
    Case {
        text,
        scope,
        rooms,
        kinds,
        hybrid,
        limit,
    }
}

const CASES: [Case; 12] = [
    // Words and the graph: a four-hop chain from the one note holding the word.
    case("zephyr", Scope::Mine, false, None, false, 10),
    // A cut in the middle of 205 tied notes, in words and in vectors.
    case("tiedword", Scope::Mine, false, None, false, 60),
    case("tiedword", Scope::SharedOnly, true, None, true, 60),
    // Posts of one room above the note that records the thing.
    case("kiln glaze", Scope::Mine, true, None, false, 50),
    case("kiln glaze", Scope::Mine, false, None, true, 20),
    case("quince", Scope::Mine, false, Some(RULES), false, 25),
    case("dupword", Scope::Mine, false, None, false, 10),
    // Declarations, and the loose OR of two words no one note holds.
    case("roadmap oldplan", Scope::Mine, true, None, true, 30),
    case("roadmap oldplan", Scope::SharedOnly, false, None, false, 30),
    case(
        "\u{3bf}\u{3b4}\u{3bf}\u{3c2}",
        Scope::Mine,
        true,
        None,
        false,
        10,
    ),
    case(
        "what is the roadmap plan",
        Scope::SharedOnly,
        true,
        None,
        true,
        30,
    ),
    // Nothing matches.
    case("qqqzzz", Scope::Mine, false, None, false, 10),
];

fn assert_same(label: &str, hits: &[Hit], want: &[RefHit]) {
    assert_eq!(hits.len(), want.len(), "{label}: how many hits");
    for (at, (h, w)) in hits.iter().zip(want).enumerate() {
        let at = format!("{label} #{at} {}", w.path);
        assert_eq!(h.path, w.path, "{at}: path");
        assert_eq!(h.note, w.note, "{at}: note");
        assert_eq!(h.title, w.title, "{at}: title");
        assert_eq!(h.kind, w.kind, "{at}: kind");
        assert_eq!(h.disclosure, w.disclosure, "{at}: disclosure");
        assert_eq!(h.place, w.place, "{at}: place");
        assert_eq!(h.snippet, w.snippet, "{at}: snippet");
        assert_eq!(h.body, w.body, "{at}: body");
        assert_eq!(h.changed, w.changed, "{at}: changed");
        assert_eq!(h.first_seen, w.first_seen, "{at}: first_seen");
        assert_eq!(h.said, w.said, "{at}: said");
        assert_eq!(h.overtaken_by, w.overtaken_by, "{at}: overtaken_by");
        assert_eq!(h.older_than, w.older_than, "{at}: older_than");
        assert_eq!(h.added, w.added, "{at}: added");
        assert_eq!(
            h.score.to_bits(),
            w.score.to_bits(),
            "{at}: score {} against {}",
            h.score,
            w.score
        );
    }
}

/// What the queries of a run found, so the test can say they reached what they were written for.
#[derive(Default)]
struct Reached {
    overtaken: usize,
    added: usize,
    posts: usize,
    shared_only: usize,
    mine: usize,
    empty: usize,
}

/// Runs every case on `idx` and holds each answer to the reference's.
fn hold_to_reference(f: &Fixture, idx: &Index, phase: &str) -> Reached {
    let provider = HashEmbedder::new(384);
    let conn = ref_conn(f);
    let mut reached = Reached::default();
    for c in &CASES {
        let q = Query {
            text: c.text,
            limit: c.limit,
            kinds: c.kinds,
            scope: c.scope,
            rerank: false,
            include_rooms: c.rooms,
            today: TODAY,
        };
        let provider = c.hybrid.then_some(&provider as &dyn EmbeddingProvider);
        let found = idx.search(&q, provider).unwrap();
        let want = ref_search(&conn, &q, provider);
        let label = format!(
            "{phase}: {:?} {:?} rooms {} hybrid {}",
            c.text, c.scope, c.rooms, c.hybrid
        );
        assert_same(&label, &found.hits, &want.hits);
        assert_eq!(found.words, want.words, "{label}: words");
        assert_eq!(is_gap(&found), !want.words, "{label}: gap");
        reached.overtaken += found
            .hits
            .iter()
            .filter(|h| h.overtaken_by.is_some())
            .count();
        reached.added += found.hits.iter().filter(|h| h.added).count();
        reached.posts += found
            .hits
            .iter()
            .filter(|h| h.path.starts_with("rooms/"))
            .count();
        match c.scope {
            Scope::Mine => reached.mine += found.hits.len(),
            Scope::SharedOnly => reached.shared_only += found.hits.len(),
        }
        reached.empty += usize::from(found.hits.is_empty());
    }
    reached
}

#[test]
fn search_pipeline_matches_reference_scoring_on_seeded_corpus() {
    let f = Fixture::new();
    seed(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), NOTES);
    f.share(Some("pub"));
    let provider = HashEmbedder::new(384);
    idx.embed_pending(&provider, 64, crate::today()).unwrap();
    assert_eq!(idx.stats().unwrap().pending, 0);

    // The queries reach what they were written for, so a green run says something.
    let cold = f.index();
    let reached = hold_to_reference(&f, &cold, "cold");
    assert!(reached.overtaken >= 3, "{} overtaken", reached.overtaken);
    assert!(reached.added >= 2, "{} added", reached.added);
    assert!(reached.posts >= 6, "{} posts", reached.posts);
    assert!(reached.shared_only > 0 && reached.shared_only < reached.mine);
    assert_eq!(
        reached.empty, 1,
        "only the question of nothing finds nothing"
    );

    // The same index asked again.
    hold_to_reference(&f, &cold, "warm");

    // A pass that changes the notes: a chain one hop longer, a new correction, a changed text.
    f.put("pub/chain/c5.md", "the chain goes on to [[c6]]\n");
    f.put("pub/chain/c6.md", "the last of the chain\n");
    // Tied notes that sort before the 205 but were read after them: the cut in a tie goes by path.
    for i in 0..6 {
        f.put(
            &format!("pub/tied/0-late{i}.md"),
            "---\ntitle: Tied\n---\ntiedword same body\n",
        );
    }
    f.put(
        "work/correction-2.md",
        &format!(
            "---\ndate: 2026-11-20\ncorrects: {}\n---\nreplaces the second draft\n",
            id(2)
        ),
    );
    f.put(
        "pub/kiln-record.md",
        "kiln glaze record, rewritten after the firing\n",
    );
    f.pass(&mut idx);
    idx.embed_pending(&provider, 64, crate::today()).unwrap();
    hold_to_reference(&f, &idx, "after a pass");
    hold_to_reference(&f, &cold, "another index after a pass");

    // The whole vault shared.
    f.share_all();
    let reached = hold_to_reference(&f, &idx, "everything shared");
    assert!(reached.shared_only > 0);
    hold_to_reference(&f, &cold, "another index, everything shared");
}

fn plain_query(text: &str, scope: Scope) -> Query<'_> {
    Query {
        text,
        limit: 300,
        kinds: None,
        scope,
        rerank: false,
        include_rooms: false,
        today: TODAY,
    }
}

fn found_paths(idx: &Index, scope: Scope, provider: &HashEmbedder) -> Vec<String> {
    let found = idx.search(&plain_query("quince plan", scope), Some(provider));
    found.unwrap().hits.into_iter().map(|h| h.path).collect()
}

/// A damaged vector is a note not yet embedded: search skips it and carries on, the next pass
/// counts it pending and writes it again, and the 200 notes a tie keeps are the first by path.
#[test]
fn zero_copy_vector_scan_skips_and_heals_corrupt_blobs_and_preserves_ties() {
    let f = Fixture::new();
    for i in 0..230 {
        f.put(
            &format!("tied/s{i:03}.md"),
            "# Tied\n\ntied copy of the quince plan\n",
        );
    }
    f.put("healthy.md", "# Healthy\n\nseparate concept\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    let p = HashEmbedder::new(384);
    idx.embed_pending(&p, 300, crate::today()).unwrap();
    assert_eq!(idx.stats().unwrap().pending, 0);
    let want: Vec<String> = (0..200).map(|i| format!("tied/s{i:03}.md")).collect();
    for scope in [Scope::Mine, Scope::SharedOnly] {
        assert_eq!(found_paths(&idx, scope, &p), want, "{scope:?}");
    }

    const TIED_HASH: &str = "(SELECT text_hash FROM notes WHERE path = 'tied/s000.md')";
    let clean: Vec<u8> = f
        .sql()
        .query_row(
            &format!("SELECT data FROM vectors WHERE text_hash = {TIED_HASH}"),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(clean.len(), 384 * 4);
    for damage in [
        "substr(data, 1, 1533)",
        "substr(data, 1, 1532)",
        "'not-a-blob'",
        // Text as long as the blob it stands in for.
        "hex(zeroblob(768))",
    ] {
        f.sql()
            .execute(
                &format!("UPDATE vectors SET data = {damage} WHERE text_hash = {TIED_HASH}"),
                [],
            )
            .unwrap();
        for scope in [Scope::Mine, Scope::SharedOnly] {
            let got = found_paths(&idx, scope, &p);
            assert!(
                got.contains(&"healthy.md".to_string()),
                "{damage} {scope:?}"
            );
        }
        // The skipped vector gives its notes no place in the vector lane: they score on words only.
        let q = plain_query("quince plan", Scope::Mine);
        let score_of = |hits: Vec<brain_index::Hit>| {
            hits.into_iter()
                .find(|h| h.path == "tied/s000.md")
                .map(|h| h.score)
        };
        let hybrid = score_of(idx.search(&q, Some(&p)).unwrap().hits);
        let words = score_of(idx.search(&q, None).unwrap().hits);
        assert!(words.is_some());
        assert_eq!(hybrid, words, "{damage}");
        idx.embed_batch(&p, 0, crate::today()).unwrap();
        assert_eq!(idx.stats().unwrap().pending, 230, "{damage}");
        let out = idx.embed_pending(&p, 300, crate::today()).unwrap();
        assert!(out.done >= 1, "{damage}");
        assert_eq!(idx.stats().unwrap().pending, 0, "{damage}");
        for scope in [Scope::Mine, Scope::SharedOnly] {
            assert_eq!(found_paths(&idx, scope, &p), want, "{damage} {scope:?}");
        }
        f.sql()
            .execute(
                &format!("UPDATE vectors SET data = ?1 WHERE text_hash = {TIED_HASH}"),
                [&clean],
            )
            .unwrap();
    }
}

/// `HashEmbedder::new(64)` and `HashEmbedder::new(384)` share the model id "hash", so a vector
/// of one width stands under the name of the other until a pass counts it pending.
#[test]
fn dim_change_marks_notes_pending_and_converges_to_zero() {
    let f = Fixture::new();
    for (i, word) in ["orchard", "kiln", "ledger", "harvest", "boiler"]
        .iter()
        .enumerate()
    {
        f.put(&format!("n{i}.md"), &format!("the {word} note\n"));
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.embed_pending(&HashEmbedder::new(64), 10, crate::today())
        .unwrap();
    assert_eq!(idx.stats().unwrap().pending, 0);

    let wide = HashEmbedder::new(384);
    idx.embed_batch(&wide, 1, crate::today()).unwrap();
    assert_eq!(idx.stats().unwrap().pending, 4);
    idx.embed_pending(&wide, 10, crate::today()).unwrap();
    assert_eq!(idx.stats().unwrap().pending, 0);
    let q = plain_query("kiln", Scope::Mine);
    let hits = idx.search(&q, Some(&wide)).unwrap().hits;
    assert_eq!(hits[0].path, "n1.md");
}

/// An embedder whose vectors are not the width it declares.
struct Misdeclared {
    config: ModelConfig,
}

impl EmbeddingProvider for Misdeclared {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(texts.iter().map(|_| vec![0.25; 16]).collect())
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

#[test]
fn provider_dim_mismatch_fails_loud_and_never_loops() {
    let f = Fixture::new();
    f.put("a.md", "the quince plan\n");
    f.put("b.md", "the kiln glaze\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let bad = Misdeclared {
        config: ModelConfig::new("misdeclared".into(), 384, 512),
    };
    let out = idx.embed_pending(&bad, 10, crate::today()).unwrap();
    assert_eq!(out.done, 0);
    assert!(out.stopped.is_some());
    let stored: i64 = f
        .sql()
        .query_row(
            "SELECT count(*) FROM vectors WHERE model = 'misdeclared'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);
}

/// An embedder that gets the first vector of a batch right and the rest short, which the check
/// `ll-core` makes on the first vector alone does not see.
struct ShortAfterFirst {
    config: ModelConfig,
}

impl EmbeddingProvider for ShortAfterFirst {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        Ok((0..texts.len())
            .map(|i| vec![0.25; if i == 0 { 384 } else { 16 }])
            .collect())
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

#[test]
fn a_short_vector_after_the_first_of_a_batch_is_never_stored() {
    let f = Fixture::new();
    f.put("a.md", "the quince plan\n");
    f.put("b.md", "the kiln glaze\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let short = ShortAfterFirst {
        config: ModelConfig::new("short".into(), 384, 512),
    };
    let out = idx.embed_pending(&short, 10, crate::today()).unwrap();
    assert_eq!((out.done, out.failed), (2, 0));
    let wrong: i64 = f
        .sql()
        .query_row(
            "SELECT count(*) FROM vectors WHERE model = 'short' AND length(data) != 384 * 4",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(wrong, 0);
}

/// Hits for `text` as an unreranked search of the notes (and rooms, when asked) lists them.
fn listed(idx: &Index, text: &str, kinds: Option<&[Kind]>, rooms: bool) -> Vec<Hit> {
    let q = Query {
        limit: 5,
        kinds,
        include_rooms: rooms,
        ..plain_query(text, Scope::Mine)
    };
    idx.search(&q, None).unwrap().hits
}

fn paths_of(hits: &[Hit]) -> Vec<&str> {
    hits.iter().map(|h| h.path.as_str()).collect()
}

/// A kind asked for is chosen from every candidate, not from the few a search reads.
#[test]
fn batched_hydration_preserves_kinds_filter_past_rerank_top() {
    let f = Fixture::new();
    for i in 0..45 {
        f.put(&format!("k{i:02}.md"), "cobalt cobalt cobalt\n");
    }
    for i in 0..3 {
        f.put(&format!("r{i}.md"), "---\nkind: rule\n---\ncobalt\n");
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = listed(&idx, "cobalt", Some(&[Kind::Rule]), false);
    assert_eq!(paths_of(&hits), ["r0.md", "r1.md", "r2.md"]);
}

/// A room's posts after its best go below the note that records the thing, wherever they rank.
#[test]
fn batched_hydration_preserves_room_post_demotion_past_rerank_top() {
    let f = Fixture::new();
    for i in 0..40 {
        f.put(
            &format!("rooms/noisy/p{i:02}.md"),
            "granite granite granite\n",
        );
    }
    f.put("granite.md", &format!("granite {}\n", "slab ".repeat(30)));
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = listed(&idx, "granite", None, true);
    assert_eq!(hits.len(), 5);
    assert!(
        hits[0].path.starts_with("rooms/noisy/"),
        "{:?}",
        paths_of(&hits)
    );
    assert_eq!(hits[1].path, "granite.md");
}

/// A note that supersedes a hit is listed above it with its own place and score, though it ranks
/// below every note a search reads.
#[test]
fn batched_hydration_preserves_overtaker_from_unhydrated_pool_tail() {
    let f = Fixture::new();
    f.put("old.md", "amber amber amber amber\n");
    for i in 0..40 {
        f.put(&format!("f{i:02}.md"), "amber amber\n");
    }
    f.put("new.md", "---\nsupersedes: old\n---\namber\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = listed(&idx, "amber", None, false);
    assert_eq!(paths_of(&hits)[..2], ["new.md", "old.md"]);
    assert!(!hits[0].added);
    assert!(hits[0].score < hits[1].score);
}

/// The same through a note listed only because it overtakes: `c3` below the notes read replaces
/// `c2`, which replaces `c1`.
#[test]
fn batched_hydration_preserves_added_chain_to_tail_overtaker() {
    let f = Fixture::new();
    f.put("c1.md", "amber amber amber amber\n");
    for i in 0..40 {
        f.put(&format!("f{i:02}.md"), "amber amber\n");
    }
    f.put("c2.md", "---\nsupersedes: c1\n---\nunrelated\n");
    f.put("c3.md", "---\nsupersedes: c2\n---\namber\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = listed(&idx, "amber", None, false);
    assert_eq!(paths_of(&hits)[..3], ["c3.md", "c2.md", "c1.md"]);
    assert!(!hits[0].added);
    assert!(hits[0].score < hits[2].score);
    assert!(hits[1].added);
    assert_eq!(hits[1].overtaken_by.as_deref(), Some("c3.md"));
    assert_eq!(hits[2].overtaken_by.as_deref(), Some("c2.md"));
}

/// A note of a kind the query does not take is not listed because it overtakes a hit.
#[test]
fn an_overtaker_of_another_kind_is_not_listed() {
    let f = Fixture::new();
    f.put("old.md", "---\nkind: rule\n---\namber\n");
    f.put("new.md", "---\nsupersedes: old\n---\nsomething else\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let hits = listed(&idx, "amber", Some(&[Kind::Rule]), false);
    assert_eq!(paths_of(&hits), ["old.md"]);
    assert_eq!(hits[0].overtaken_by.as_deref(), Some("new.md"));
}

fn reached(idx: &Index, scope: Scope) -> HashSet<String> {
    let found = idx.search(&plain_query("quince", scope), None).unwrap();
    found.hits.into_iter().map(|h| h.path).collect()
}

/// An open index reads the link graph again after a pass of its own, a write by another
/// connection, and a change of the folder shared, and a notes' links reach four hops out.
#[test]
fn cached_links_invalidate_on_reindex_external_write_and_share_change() {
    let f = Fixture::new();
    f.put("seed.md", "quince plan [[h1]]\n");
    for i in 1..=4 {
        f.put(&format!("h{i}.md"), &format!("hop {i} [[h{}]]\n", i + 1));
    }
    f.put("h5.md", "hop 5\n");
    f.put("island.md", "alone\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let first = reached(&idx, Scope::Mine);
    assert!(first.contains("h4.md") && first.contains("h5.md"));
    assert!(!first.contains("island.md"));

    // A pass of this index adds a hop beyond the last.
    f.put("h6.md", "hop 6\n");
    f.put("h5.md", "hop 5 [[h6]]\n");
    f.pass(&mut idx);
    assert!(reached(&idx, Scope::Mine).contains("h6.md"));

    // Another connection links the island.
    f.sql()
        .execute(
            "INSERT INTO links(source_id, target)
             VALUES ((SELECT id FROM notes WHERE path = 'seed.md'), 'island')",
            [],
        )
        .unwrap();
    assert!(reached(&idx, Scope::Mine).contains("island.md"));

    // A note in a folder not shared carries the walk no further.
    f.put("pub/a.md", "quince plan [[mid]]\n");
    f.put("priv/mid.md", "middle [[far]]\n");
    f.put("pub/far.md", "far\n");
    f.pass(&mut idx);
    f.share(Some("pub"));
    assert!(!reached(&idx, Scope::SharedOnly).contains("pub/far.md"));
    assert!(reached(&idx, Scope::Mine).contains("pub/far.md"));
    f.share_all();
    assert!(reached(&idx, Scope::SharedOnly).contains("pub/far.md"));
    f.share(Some("pub"));
    assert!(!reached(&idx, Scope::SharedOnly).contains("pub/far.md"));
}

/// Links that run through several notes, round a cycle and both ways reach every note, and a
/// link to a name that two notes share goes to the later path, in either view.
#[test]
fn ppr_preserves_multi_hop_and_duplicate_stem_last_path_wins() {
    let f = Fixture::new();
    f.put("seed.md", "quince plan [[h1]] [[c0]] [[b1]] [[dup]]\n");
    for i in 1..=3 {
        f.put(&format!("h{i}.md"), &format!("hop {i} [[h{}]]\n", i + 1));
    }
    f.put("h4.md", "hop 4\n");
    for i in 0..4 {
        f.put(
            &format!("c{i}.md"),
            &format!("round [[c{}]]\n", (i + 1) % 4),
        );
    }
    f.put("b1.md", "both [[b2]]\n");
    f.put("b2.md", "ways [[b1]]\n");
    f.put("a/dup.md", "first\n");
    f.put("z/dup.md", "last\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    for scope in [Scope::Mine, Scope::SharedOnly] {
        let got = reached(&idx, scope);
        for want in [
            "h1.md", "h2.md", "h3.md", "h4.md", "c0.md", "c1.md", "c2.md", "c3.md", "b1.md",
            "b2.md", "z/dup.md",
        ] {
            assert!(got.contains(want), "{scope:?}: {want} not reached");
        }
        assert!(!got.contains("a/dup.md"), "{scope:?}");
    }
}

/// The notes the whole index would hold overtaken on `today`, by the reference's reading.
fn ref_overtaken(f: &Fixture, today: Date) -> HashSet<String> {
    let notes = ref_named(&ref_conn(f), "notes", today);
    ref_overtakers(&notes)
        .keys()
        .map(|p| p.to_string())
        .collect()
}

/// Searches, `unconfirmed` and `written_since` on `idx` for three days in both views, each held
/// to the reference. Returns how many hits were overtaken, and by whom in the view of the mine.
fn hold_declarations(f: &Fixture, idx: &Index, phase: &str) -> usize {
    let conn = ref_conn(f);
    let mut overtaken = 0;
    for today in [
        jiff::civil::date(2026, 9, 1),
        jiff::civil::date(2026, 12, 2),
        jiff::civil::date(2026, 12, 10),
    ] {
        for scope in [Scope::Mine, Scope::SharedOnly] {
            let q = Query {
                today,
                limit: 400,
                ..plain_query("quince", scope)
            };
            let found = idx.search(&q, None).unwrap();
            let want = ref_search(&conn, &q, None);
            assert_same(
                &format!("{phase}: {today} {scope:?}"),
                &found.hits,
                &want.hits,
            );
            overtaken += found
                .hits
                .iter()
                .filter(|h| h.overtaken_by.is_some())
                .count();
        }
        let gone = ref_overtaken(f, today);
        let kept = idx.newest(today, usize::MAX).unwrap();
        let open: Vec<&str> = kept
            .iter()
            .map(|n| n.path.as_str())
            .filter(|p| !gone.contains(*p))
            .collect();
        let unconfirmed = idx.unconfirmed("robin", today, usize::MAX).unwrap();
        let unconfirmed: Vec<&str> = unconfirmed.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(unconfirmed, open, "{phase}: {today} unconfirmed");
        assert!(unconfirmed.len() < kept.len(), "{phase}: {today}");
        let since = jiff::civil::date(2026, 10, 2);
        let written: Vec<String> = idx
            .written_since("robin", since, today)
            .unwrap()
            .into_iter()
            .map(|w| w.path)
            .collect();
        let want: Vec<&str> = kept
            .iter()
            .filter(|n| n.path.contains("/decl/") && n.said.is_some_and(|d| d >= since))
            .map(|n| n.path.as_str())
            .filter(|p| !gone.contains(*p))
            .collect();
        assert_eq!(written, want, "{phase}: {today} written since");
    }
    overtaken
}

/// Declarations of every shape, on one open index, held to the reference in both views, on three
/// days, and again after a write by another connection and a change in the store.
#[test]
fn targeted_overtakers_matches_full_named_overtakers_on_all_edge_cases() {
    let f = Fixture::new();
    for i in 0..120 {
        let folder = ["pub", "priv"][i % 2];
        f.put(
            &format!("{folder}/plain/p{i:03}.md"),
            &format!("quince filler {i}\n"),
        );
    }
    let note = |path: &str, head: &str| {
        f.put(
            path,
            &format!("---\nowner: robin\n{head}---\nquince {path}\n"),
        );
    };
    let v7 = |n: usize| format!("0195f2{n:02x}-0000-7000-8000-{n:012x}");
    // A correction by id and one by path, the first dated before what it corrects.
    note(
        "pub/decl/old.md",
        &format!("id: {}\ndate: 2026-10-10\n", v7(1)),
    );
    note(
        "pub/decl/fix-id.md",
        &format!("date: 2026-10-01\ncorrects: {}\n", v7(1)),
    );
    note("pub/decl/older.md", "date: 2026-11-01\n");
    note(
        "pub/decl/fix-path.md",
        "date: 2026-10-20\ncorrects: pub/decl/older.md\n",
    );
    // Supersedes by path, file name, stem, link with an alias, link with a heading, two lines.
    for (i, how) in [
        "pub/decl/t0.md",
        "T1.MD",
        "t2",
        "\"[[t3|the third]]\"",
        "\"[[t4#top]]\"",
        "|-\n  t5\n  t6",
    ]
    .iter()
    .enumerate()
    {
        note(&format!("pub/decl/t{i}.md"), "date: 2026-10-01\n");
        note(
            &format!("pub/decl/by{i}.md"),
            &format!("date: 2026-10-20\nsupersedes: {how}\n"),
        );
    }
    note("pub/decl/t6.md", "date: 2026-10-01\n");
    // A target whose file name holds capitals, named in lowercase.
    note("pub/decl/Nine.md", "date: 2026-10-01\n");
    note(
        "pub/decl/by-nine.md",
        "date: 2026-10-20\nsupersedes: nine\n",
    );
    // A Greek name ending in a capital sigma, and the lowercase name that declares it.
    note(
        "pub/decl/\u{39f}\u{394}\u{39f}\u{3a3}.md",
        "date: 2026-10-01\n",
    );
    note(
        "pub/decl/greek.md",
        "date: 2026-10-20\nsupersedes: \u{3bf}\u{3b4}\u{3bf}\u{3c2}\n",
    );
    // A stem that a shared and a private note both have: neither is marked, in either view.
    note("pub/decl/x/plan.md", "date: 2026-10-01\n");
    note("priv/decl/y/plan.md", "date: 2026-10-01\n");
    note(
        "pub/decl/by-plan.md",
        "date: 2026-10-20\nsupersedes: plan\n",
    );
    // A private note that supersedes a shared one marks it in the view of the mine alone.
    note("pub/decl/seen.md", "date: 2026-10-01\n");
    note(
        "priv/decl/new.md",
        "date: 2026-10-20\nsupersedes: pub/decl/seen.md\n",
    );
    // Two that name each other, the later one's day not come until the tenth.
    note("pub/decl/m1.md", "date: 2026-12-05\nsupersedes: m2\n");
    note("pub/decl/m2.md", "date: 2026-12-01\nsupersedes: m1\n");
    // A chain: c3 supersedes c2, which supersedes c1.
    note("pub/decl/c1.md", "date: 2026-10-01\n");
    note("pub/decl/c2.md", "date: 2026-10-10\nsupersedes: c1\n");
    note("pub/decl/c3.md", "date: 2026-10-20\nsupersedes: c2\n");
    // A pair left alone for the writes below.
    note("pub/decl/late.md", "date: 2026-10-01\n");
    note("pub/decl/later.md", "date: 2026-10-02\n");

    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("pub"));
    let overtaken = hold_declarations(&f, &idx, "first");
    assert!(overtaken >= 60, "{overtaken} hits overtaken");
    assert_eq!(hold_declarations(&f, &idx, "again"), overtaken);

    // Another connection writes a correction: the cache is read again.
    f.sql()
        .execute(
            "UPDATE notes SET corrects = 'pub/decl/late.md' WHERE path = 'pub/decl/later.md'",
            [],
        )
        .unwrap();
    assert!(hold_declarations(&f, &idx, "external write") > overtaken);

    // The store says the pair named each other was said on other days.
    f.store()
        .execute(
            "UPDATE notes SET said = '2026-12-20' WHERE path = 'pub/decl/m2.md'",
            [],
        )
        .unwrap();
    hold_declarations(&f, &idx, "store write");
}

/// A link to a name in capitals ending in a sigma finds its note, as lowercasing the whole name
/// reads it, not letter by letter.
#[test]
fn a_link_finds_a_note_named_in_greek_capitals() {
    let f = Fixture::new();
    f.put("seed.md", "quince plan [[ΟΔΟΣ]]\n");
    f.put("ΟΔΟΣ.md", "road\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert!(reached(&idx, Scope::Mine).contains("ΟΔΟΣ.md"));
}
