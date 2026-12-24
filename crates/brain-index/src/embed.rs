//! Note embeddings. A batch that fails is retried a note at a time, so one note the model cannot
//! take is marked failed on its own; when every note fails and the embedder also refuses a
//! known-good text, the embedder is blamed and nothing is marked, so the queue resumes once it
//! works again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, anyhow, bail};
use jiff::civil::Date;
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use ll_core::models::bge_small::{BgeSmallProvider, ensure_model};
use ort::environment::GlobalThreadPoolOptions;
use ort::session::Session;
use ort::session::builder::SessionBuilder;
use ort::value::Tensor;
use rusqlite::OptionalExtension;
use rusqlite::params;
use tokenizers::{Tokenizer, TruncationParams};

use crate::{Index, db, files, rerank};

static RUNTIME_LOADED: AtomicBool = AtomicBool::new(false);

/// Whether this process has loaded ONNX Runtime, so a test or guard can say a caller that should
/// have asked another process did not.
pub fn runtime_loaded() -> bool {
    RUNTIME_LOADED.load(Ordering::Relaxed)
}

/// The ONNX Runtime library `ORT_DYLIB_PATH` names, once it is known to load. The ort crate waits
/// forever on a file it cannot load, or on a runtime older than it takes, so a truncated, foreign
/// or non-library file and an old runtime are refused here, by name. Never downloads a runtime.
/// The process's one environment is set here, before any model loads, so a caller that checks
/// the runtime first has it.
pub fn runtime() -> anyhow::Result<PathBuf> {
    runtime_at(PathBuf::from(std::env::var_os("ORT_DYLIB_PATH").context(
        "ORT_DYLIB_PATH is not set, so there is no ONNX Runtime",
    )?))
}

fn runtime_at(ort: PathBuf) -> anyhow::Result<PathBuf> {
    // The ort crate reads the variable as a String and, when it cannot, loads by bare name, which
    // on Windows finds System32's older runtime.
    if ort.to_str().is_none() {
        bail!(
            "ORT_DYLIB_PATH names {}, which is not Unicode, so ONNX Runtime cannot be loaded from it",
            ort.display()
        );
    }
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
    // As the ort crate reads it: a runtime older than it takes makes it wait forever. From 1.29
    // the runtime sends telemetry over HTTPS while its environment is made, before brain can ask
    // it not to.
    let mut numbers = version.split('.').map(|n| n.parse::<u32>().ok());
    let taken = matches!(
        (numbers.next().flatten(), numbers.next().flatten()),
        (Some(1), Some(ort::MINOR_VERSION..=28))
    );
    if !taken {
        bail!(
            "ORT_DYLIB_PATH names {}, which reports ONNX Runtime version {version:?}; brain takes 1.{} to 1.28, since a newer one sends telemetry before brain can turn it off",
            ort.display(),
            ort::MINOR_VERSION
        );
    }
    set_environment()?;
    RUNTIME_LOADED.store(true, Ordering::Relaxed);
    Ok(ort)
}

/// Loads for good the DirectML.dll staged beside `ort`. ONNX Runtime loads that name only when the
/// DirectML provider is first used, and Windows would answer it from System32, never from the
/// runtime's own folder, unless a library of that name is loaded already. An error is a reason not
/// to use the provider, and nothing more: the runtime runs on the CPU without it.
pub(crate) fn load_directml(ort: &Path) -> anyhow::Result<()> {
    let staged = ort.with_file_name("DirectML.dll");
    // SAFETY: the library brain ships for ONNX Runtime to load; this only loads it first.
    let lib = unsafe { libloading::Library::new(&staged) }
        .with_context(|| format!("{} cannot be loaded", staged.display()))?;
    std::mem::forget(lib);
    Ok(())
}

/// The model that embeds, and the bytes ll-core pins for it.
/// As wide as the real model, which a client of the daemon expects of what it is sent.
const TEST_DIM: usize = 384;

pub const EMBED_MODEL_FINGERPRINT: &str = "bge-small-en-v1.5:int8:6c9c6101";

