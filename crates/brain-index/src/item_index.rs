//! Items in the index: the words of the items an AI may read, kept beside the notes' and ranked
//! the same way, but searched on their own and never taken for a note.

use std::collections::{HashMap, HashSet};

use ll_core::embed::EmbeddingProvider;
use ll_core::scoring::FtsConfig;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::db::{self, LogKept};
use crate::reindex::sha256;
use crate::search::{POOL, RERANK_TOP, Scores, best, rerank_runtime, stands, typed_words};
use crate::{Index, Query, Scope};

/// How many items a search names beside its notes.
pub const ITEMS_SHOWN: usize = 3;

/// An item a search found: the store's id for it, its `<source>:<id>` key, and its score.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemHit {
    pub item: i64,
    pub key: String,
    pub score: f64,
}

/// The tables an item search reads, as `search` reads the notes'; one weight, for the one column.
const ITEMS: FtsConfig = FtsConfig::new(
    "item_words_fts",
    "item_words",
    "item_words",
    "rowid",
    "key",
    "1.0",
);

/// Set while a delete of words may still be in the log, until a sync has emptied it.
const FORGET_OWED: &str = "item_words.forget_owed";

/// What a vector of an item's words is kept by. Its own hash, so a note never shares a vector
/// with an item and an item leaving takes only its own.
fn text_hash(words: &str) -> [u8; 32] {
    sha256(&format!("item\n{words}"))
}

/// The title and the gist, as one text.
fn title_and_gist(title: Option<String>, gist: Option<String>) -> String {
    let both = [title, gist].into_iter().flatten();
    both.filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

impl Index {
    /// Makes `item_words` the words of the store's items that an AI may read: not `no_ai`, not
    /// gone and not from a personal source, and with words. A row whose item left the store or
    /// whose words changed loses its vector too, unless another item holds the same text. How many
    /// rows it wrote or deleted. Rows are rebuilt from the store here, never by a pass over the
    /// vault.
    pub fn sync_items(&self) -> anyhow::Result<usize> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut held: HashMap<String, Vec<u8>> = HashMap::new();
        for row in tx
            .prepare("SELECT key, text_hash FROM main.item_words")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        {
            let (key, hash) = row?;
            held.insert(key, hash);
        }
        let mut written = 0;
        // The text hash of each row whose words are no longer held.
        let mut lost: Vec<Vec<u8>> = Vec::new();
        let mut st = tx.prepare(
            "SELECT f.name || ':' || i.source_id, i.id, i.title, i.gist
             FROM store.items i JOIN store.feeds f ON f.id = i.feed
             WHERE NOT i.no_ai AND NOT i.gone AND NOT f.personal
             ORDER BY i.id",
        )?;
        let mut put = tx.prepare(
            "INSERT INTO main.item_words(key, item, words, text_hash) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                 item = excluded.item, words = excluded.words, text_hash = excluded.text_hash,
                 embedded = CASE WHEN item_words.text_hash = excluded.text_hash
                                 THEN item_words.embedded ELSE 0 END
             WHERE item_words.item != excluded.item
                OR item_words.text_hash != excluded.text_hash",
        )?;
        for row in st.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, title_and_gist(r.get(2)?, r.get(3)?)))
        })? {
            let (key, item, words): (String, i64, String) = row?;
            if words.is_empty() {
                continue;
            }
            let hash = text_hash(&words);
            written += put.execute(params![key, item, words, &hash[..]])?;
            lost.extend(held.remove(&key).filter(|old| old[..] != hash[..]));
        }
        // What is left of the rows held is not among the items to hold.
        for (key, hash) in held {
            written += tx.execute("DELETE FROM main.item_words WHERE key = ?1", [key])?;
            lost.push(hash);
        }
        for hash in &lost {
            tx.execute(
                "DELETE FROM main.vectors WHERE text_hash = ?1
                 AND NOT EXISTS (SELECT 1 FROM main.item_words WHERE text_hash = ?1)",
                [hash],
            )?;
        }
        if !lost.is_empty() {
            tx.execute(
                "INSERT INTO main.meta(key, value) VALUES (?1, '')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [FORGET_OWED],
            )?;
        }
        drop((st, put));
        tx.commit()?;
        // The rows are already deleted, so a forget that fails leaves the mark set for the next
        // sync and is said as a follow-on; a kept log is the busy case and says nothing.
        if let Err(e) = self.forget_owed()
            && !e.is::<LogKept>()
        {
            eprintln!("brain could not empty the log of the words of items it deleted: {e:#}");
        }
        Ok(written)
    }

    /// Empties the log of the words and vectors a sync deleted, when one still owes it. A reader
    /// keeping the log leaves the forget owed to the next sync: what was deleted is deleted.
    fn forget_owed(&self) -> anyhow::Result<()> {
        let owed: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM main.meta WHERE key = ?1",
                [FORGET_OWED],
                |r| r.get(0),
            )
            .optional()?;
        if owed.is_none() {
            return Ok(());
        }
        db::forget_wal(&self.conn, "main")?;
        self.conn
            .execute("DELETE FROM main.meta WHERE key = ?1", [FORGET_OWED])?;
        Ok(())
    }

    /// The items that answer `q`, up to `ITEMS_SHOWN`, best first: ranked as notes are, judged by
    /// the cross-encoder, and only those at or above the floor that `check` lets through. Asked of
    /// the store's ids of those judged, `check` is the read check; an item it leaves out is not
    /// shown. None when the search does not rerank, none for what a colleague could see (items are
    /// the person's own), and none when it asks for kinds of note (an item is no kind of note).
    /// Whether a search is a gap is for its notes alone, so a door asks `search` first and adds
    /// these after the notes it shows.
    pub fn search_items(
        &self,
        q: &Query<'_>,
        provider: Option<&dyn EmbeddingProvider>,
        check: &dyn Fn(&[i64]) -> anyhow::Result<HashSet<i64>>,
    ) -> anyhow::Result<Vec<ItemHit>> {
        if !q.rerank || q.scope != Scope::Mine || q.kinds.is_some() {
            return Ok(Vec::new());
        }
        rerank_runtime()?;
        let text = typed_words(q.text);
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let (_, fused) = self.lanes(&text, provider, &ITEMS)?;
        let mut pool = Vec::new();
        for (key, _) in best(fused, POOL).into_iter().take(RERANK_TOP) {
            let row = self
                .conn
                .query_row(
                    "SELECT item, words FROM item_words WHERE key = ?1",
                    [&key],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?;
            pool.extend(row.map(|(item, words)| (key, item, words)));
        }
        let docs: Vec<(String, String)> = pool
            .iter()
            .map(|(key, _, words)| (key.clone(), words.clone()))
            .collect();
        let judged: Vec<ItemHit> = Scores::default()
            .ranked(&text, &docs)
            .into_iter()
            .filter(|&(_, score)| stands(score, false))
            .map(|(at, score)| ItemHit {
                item: pool[at].1,
                key: pool[at].0.clone(),
                score,
            })
            .collect();
        let ids: Vec<i64> = judged.iter().map(|h| h.item).collect();
        let allowed = check(&ids)?;
        Ok(judged
            .into_iter()
            .filter(|h| allowed.contains(&h.item))
            .take(ITEMS_SHOWN)
            .collect())
    }
}
