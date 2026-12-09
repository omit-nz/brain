//! What the store holds of its items, read back: the items tied to a note, and the points of a
//! measure. Nothing here says who may see what; the doors in `crates/brain/src/items.rs` do.

use std::collections::BTreeMap;

use anyhow::{Context, anyhow};
use jiff::Timestamp;
use rusqlite::params;
use uuid::Uuid;

use super::Key;
use super::record::measure_texts;
use crate::store::Store;

/// An item as the store holds it. A personal source's item, and a gone one, has no title or gist.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub item: i64,
    pub feed: String,
    pub source_id: String,
    pub at: Option<Timestamp>,
    pub last_revised: Timestamp,
    pub keys: Vec<Key>,
    pub no_ai: bool,
    pub title: Option<String>,
    pub gist: Option<String>,
}

impl Held {
    /// The texts of the item as a whole: its source, its id, its keys' values, its title and its
    /// gist.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        let words = [&self.title, &self.gist].into_iter().flatten();
        [self.feed.as_str(), self.source_id.as_str()]
            .into_iter()
            .chain(self.keys.iter().map(Key::value))
            .chain(words.map(String::as_str))
    }
}

/// One point of a series: `value` over the `window` that ended at `end`, from the item `item`.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub item: i64,
    pub feed: String,
    pub name: String,
    pub dims: BTreeMap<String, String>,
    pub window: String,
    pub end: Timestamp,
    pub value: f64,
    pub unit: String,
}

impl Point {
    /// Every text of the point: its name, its unit, and its dimensions' names and values.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        measure_texts(&self.name, &self.unit, &self.dims)
    }
}

/// Whether the feed `f` is one whose items a read serves. A source held since a restore waits for
/// the person's new yes: the copy that was restored may hold what they have since removed.
pub(crate) const SERVED: &str = "f.held_restored = 0";

/// A point of the measure `:name` that ended at or after `:since`, whose dims hold every pair of
/// `:dims` (a JSON object) and whose item holds every key of `:about` (a JSON list of
/// `[kind, value]`).
fn points_query() -> String {
    format!(
        "SELECT m.item, f.name, m.name, m.dims, m.window, m.window_end, m.value, m.unit
         FROM item_measures m JOIN feeds f ON f.id = m.feed
         WHERE m.name = :name AND {SERVED}
           AND unixepoch(m.window_end, 'subsec') >= unixepoch(:since, 'subsec')
           AND NOT EXISTS (SELECT 1 FROM json_each(:dims) d WHERE NOT EXISTS (
                 SELECT 1 FROM json_each(m.dims) x WHERE x.key = d.key AND x.value = d.value))
           AND NOT EXISTS (SELECT 1 FROM json_each(:about) a WHERE NOT EXISTS (
                 SELECT 1 FROM item_keys k WHERE k.item = m.item
                   AND k.kind = json_extract(a.value, '$[0]')
                   AND k.value = json_extract(a.value, '$[1]')))
         ORDER BY m.id"
    )
}

impl Store {
    /// The items keyed to the note `id`, in no order.
    pub fn items_tied_to_note(&self, id: &Uuid) -> anyhow::Result<Vec<Held>> {
        let tied: Vec<i64> = self
            .conn
            .prepare_cached("SELECT item FROM item_keys WHERE kind = 'note' AND value = ?1")?
            .query_map([id.to_string()], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        self.held(&tied)
    }

    /// The points of the measure `name` that ended at or after `since`, whose dims include every
    /// pair of `dims` and whose item holds every key of `about`, in no order.
    pub fn points(
        &self,
        name: &str,
        dims: &BTreeMap<String, String>,
        about: &[Key],
        since: Timestamp,
    ) -> anyhow::Result<Vec<Point>> {
        let about: Vec<[&str; 2]> = about.iter().map(|k| [k.kind(), k.value()]).collect();
        let mut st = self.conn.prepare_cached(&points_query())?;
        let rows = st.query_map(
            rusqlite::named_params! {
                ":name": name, ":since": since.to_string(),
                ":dims": serde_json::to_string(dims)?, ":about": serde_json::to_string(&about)?
            },
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get(4)?,
                    r.get::<_, String>(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )?;
        rows.map(|row| {
            let (item, feed, name, dims, window, end, value, unit) = row?;
            Ok(Point {
                item,
                feed,
                name,
                dims: serde_json::from_str(&dims)?,
                window,
                end: end.parse().context("a point's end is not a time")?,
                value,
                unit,
            })
        })
        .collect()
    }

    /// The items `items` names, in no order; one the store does not hold, or holds for a source
    /// waiting on a new yes, is not among them.
    pub fn held(&self, items: &[i64]) -> anyhow::Result<Vec<Held>> {
        let served: Vec<i64> = self
            .conn
            .prepare_cached(&format!(
                "SELECT i.id FROM items i JOIN feeds f ON f.id = i.feed
                 WHERE i.id IN (SELECT value FROM json_each(?1)) AND {SERVED}"
            ))?
            .query_map([serde_json::to_string(items)?], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let ids = serde_json::to_string(&served)?;
        let mut keys: BTreeMap<i64, Vec<Key>> = BTreeMap::new();
        let mut st = self.conn.prepare_cached(
            "SELECT item, kind, value FROM item_keys
             WHERE item IN (SELECT value FROM json_each(?1)) ORDER BY rowid",
        )?;
        let rows = st.query_map([&ids], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?;
        for row in rows {
            let (item, kind, value) = row?;
            let key = Key::read(&kind, &value)
                .map_err(|why| anyhow!("an item holds a key this brain cannot read: {why}"))?;
            keys.entry(item).or_default().push(key);
        }
        let mut st = self.conn.prepare_cached(
            "SELECT i.id, f.name, i.source_id, i.at, i.last_revised, i.no_ai, i.title, i.gist
             FROM items i JOIN feeds f ON f.id = i.feed
             WHERE i.id IN (SELECT value FROM json_each(?1)) ORDER BY i.id",
        )?;
        let rows = st.query_map(params![ids], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?;
        rows.map(|row| {
            let (item, feed, source_id, at, last_revised, no_ai, title, gist) = row?;
            Ok(Held {
                item,
                feed,
                source_id,
                at: at
                    .map(|at| at.parse().context("an item's date is not a time"))
                    .transpose()?,
                last_revised: last_revised
                    .parse()
                    .context("an item's last revision is not a time")?,
                keys: keys.remove(&item).unwrap_or_default(),
                no_ai,
                title,
                gist,
            })
        })
        .collect()
    }
}
