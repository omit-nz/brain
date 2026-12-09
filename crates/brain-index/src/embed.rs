//! Note and item embeddings. A batch that fails is retried a text at a time, so one text the model
//! cannot take is marked failed on its own; when every text fails and the embedder also refuses a
//! known-good text, the embedder is blamed and nothing is marked, so the queue resumes once it
//! works again.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use jiff::civil::Date;
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use ll_core::models::bge_small::{BgeSmallProvider, ensure_model};
use ort::environment::GlobalThreadPoolOptions;
use rusqlite::params;

use crate::{Index, db, files};

/// The ONNX Runtime library `ORT_DYLIB_PATH` names, once it is known to load. The ort crate waits
/// forever on a file it cannot load, or on a runtime older than it takes, so a truncated, foreign
/// or non-library file and an old runtime are refused here, by name. Never downloads a runtime.
/// The process's one thread pool is given here, before any model loads, so a caller that checks
/// the runtime first has it.
pub fn runtime() -> anyhow::Result<PathBuf> {
    let ort = PathBuf::from(
        std::env::var_os("ORT_DYLIB_PATH")
            .context("ORT_DYLIB_PATH is not set, so there is no ONNX Runtime")?,
    );
    if !ort.is_file() {
        bail!(
            "ORT_DYLIB_PATH names {}, which is not a file",
            ort.display()
        );
    }
    // SAFETY: loading runs the library's initialisers, which the ort crate runs anyway when it
    // loads the same file; this only learns whether it loads at all.
    let lib = unsafe { libloading::Library::new(&ort) }.with_context(|| {
        format!(
            "ORT_DYLIB_PATH names {}, which cannot be loaded as ONNX Runtime",
            ort.display()
        )
    })?;
    // SAFETY: `OrtGetApiBase` and `GetVersionString` are the two C entry points every ONNX Runtime
    // has, which the ort crate calls the same way.
    let version = unsafe {
        let base = lib
            .get::<unsafe extern "C" fn() -> *const ort::sys::OrtApiBase>(b"OrtGetApiBase")
            .ok()
            .map(|get| get())
            .filter(|base| !base.is_null())
            .with_context(|| {
                format!(
                    "ORT_DYLIB_PATH names {}, which is not ONNX Runtime",
                    ort.display()
                )
            })?;
        std::ffi::CStr::from_ptr(((*base).GetVersionString)()).to_string_lossy()
    };
    // As the ort crate reads it: a runtime older than it takes makes it wait forever.
    let minor = version
        .split('.')
        .nth(1)
        .and_then(|m| m.parse::<u32>().ok());
    if !minor.is_some_and(|minor| minor >= ort::MINOR_VERSION) {
        bail!(
            "ORT_DYLIB_PATH names {}, which reports ONNX Runtime version {version:?}; brain needs 1.{} or newer",
            ort.display(),
            ort::MINOR_VERSION
        );
    }
    share_threads()?;
    Ok(ort)
}

/// The bge-small provider over the ONNX Runtime brain ships. A debug build given
/// `BRAIN_TEST_EMBEDDER` gets the hash embedder instead, so a test can drive the commands that
/// embed without a model download, and one that always fails when it says `fails`; release builds
/// never read it.
pub fn load() -> anyhow::Result<Box<dyn EmbeddingProvider>> {
    if cfg!(debug_assertions)
        && let Some(asked) = std::env::var_os("BRAIN_TEST_EMBEDDER")
    {
        // Wide enough that unrelated texts land far apart, as a real model's do.
        let dim = if asked == "fails" { 0 } else { 256 };
        return Ok(Box::new(HashEmbedder::new(dim)));
    }
    runtime()?;
    let (model, tokenizer) = ensure_model()?;
    Ok(Box::new(BgeSmallProvider::from_files(&model, &tokenizer)?))
}

/// The ONNX Runtime threads all of a process's models share, so a process that searches beside
/// others does not take the whole machine.
const THREADS: usize = 4;

/// Gives this process one ONNX Runtime pool of `THREADS`, whose idle threads sleep. Left to
/// itself a model gets a thread a core, spinning between pieces of work, which cost a search
/// several times the CPU and made it no quicker. Counts only before the first model loads.
fn share_threads() -> anyhow::Result<()> {
    let pool = GlobalThreadPoolOptions::default()
        .with_intra_threads(THREADS)?
        .with_spin_control(false)?;
    // `false` is a later call, with the pool already given.
    ort::init().with_global_thread_pool(pool).commit();
    Ok(())
}

/// A text every working embedder takes, used to tell a failing embedder from failing notes.
const KNOWN_GOOD: &str = "brain";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Embedded {
    pub done: usize,
    pub failed: usize,
    pub pending: usize,
    /// Why embedding stopped, when the embedder failed on every note it was given.
    pub stopped: Option<String>,
}

/// A deterministic embedder from word hashes, for tests that need vectors without a model.
pub struct HashEmbedder {
    pub dim: usize,
    config: ModelConfig,
}

impl HashEmbedder {
    pub fn new(dim: usize) -> HashEmbedder {
        HashEmbedder {
            dim,
            config: ModelConfig::new("hash".into(), dim, usize::MAX),
        }
    }
}

