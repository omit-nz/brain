//! The vectors of one model held in memory by the model host, so a large vault's search does not
//! read every blob. It knows text hashes and numbers only: which notes hold a text, and which of
//! them a search may see, stays with the caller.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockWriteGuard};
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

/// Appends a vector as `vectors` stores it.
pub(crate) fn extend_f32(v: &mut Vec<f32>, data: &[u8]) {
    v.extend(
        data.as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b)),
    );
}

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
            extend_f32(&mut self.data, data);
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
    /// The model, length and table tail of a build that failed: it is not tried again until one
    /// of them is another.
    failed: Mutex<Option<(String, usize, Tail)>>,
    #[cfg(test)]
    builds: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pause: Mutex<Option<Pause>>,
    /// The threads of the builds, for a test to wait for.
    #[cfg(test)]
    builders: Mutex<Vec<thread::JoinHandle<()>>>,
}

/// A catch-up about to score says so, then waits for the test to have looked at the lock.
#[cfg(test)]
type Pause = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

impl Matrix {
    pub(crate) fn new(path: PathBuf, ceiling: usize) -> Matrix {
        Matrix {
            path,
            ceiling,
            rows: RwLock::default(),
            building: AtomicBool::new(false),
            failed: Mutex::default(),
            #[cfg(test)]
            builds: Default::default(),
            #[cfg(test)]
            pause: Mutex::default(),
            #[cfg(test)]
            builders: Mutex::default(),
        }
    }