/// The bge-small provider over the ONNX Runtime brain ships. A debug build given
/// `BRAIN_TEST_EMBEDDER` gets the hash embedder instead, so a test can drive the commands that
/// embed without a model download, and one that always fails when it says `fails`; release builds
/// never read it.
pub fn load() -> anyhow::Result<Box<dyn EmbeddingProvider>> {
    if cfg!(debug_assertions)
        && let Some(asked) = std::env::var_os("BRAIN_TEST_EMBEDDER")
    {
        let dim = if asked == "fails" { 0 } else { TEST_DIM };
        return Ok(Box::new(HashEmbedder::new(dim)));
    }
    runtime()?;
    let (model, tokenizer) = ensure_model()?;
    Ok(Box::new(BgeSmallProvider::from_files(&model, &tokenizer)?))
}

/// The model config whose vectors this process reads and writes: the hash embedder's under a
/// debug build given `BRAIN_TEST_EMBEDDER`, else bge-small's.
pub fn model_config() -> ModelConfig {
    if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_EMBEDDER").is_some() {
        return HashEmbedder::new(TEST_DIM).config().clone();
    }
    ll_core::models::bge_small::config()
}

/// The ONNX Runtime threads all of a process's models share, so a process that searches beside
/// others does not take the whole machine.
const THREADS: usize = 4;

/// Sets this process's ONNX Runtime environment, which counts only before the first model loads.
/// It asks for no telemetry: Microsoft's Windows builds report unless asked not to. There it is
/// only a request: a start event may still
/// be logged, and a Windows trace session that enables or updates the provider switches reporting
/// back on. It also gives the process one pool of `THREADS`, whose idle threads sleep. Left to
/// itself a model gets a thread a core, spinning between pieces of work, which cost a search
/// several times the CPU and made it no quicker.
fn set_environment() -> anyhow::Result<()> {
    let pool = GlobalThreadPoolOptions::default()
        .with_intra_threads(THREADS)?
        .with_spin_control(false)?;
    // `false` is a later call, with the environment already set.
    ort::init()
        .with_telemetry(false)
        .with_global_thread_pool(pool)
        .commit();
    Ok(())
}

/// How much of a note's text a model is given. A tokenizer reads all it gets before it cuts to the
/// model's window, at a cost in memory far above the text's size. This is over a hundred bytes a
/// token of a 512 token window, so what is cut off is past it, unless the text runs to more bytes a
/// token than that, as symbols and long unspaced runs can.
pub(crate) const READ_BYTES: usize = 64 * 1024;