impl EmbeddingProvider for HashEmbedder {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        anyhow::ensure!(self.dim > 0, "an embedder of no dimensions");
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; self.dim];
                for word in t
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                {
                    // FNV-1a, so the vectors are the same on every platform and Rust version.
                    let h = word
                        .to_lowercase()
                        .bytes()
                        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
                        });
                    v[(h % self.dim as u64) as usize] += 1.0;
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                v
            })
            .collect())
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

/// How a note's text becomes what a model is given: `input`'s shape. A vector is kept by the hash
/// of that text, under this number, so a change to `input` raises it and every note is pending.
pub const RECIPE: i64 = 1;

/// The note's embedded text: title, tags, then the whole body. The model's tokenizer truncates by
/// tokens; nothing here cuts bytes.
pub(crate) fn input(title: &str, tags: &str, body: &str) -> String {
    format!("{title}\n{tags}\n{body}")
}

fn embed(provider: &dyn EmbeddingProvider, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
    let vecs = provider.embed_documents(texts)?;
    if vecs.len() != texts.len() {
        bail!("{} vectors for {} texts", vecs.len(), texts.len());
    }
    Ok(vecs)
}

/// How many tokens `text` is to the embedding model's tokenizer, without the special tokens and
/// with the file's own truncation off, so a long text counts in full.
pub type TokenCount = Box<dyn Fn(&str) -> usize + Send + Sync>;

pub fn token_counter(tokenizer: &Path) -> anyhow::Result<TokenCount> {
    let mut tokenizer = tokenizers::Tokenizer::from_file(tokenizer)
        .map_err(|e| anyhow::anyhow!("reading the tokenizer: {e}"))?;
    tokenizer
        .with_truncation(None)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .with_padding(None);
    // A text the tokenizer refuses counts as too long to serve.
    Ok(Box::new(move |text| {
        tokenizer
            .encode(text, false)
            .map_or(usize::MAX, |e| e.get_ids().len())
    }))
}

/// `token_counter` over the embedding model's own tokenizer file.
pub fn tokens() -> anyhow::Result<TokenCount> {
    token_counter(&ensure_model()?.1)
}

/// A text that is owed a vector, and the row it is owed to.
struct Pending {
    hash: Vec<u8>,
    text: String,
    owner: Owner,
}

enum Owner {
    Note { id: i64, path: String },
    Item { key: String },
}

impl Index {
    /// After a pass, takes over the vectors of `model` that the index in the data folder `data`
    /// holds for text some note here holds, so what did not change is not embedded again. A
    /// vector for text no note holds is left behind. Returns how many it took.
    pub fn take_vectors(&mut self, data: &Path, model: &str) -> anyhow::Result<usize> {
        let Some(from) = db::open_read_only(&data.join(files::INDEX))? else {
            return Ok(0);
        };
        let rows: Vec<(Vec<u8>, Vec<u8>, String)> = from
            .prepare("SELECT text_hash, data, used FROM vectors WHERE model = ?1 AND recipe = ?2")?
            .query_map(params![model, RECIPE], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        let tx = self.conn.transaction()?;
        let mut taken = 0;
        for (hash, vector, used) in rows {
            taken += tx.execute(
                "INSERT INTO vectors(model, recipe, text_hash, data, used)
                 SELECT ?1, ?2, ?3, ?4, ?5
                 WHERE EXISTS (SELECT 1 FROM notes WHERE text_hash = ?3)
                 ON CONFLICT DO NOTHING",
                params![model, RECIPE, hash, vector, used],
            )?;
        }
        tx.execute(
            "INSERT INTO meta(key, value) VALUES ('model', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [model],
        )?;
        tx.execute(
            "UPDATE notes SET embedded = 1 WHERE EXISTS (
                 SELECT 1 FROM vectors v
                 WHERE v.model = ?1 AND v.recipe = ?2 AND v.text_hash = notes.text_hash)",
            params![model, RECIPE],
        )?;
        tx.commit()?;
        Ok(taken)
    }

    /// Embeds every pending note, the newest first (one with no mtime was saved moments ago).
    /// Each vector made is marked used `today`.
    pub fn embed_pending(
        &mut self,
        provider: &dyn EmbeddingProvider,
        batch: usize,
        today: Date,
    ) -> anyhow::Result<Embedded> {
        self.embed_rounds(provider, batch, usize::MAX, today)
    }

    /// One batch of `embed_pending`, so a long first embed can stop between batches.
    pub fn embed_batch(
        &mut self,
        provider: &dyn EmbeddingProvider,
        batch: usize,
        today: Date,
    ) -> anyhow::Result<Embedded> {
        self.embed_rounds(provider, batch, 1, today)
    }