    /// Waits for the builds begun so far.
    #[cfg(test)]
    pub(crate) fn settle(&self) {
        let builders = std::mem::take(&mut *self.builders.lock().unwrap());
        for builder in builders {
            builder.join().unwrap();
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
    /// built on its own thread, the table is past the ceiling, or the caller's vectors are not
    /// of this build's recipe.
    pub(crate) fn nearest(
        self: &Arc<Self>,
        model: &str,
        recipe: i64,
        qv: &[f32],
        k: usize,
    ) -> anyhow::Result<Option<Vec<(TextHash, f32)>>> {
        if recipe != RECIPE || qv.is_empty() {
            return Ok(None);
        }
        let Some(conn) = db::open_read_only(&self.path)? else {
            return Ok(None);
        };
        let Some(newest) = tail(&conn)? else {
            return Ok(None);
        };
        // Rows of every model are counted, which only errs towards scanning.
        if (newest.0 as usize).saturating_mul(qv.len() * 4 + size_of::<TextHash>()) > self.ceiling {
            *self.rows.write().unwrap_or_else(PoisonError::into_inner) = None;
            return Ok(None);
        }
        {
            let rows = self.rows.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(rows) = rows.as_ref()
                && rows.tail == newest
                && rows.model == model
                && rows.dim == qv.len()
            {
                return Ok(Some(rows.nearest(qv, k)));
            }
        }
        let mut slot = self.rows.write().unwrap_or_else(PoisonError::into_inner);
        // Read under the lock: a table read before it may be older than the rows now held, which
        // would then look like another file's.
        let read = conn.unchecked_transaction()?;
        let Some(newest) = tail(&read)? else {
            return Ok(None);
        };
        if let Some(rows) = slot.as_mut()
            && rows.holds(&read, model, qv.len())?
        {
            if let Err(e) = rows.catch_up(&read, newest) {
                *slot = None;
                return Err(e);
            }
            // Others read while this one scores.
            let slot = RwLockWriteGuard::downgrade(slot);
            #[cfg(test)]
            if let Some((reached, go)) = self.pause.lock().unwrap().take() {
                let _ = reached.send(());
                let _ = go.recv();
            }
            return Ok(slot.as_ref().map(|rows| rows.nearest(qv, k)));
        }
        // Rows that serve other questions stay when this one is already known to fail.
        if !self.has_failed(&(model.to_string(), qv.len(), newest.clone())) {
            *slot = None;
        }
        drop(slot);
        self.build(model, qv.len(), newest);
        Ok(None)
    }

    fn has_failed(&self, asked: &(String, usize, Tail)) -> bool {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            == Some(asked)
    }

    fn build(self: &Arc<Self>, model: &str, dim: usize, newest: Tail) {
        let asked = (model.to_string(), dim, newest);
        if self.has_failed(&asked) || self.building.swap(true, Ordering::SeqCst) {
            return;
        }
        #[cfg(test)]
        self.builds.fetch_add(1, Ordering::SeqCst);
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
                    *matrix.failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(asked);
                }
                matrix.building.store(false, Ordering::SeqCst);
            });
        match built {
            Ok(_builder) => {
                #[cfg(test)]
                self.builders.lock().unwrap().push(_builder);
            }
            Err(_) => self.building.store(false, Ordering::SeqCst),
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
    use std::time::Duration;

    const QV: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

    fn table(data: &tempfile::TempDir) -> (PathBuf, Connection) {
        let path = data.path().join("cache.db");
        let conn = db::open(&path, db::INDEX_MIGRATIONS, db::Durability::Normal).unwrap();
        (path, conn)
    }

    /// A row of `floats` numbers, the first one: of length one, as a model's vectors are.
    fn insert(conn: &Connection, rowid: i64, floats: usize) {
        let data: Vec<u8> = (0..floats)
            .flat_map(|i| f32::from(u8::from(i == 0)).to_le_bytes())
            .collect();
        conn.execute(
            "INSERT INTO vectors(rowid, model, recipe, text_hash, data, used)
             VALUES (?1, 'm', ?2, ?3, ?4, '')",
            params![rowid, RECIPE, [rowid as u8; 32], data],
        )
        .unwrap();
    }

    #[test]
    fn a_search_that_waits_behind_a_catch_up_keeps_the_rows() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path.clone(), CEILING));
        assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_none());
        matrix.settle();
        let mut slot = matrix.rows.write().unwrap();
        let asking = Arc::clone(&matrix);
        let waiting = thread::spawn(move || asking.nearest("m", RECIPE, &QV, 5).unwrap());
        // It has read the table as it is and waits for the rows.
        thread::sleep(Duration::from_millis(200));
        insert(&conn, 2, 4);
        let now = db::open_read_only(&path).unwrap().unwrap();
        let newest = tail(&now).unwrap().unwrap();
        slot.as_mut().unwrap().catch_up(&now, newest).unwrap();
        drop(slot);
        assert_eq!(waiting.join().unwrap().map(|near| near.len()), Some(2));
        assert_eq!(matrix.held(), 2);
    }

    #[test]
    fn a_catch_up_scores_under_a_read_lock() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        insert(&conn, 2, 4);
        let (reached, paused) = std::sync::mpsc::channel();
        let (go, resume) = std::sync::mpsc::channel();
        *matrix.pause.lock().unwrap() = Some((reached, resume));
        let asking = Arc::clone(&matrix);
        let asked = thread::spawn(move || asking.nearest("m", RECIPE, &QV, 5).unwrap());
        paused.recv().unwrap();
        let readable = matrix.rows.try_read().is_ok();
        go.send(()).unwrap();
        assert_eq!(asked.join().unwrap().map(|near| near.len()), Some(2));
        assert!(readable);
    }

    /// Old rows and new are never held at once, which would be twice the ceiling.
    #[test]
    fn rows_that_do_not_serve_a_question_are_let_go_before_its_build() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        assert_eq!(matrix.held(), 1);
        // As if a build were running, so this question starts none.
        matrix.building.store(true, Ordering::SeqCst);
        assert!(matrix.nearest("other", RECIPE, &QV, 5).unwrap().is_none());
        assert_eq!(matrix.held(), 0);
    }

    #[test]
    fn a_build_that_failed_is_not_tried_again_until_the_table_moves() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 3);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        for _ in 0..3 {
            assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_none());
            matrix.settle();
        }
        assert_eq!(matrix.builds.load(Ordering::SeqCst), 1);
        insert(&conn, 2, 3);
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        assert_eq!(matrix.builds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_question_of_another_length_is_built_for_and_fails_for_itself_alone() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        // Its build finds vectors of another length, and fails.
        assert!(matrix.nearest("m", RECIPE, &QV[..3], 5).unwrap().is_none());
        matrix.settle();
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        assert_eq!(matrix.held(), 1);
        assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_some());
        // The rows held are not read as rows of another length.
        assert!(matrix.nearest("m", RECIPE, &QV[..3], 5).unwrap().is_none());
        // Nor dropped for a question already known to fail.
        assert_eq!(matrix.held(), 1);
    }

    #[test]
    fn another_recipe_is_not_answered() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_some());
        assert!(matrix.nearest("m", RECIPE + 1, &QV, 5).unwrap().is_none());
    }

    #[test]
    fn an_empty_vector_is_refused() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, CEILING));
        for _ in 0..2 {
            assert!(matrix.nearest("other", RECIPE, &[], 5).unwrap().is_none());
            matrix.settle();
        }
    }

    #[test]
    fn a_held_matrix_is_dropped_past_the_ceiling_and_another_model_is_built_afresh() {
        let data = tempfile::tempdir().unwrap();
        let (path, conn) = table(&data);
        insert(&conn, 1, 4);
        let matrix = Arc::new(Matrix::new(path, 100 * (16 + 32)));
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        assert_eq!(matrix.held(), 1);
        assert!(matrix.nearest("other", RECIPE, &QV, 5).unwrap().is_none());
        matrix.settle();
        assert_eq!(matrix.held(), 0);
        matrix.nearest("m", RECIPE, &QV, 5).unwrap();
        matrix.settle();
        insert(&conn, 101, 4);
        assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_none());
        assert_eq!(matrix.held(), 0);
    }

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
        assert!(matrix.nearest("m", RECIPE, &QV, 5).unwrap().is_none());
        assert!(!matrix.building.load(Ordering::SeqCst));
    }
}