/// The part of `text` a model is given.
pub(crate) fn read_part(text: &str) -> &str {
    &text[..text.floor_char_boundary(READ_BYTES)]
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

/// The most tokens one run of the model holds, counting every text as long as the longest, which
/// it is padded to. A run's memory grows with this, however many texts make it up.
const RUN_TOKENS: usize = 2048;

fn embed(provider: &dyn EmbeddingProvider, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
    let mut vecs = Vec::with_capacity(texts.len());
    let mut rest = texts;
    while !rest.is_empty() {
        // A token takes at least a byte, so the bytes and the two marks bound the tokens.
        let mut longest = 0;
        let fit = rest
            .iter()
            .zip(1..)
            .take_while(|(text, n)| {
                longest = longest.max((text.len() + 2).min(provider.config().max_tokens));
                n * longest <= RUN_TOKENS
            })
            .count();
        let (run, after) = rest.split_at(fit.max(1));
        vecs.extend(provider.embed_documents(run)?);
        rest = after;
    }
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

/// The notes a round embeds next, the newest first, and how many wait. Each reads the pending
/// notes by `notes_pending`.
#[doc(hidden)]
pub const PENDING_SQL: &str = "SELECT n.id, n.path, n.text_hash, c.title, c.tags, c.body
     FROM notes n JOIN notes_content c USING (id)
     WHERE n.embedded = 0
     ORDER BY n.mtime_ns < 0 DESC, n.mtime_ns DESC, n.id LIMIT ?1";
#[doc(hidden)]
pub const PENDING_COUNT_SQL: &str = "SELECT count(*) FROM notes WHERE embedded = 0";

impl Index {
    /// After a pass, takes over the vectors of `model` that the index in the data folder `data`
    /// holds for text some note here holds, so what did not change is not embedded again. A
    /// vector for text no note holds is left behind. Returns how many it took.
    pub fn take_vectors(&mut self, data: &Path, model: &str) -> anyhow::Result<usize> {
        self.take_vectors_from(&data.join(files::CACHE), model)
    }

    /// `take_vectors`, from the database at `db_path`. One that holds no vectors gives none.
    pub(crate) fn take_vectors_from(
        &mut self,
        db_path: &Path,
        model: &str,
    ) -> anyhow::Result<usize> {
        let Some(from) = db::open_read_only(db_path)? else {
            return Ok(0);
        };
        if !db::has_table(&from, "vectors")? {
            return Ok(0);
        }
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

    fn embed_rounds(
        &mut self,
        provider: &dyn EmbeddingProvider,
        batch: usize,
        rounds: usize,
        today: Date,
    ) -> anyhow::Result<Embedded> {
        let model = provider.config().model_id.clone();
        let mut out = Embedded::default();
        // Search reads only this model's vectors, so a note with none of its own is pending. No
        // vector is ever deleted and `index_row` flags a note by looking for one, so only a new
        // model or recipe can leave a note marked done without it: the sweep over every note runs
        // then and at no other time.
        let made = format!("{model}/{RECIPE}");
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'embedded_for'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_ref() != Some(&made) {
            let tx = self.conn.transaction()?;
            tx.execute(
                "UPDATE notes SET embedded = 0
                 WHERE embedded = 1 AND NOT EXISTS (
                     SELECT 1 FROM vectors v
                     WHERE v.model = ?1 AND v.recipe = ?2 AND v.text_hash = notes.text_hash)",
                params![model, RECIPE],
            )?;
            tx.execute(
                "INSERT INTO meta(key, value) VALUES ('embedded_for', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [&made],
            )?;
            // `index_row` flags by `model`, so it moves with `embedded_for` or not at all.
            tx.execute(
                "INSERT INTO meta(key, value) VALUES ('model', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [&model],
            )?;
            tx.commit()?;
        }
        let today = today.to_string();
        for _ in 0..rounds {
            let pending: Vec<(i64, String, Vec<u8>, String)> = {
                let mut st = self.conn.prepare(PENDING_SQL)?;
                st.query_map([batch as i64], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        input(
                            &r.get::<_, String>(3)?,
                            &r.get::<_, String>(4)?,
                            &r.get::<_, String>(5)?,
                        ),
                    ))
                })?
                .collect::<Result<_, _>>()?
            };
            if pending.is_empty() {
                break;
            }
            let texts: Vec<String> = pending
                .iter()
                .map(|(_, _, _, t)| read_part(t).to_string())
                .collect();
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
            for ((id, path, text_hash, _), result) in pending.iter().zip(results) {
                match result {
                    Ok(v) => {
                        let data: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                        tx.execute(
                            "INSERT INTO vectors(model, recipe, text_hash, data, used)
                             VALUES (?1, ?2, ?3, ?4, ?5)
                             ON CONFLICT(model, recipe, text_hash)
                             DO UPDATE SET data = excluded.data, used = excluded.used",
                            params![model, RECIPE, text_hash, data, today],
                        )?;
                        tx.execute(
                            "UPDATE notes SET embedded = 1 WHERE text_hash = ?1",
                            [text_hash],
                        )?;
                        tx.execute("DELETE FROM skipped WHERE path = ?1", [path])?;
                        out.done += 1;
                    }
                    Err(why) => {
                        tx.execute("UPDATE notes SET embedded = -1 WHERE id = ?1", [id])?;
                        tx.execute(
                            "INSERT INTO skipped(path, why) VALUES (?1, ?2)
                             ON CONFLICT(path) DO UPDATE SET why = excluded.why",
                            params![path, format!("embedding failed: {why}")],
                        )?;
                        out.failed += 1;
                    }
                }
            }
            tx.commit()?;
        }
        out.pending =
            self.conn
                .query_row(PENDING_COUNT_SQL, [], |r| r.get::<_, i64>(0))? as usize;
        Ok(out)
    }
}