    /// The next `batch` texts owed a vector: the newest notes first (one with no mtime was saved
    /// moments ago), and items only once no note is left.
    fn pending(&self, batch: usize) -> anyhow::Result<Vec<Pending>> {
        let mut st = self.conn.prepare(
            "SELECT n.id, n.path, n.text_hash, c.title, c.tags, c.body
             FROM notes n JOIN notes_content c USING (id)
             WHERE n.embedded = 0
             ORDER BY n.mtime_ns < 0 DESC, n.mtime_ns DESC, n.id LIMIT ?1",
        )?;
        let notes: Vec<Pending> = st
            .query_map([batch as i64], |r| {
                Ok(Pending {
                    hash: r.get(2)?,
                    text: input(
                        &r.get::<_, String>(3)?,
                        &r.get::<_, String>(4)?,
                        &r.get::<_, String>(5)?,
                    ),
                    owner: Owner::Note {
                        id: r.get(0)?,
                        path: r.get(1)?,
                    },
                })
            })?
            .collect::<Result<_, _>>()?;
        if !notes.is_empty() {
            return Ok(notes);
        }
        let mut st = self.conn.prepare(
            "SELECT key, text_hash, words FROM item_words WHERE embedded = 0 ORDER BY key LIMIT ?1",
        )?;
        let items = st.query_map([batch as i64], |r| {
            Ok(Pending {
                hash: r.get(1)?,
                text: r.get(2)?,
                owner: Owner::Item { key: r.get(0)? },
            })
        })?;
        Ok(items.collect::<Result<_, _>>()?)
    }

    fn embed_rounds(
        &mut self,
        provider: &dyn EmbeddingProvider,
        batch: usize,
        rounds: usize,
        today: Date,
    ) -> anyhow::Result<Embedded> {
        let model = provider.config().model_id.clone();
        let mut out = Embedded::default();
        // Search reads only this model's vectors, so a note or an item with none of its own is
        // pending.
        for table in ["notes", "item_words"] {
            self.conn.execute(
                &format!(
                    "UPDATE {table} SET embedded = 0
                     WHERE embedded = 1 AND NOT EXISTS (
                         SELECT 1 FROM vectors v
                         WHERE v.model = ?1 AND v.recipe = ?2 AND v.text_hash = {table}.text_hash)"
                ),
                params![model, RECIPE],
            )?;
        }
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('model', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&model],
        )?;
        let today = today.to_string();
        for _ in 0..rounds {
            let pending = self.pending(batch)?;
            if pending.is_empty() {
                break;
            }
            let texts: Vec<String> = pending.iter().map(|p| p.text.clone()).collect();
            let results: Vec<Result<Vec<f32>, String>> = match embed(provider, &texts) {
                Ok(vecs) => vecs.into_iter().map(Ok).collect(),
                Err(batch_err) => {
                    let one: Vec<_> = texts
                        .iter()
                        .map(|t| {
                            embed(provider, std::slice::from_ref(t))
                                .map(|mut v| v.remove(0))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .collect();
                    // Every note failing alone says nothing about the embedder by itself (a batch
                    // can hold one note); one it takes a known-good text from is working.
                    if one.iter().all(Result::is_err)
                        && embed(provider, &[KNOWN_GOOD.to_string()]).is_err()
                    {
                        out.stopped = Some(format!("{batch_err:#}"));
                        break;
                    }
                    one
                }
            };
            let tx = self.conn.transaction()?;
            for (Pending { hash, owner, .. }, result) in pending.iter().zip(results) {
                match result {
                    Ok(v) => {
                        let data: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                        tx.execute(
                            "INSERT INTO vectors(model, recipe, text_hash, data, used)
                             VALUES (?1, ?2, ?3, ?4, ?5)
                             ON CONFLICT(model, recipe, text_hash)
                             DO UPDATE SET data = excluded.data, used = excluded.used",
                            params![model, RECIPE, hash, data, today],
                        )?;
                        match owner {
                            Owner::Note { path, .. } => {
                                tx.execute(
                                    "UPDATE notes SET embedded = 1 WHERE text_hash = ?1",
                                    [hash],
                                )?;
                                tx.execute("DELETE FROM skipped WHERE path = ?1", [path])?;
                            }
                            Owner::Item { .. } => {
                                tx.execute(
                                    "UPDATE item_words SET embedded = 1 WHERE text_hash = ?1",
                                    [hash],
                                )?;
                            }
                        }
                        out.done += 1;
                    }
                    Err(why) => {
                        match owner {
                            Owner::Note { id, path } => {
                                tx.execute("UPDATE notes SET embedded = -1 WHERE id = ?1", [id])?;
                                tx.execute(
                                    "INSERT INTO skipped(path, why) VALUES (?1, ?2)
                                     ON CONFLICT(path) DO UPDATE SET why = excluded.why",
                                    params![path, format!("embedding failed: {why}")],
                                )?;
                            }
                            // An item's key is not said: `skipped` is what status counts.
                            Owner::Item { key } => {
                                tx.execute(
                                    "UPDATE item_words SET embedded = -1 WHERE key = ?1",
                                    [key],
                                )?;
                            }
                        }
                        out.failed += 1;
                    }
                }
            }
            tx.commit()?;
        }
        out.pending = self.conn.query_row(
            "SELECT (SELECT count(*) FROM notes WHERE embedded = 0)
                  + (SELECT count(*) FROM item_words WHERE embedded = 0)",
            [],
            |r| r.get::<_, i64>(0),
        )? as usize;
        Ok(out)
    }
}
