//! The vectors of one model held in memory by the model host, so a large vault's search does not
//! read every blob. It knows text hashes and numbers only: which notes hold a text, and which of
//! them a search may see, stays with the caller.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread;

use anyhow::ensure;
use ll_core::scoring::dot_product;
use rusqlite::{Connection, OptionalExtension, params};

use crate::db;
use crate::embed::RECIPE;

/// The most the held vectors and hashes may take: past it every search scans. 150,000 vectors of
/// 384 numbers take 235 MB.
pub(crate) const CEILING: usize = 256 * 1024 * 1024;

pub(crate) type TextHash = [u8; 32];

/// The last row of `vectors`. Nothing deletes from that table, and a row written again holds the
/// same model's vector of the same text, so while the last row seen is still there, only rows
/// past it are new. A rebuilt file has another row there.
type Tail = (i64, Vec<u8>);

struct Rows {
    model: String,
    dim: usize,
    tail: Tail,
    hashes: Vec<TextHash>,
    data: Vec<f32>,
}

impl Rows {
    fn new(model: &str, dim: usize) -> Rows {
        Rows {
            model: model.to_string(),
            dim,
            tail: (0, Vec::new()),
            hashes: Vec::new(),
            data: Vec::new(),
        }
    }

    /// Whether these rows are the start of the table as it is now.
    fn holds(&self, conn: &Connection, model: &str, dim: usize) -> anyhow::Result<bool> {
        if self.model != model || self.dim != dim {
            return Ok(false);
        }
        let there: Option<Vec<u8>> = conn
            .query_row(
                "SELECT text_hash FROM vectors WHERE rowid = ?1",
                [self.tail.0],
                |r| r.get(0),
            )
            .optional()?;
        Ok(there.is_some_and(|hash| hash == self.tail.1))
    }

    /// Appends every row past the tail. `conn` is in a transaction, so `tail` is what was read.
    fn catch_up(&mut self, conn: &Connection, tail: Tail) -> anyhow::Result<()> {
        let mut st = conn.prepare(
            "SELECT text_hash, data FROM vectors
             WHERE rowid > ?1 AND +model = ?2 AND +recipe = ?3 ORDER BY rowid",
        )?;
        let mut rows = st.query(params![self.tail.0, self.model, RECIPE])?;
        while let Some(r) = rows.next()? {
            let hash: TextHash = r.get(0)?;
            let data = r.get_ref(1)?.as_blob()?;
            ensure!(data.len() == self.dim * 4, "a vector of another length");
            self.hashes.push(hash);
            self.data.extend(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b)),
            );
        }
        self.tail = tail;
        Ok(())
    }

    /// The `k` texts nearest `qv` and every other that scores what the `k`th does.
    fn nearest(&self, qv: &[f32], k: usize) -> Vec<(TextHash, f32)> {
        let mut scored: Vec<(TextHash, f32)> = self
            .hashes
            .iter()
            .zip(self.data.chunks_exact(self.dim))
            .map(|(hash, v)| (*hash, dot_product(qv, v)))
            .collect();
        if k > 0 && k < scored.len() {
            let (_, kth, _) = scored.select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
            let kth = kth.1;
            scored.retain(|(_, score)| score.total_cmp(&kth).is_ge());
        }
        scored
    }
}

pub(crate) struct Matrix {
    /// The index file the vectors are read from.
    path: PathBuf,
    ceiling: usize,
    rows: RwLock<Option<Rows>>,
    building: AtomicBool,
}

impl Matrix {
    pub(crate) fn new(path: PathBuf, ceiling: usize) -> Matrix {
        Matrix {
            path,
            ceiling,
            rows: RwLock::default(),
            building: AtomicBool::new(false),
        }
    }

    /// How many vectors are held.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.rows
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |r| r.hashes.len())
    }

    /// The nearest texts, or `None` for a caller to scan: nothing is held yet, so it is being
    /// built on its own thread, or the table is past the ceiling.
    pub(crate) fn nearest(
        self: &Arc<Self>,
        model: &str,
        qv: &[f32],
        k: usize,
    ) -> anyhow::Result<Option<Vec<(TextHash, f32)>>> {
        let Some(conn) = db::open_read_only(&self.path)? else {
            return Ok(None);
        };
        let read = conn.unchecked_transaction()?;
        let Some(tail) = tail(&read)? else {
            return Ok(None);
        };
        // Rows of every model are counted, which only errs towards scanning.
        if (tail.0 as usize).saturating_mul(qv.len() * 4 + size_of::<TextHash>()) > self.ceiling {
            *self.rows.write().unwrap_or_else(PoisonError::into_inner) = None;
            return Ok(None);
        }
        {
            let rows = self.rows.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(rows) = rows.as_ref()
                && rows.tail == tail
                && rows.model == model
                && rows.dim == qv.len()
            {
                return Ok(Some(rows.nearest(qv, k)));
            }
        }
        let mut slot = self.rows.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(rows) = slot.as_mut()
            && rows.holds(&read, model, qv.len())?
        {
            if let Err(e) = rows.catch_up(&read, tail) {
                *slot = None;
                return Err(e);
            }
            return Ok(Some(rows.nearest(qv, k)));
        }
        *slot = None;
        drop(slot);
        self.build(model, qv.len());
        Ok(None)
    }

    fn build(self: &Arc<Self>, model: &str, dim: usize) {
        if self.building.swap(true, Ordering::SeqCst) {
            return;
        }
        let matrix = Arc::clone(self);
        let mut rows = Rows::new(model, dim);
        let built = thread::Builder::new()
            .name("infer-matrix".into())
            .spawn(move || {
                let load = || -> anyhow::Result<()> {
                    let Some(conn) = db::open_read_only(&matrix.path)? else {
                        return Ok(());
                    };
                    let read = conn.unchecked_transaction()?;
                    if let Some(tail) = tail(&read)? {
                        rows.catch_up(&read, tail)?;
                        *matrix.rows.write().unwrap_or_else(PoisonError::into_inner) = Some(rows);
                    }
                    Ok(())
                };
                if let Err(e) = load() {
                    eprintln!("searches scan the vectors: {e:#}");
                }
                matrix.building.store(false, Ordering::SeqCst);
            });
        if built.is_err() {
            self.building.store(false, Ordering::SeqCst);
        }
    }
}

fn tail(conn: &Connection) -> anyhow::Result<Option<Tail>> {
    Ok(conn
        .query_row(
            "SELECT rowid, text_hash FROM vectors ORDER BY rowid DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Past the ceiling nothing is held or built, so every search scans.
    #[test]
    fn a_table_past_the_ceiling_is_not_held() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("cache.db");
        let conn = db::open(&path, db::INDEX_MIGRATIONS, db::Durability::Normal).unwrap();
        conn.execute(
            "INSERT INTO vectors(rowid, model, recipe, text_hash, data, used)
             VALUES (10, 'm', ?1, zeroblob(32), zeroblob(16), '')",
            [RECIPE],
        )
        .unwrap();
        let matrix = Arc::new(Matrix::new(path, 10 * (16 + 32) - 1));
        assert!(
            matrix
                .nearest("m", &[1.0, 0.0, 0.0, 0.0], 5)
                .unwrap()
                .is_none()
        );
        assert!(!matrix.building.load(Ordering::SeqCst));
    }
}