/// bge-small in a session of brain's own, so it can be given a provider: ll-core's holds its
/// session to the CPU. It reads and pools as ll-core's does, which the vectors in the index need.
pub(crate) struct BgeSession {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    config: ModelConfig,
}

/// What the embedder on DirectML is called.
const DIRECTML_EMBEDDER: &str = "directml-gpu";

/// A session builder on DirectML, or why there is none. Asked before the model is looked for, so
/// a computer with no GPU downloads nothing.
pub(crate) fn directml_builder() -> anyhow::Result<SessionBuilder> {
    load_directml(&runtime()?)?;
    Session::builder()?
        .with_memory_pattern(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_parallel_execution(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_execution_providers([rerank::directml().error_on_failure()])
        .map_err(|e| rerank::unregistered(DIRECTML_EMBEDDER, e))
}

/// bge-small on DirectML from `builder`: the same file the CPU runs, since the index holds that
/// file's vectors.
pub(crate) fn on_directml(
    builder: SessionBuilder,
    model: &Path,
    tokenizer: &Path,
) -> anyhow::Result<(Arc<dyn EmbeddingProvider>, &'static str)> {
    let session = BgeSession::new(builder, model, tokenizer)?;
    Ok((Arc::new(session), DIRECTML_EMBEDDER))
}

impl BgeSession {
    fn new(builder: SessionBuilder, model: &Path, tokenizer: &Path) -> anyhow::Result<BgeSession> {
        let session = { builder }
            .commit_from_file(model)
            .map_err(|e| anyhow!("making the embedding session: {e}"))?;
        let config = ll_core::models::bge_small::config();
        let mut tokenizer = Tokenizer::from_file(tokenizer)
            .map_err(|e| anyhow!("reading the embedder's tokenizer: {e}"))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: config.max_tokens,
                ..Default::default()
            }))
            .map_err(|e| anyhow!("{e}"))?
            .with_padding(None);
        Ok(BgeSession {
            session: Mutex::new(session),
            tokenizer,
            config,
        })
    }
}

impl EmbeddingProvider for BgeSession {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let encodings = self
            .tokenizer
            .encode_batch(texts.to_vec(), true)
            .map_err(|e| anyhow!("{e}"))?;
        let width = encodings.iter().map(|e| e.len()).max().unwrap_or(0);
        // Each text's row, filled out with zeros to the longest.
        let rows = |of: fn(&tokenizers::Encoding) -> &[u32]| {
            let mut flat = vec![0i64; texts.len() * width];
            for (row, encoding) in flat.chunks_mut(width.max(1)).zip(&encodings) {
                for (to, &from) in row.iter_mut().zip(of(encoding)) {
                    *to = i64::from(from);
                }
            }
            Tensor::from_array(([texts.len(), width], flat.into_boxed_slice()))
        };
        let inputs = ort::inputs! {
            "input_ids" => rows(tokenizers::Encoding::get_ids)?,
            "attention_mask" => rows(tokenizers::Encoding::get_attention_mask)?,
            "token_type_ids" => rows(tokenizers::Encoding::get_type_ids)?,
        };
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let outputs = session.run(inputs)?;
        let (_, output) = outputs
            .iter()
            .next()
            .context("the embedding session returned no outputs")?;
        let (shape, data) = output.try_extract_tensor::<f32>()?;
        let dim = self.config.dim;
        if shape.len() != 3 || data.len() != texts.len() * width * dim {
            bail!("expected a [batch, tokens, {dim}] embedding output, got shape {shape:?}");
        }
        Ok(encodings
            .iter()
            .zip(data.chunks(width * dim))
            .map(|(encoding, tokens)| {
                let mut pooled = vec![0f32; dim];
                let held = encoding.len();
                for token in tokens.chunks(dim).take(held) {
                    for (sum, x) in pooled.iter_mut().zip(token) {
                        *sum += x;
                    }
                }
                pooled.iter_mut().for_each(|x| *x /= held as f32);
                let norm = pooled.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    pooled.iter_mut().for_each(|x| *x /= norm);
                }
                pooled
            })
            .collect())
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

#[cfg(test)]
mod bge_tests {
    use super::*;
    use crate::gpu::{SwappableEmbedder, Work, upgrade_embedder};

    /// On the CPU, where both run, brain's session makes ll-core's vectors: one batch of texts of
    /// different lengths, one past the model's window.
    #[test]
    fn a_session_of_our_own_makes_the_vectors_ll_cores_does() {
        crate::embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
        let (model, tokenizer) = ensure_model().unwrap();
        let ours = BgeSession::new(Session::builder().unwrap(), &model, &tokenizer).unwrap();
        let theirs = BgeSmallProvider::from_files(&model, &tokenizer).unwrap();
        let texts = [
            "when is the orchard pruned".to_string(),
            "Prune the orchard in July, while the trees are dormant. ".repeat(80),
            "Zoë signs off the café's invoices on Fridays.".to_string(),
        ];
        let (got, want) = (
            ours.embed_batch(&texts).unwrap(),
            theirs.embed_batch(&texts).unwrap(),
        );
        assert_eq!(got.len(), want.len());
        for (got, want) in got.iter().zip(&want) {
            assert_eq!(got.len(), want.len());
            let apart = got
                .iter()
                .zip(want)
                .map(|(g, w)| (g - w).abs())
                .fold(0f32, f32::max);
            assert!(apart < 1e-5, "{apart}");
        }
        assert!(ours.embed_batch(&[]).unwrap().is_empty());
    }

    /// The daemon's own load, on the CPU here: it passes the trial against the CPU embedder, and
    /// is what `brain status` then names, with no batch size as the reranker's label has.
    #[test]
    fn the_session_the_daemon_loads_is_swapped_in_and_named_for_directml() {
        crate::embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
        let (model, tokenizer) = ensure_model().unwrap();
        let slot = SwappableEmbedder::new(Arc::from(load().unwrap()));
        let root = tempfile::tempdir().unwrap();
        let alike = |work: Work| {
            work()?;
            Ok(std::time::Duration::from_millis(5))
        };
        upgrade_embedder(&slot, &root.path().join("directml"), alike, || {
            on_directml(Session::builder()?, &model, &tokenizer)
        })
        .unwrap();
        assert_eq!(slot.backend(), "directml-gpu");
    }
}

#[cfg(test)]
mod directml_tests {
    use std::path::Path;

    use brain_platform::fs::{Privacy, write_atomic};

    #[test]
    fn a_runtime_path_ort_would_read_as_unset_is_refused() {
        let refused = super::runtime_at(brain_platform::not_unicode().into()).unwrap_err();
        assert!(
            format!("{refused:#}").contains("not Unicode"),
            "{refused:#}"
        );
    }

    /// DirectML is optional: a DLL that will not load costs the GPU and nothing else, so only the
    /// DirectML load asks for it and `runtime`, which every model goes through, never does.
    #[test]
    fn only_the_directml_load_needs_the_staged_directml() {
        let dir = tempfile::tempdir().unwrap();
        let ort = dir.path().join("onnxruntime.dll");
        let absent = super::load_directml(&ort).unwrap_err();
        assert!(format!("{absent:#}").contains("DirectML.dll"), "{absent:#}");
        write_atomic(
            dir.path(),
            Path::new("DirectML.dll"),
            b"not a library",
            Privacy::Normal,
        )
        .unwrap();
        let broken = super::load_directml(&ort).unwrap_err();
        assert!(format!("{broken:#}").contains("DirectML.dll"), "{broken:#}");
        let real = std::env::var_os("ORT_DYLIB_PATH").expect("ORT_DYLIB_PATH names ONNX Runtime");
        write_atomic(
            dir.path(),
            Path::new("onnxruntime.dll"),
            &std::fs::read(real).unwrap(),
            Privacy::Normal,
        )
        .unwrap();
        super::runtime_at(ort).unwrap();
    }
}
