//! The cross-encoder that judges what a search ranked: ms-marco MiniLM, compiled in, and run on
//! threads that live as long as the process, each with a session of its own.

use std::num::NonZeroUsize;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::thread;

use anyhow::{Context, anyhow, ensure};
use brain_platform::Gpu;
use brain_platform::fs::create_dir_private;
use ort::ep;
use ort::session::Session;
use ort::session::builder::PrepackedWeights;
use ort::value::Tensor;
use tokenizers::{PaddingParams, PaddingStrategy, Tokenizer, TruncationParams};

use crate::embed::{self, read_part};

const MODEL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/reranker.onnx"));
const TOKENIZER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/reranker_tokenizer.json"));

/// A GPU session is made for one shape: a pair at a time, padded to the model's whole window.
const GPU_SEQ: usize = 512;

/// The model that scores, and the pinned bytes it is.
pub const RERANK_MODEL_FINGERPRINT: &str = "ms-marco-MiniLM-L-6-v2:int8:e9d8ebf8";

/// How many pairs are scored at once, on a computer with as many cores.
pub const DEFAULT_WORKERS: usize = 4;

pub trait Reranker: Send + Sync {
    /// Scores each of `passages` against `query`, in the order given. A passage is `None` only
    /// when it failed on its own.
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>>;

    fn fingerprint(&self) -> &str;

    /// What scores: the CPU unless the reranker says otherwise.
    fn backend(&self) -> String {
        "cpu".into()
    }
}

/// Builds the reranker a swapped-in one falls back to.
pub type Rebuild = Box<dyn Fn() -> anyhow::Result<Arc<dyn Reranker>> + Send + Sync>;

/// A reranker that is replaced while calls run. A call takes the reranker it finds and scores on
/// it after the lock is let go, so a swap waits on no search, and a reranker swapped out is
/// dropped when its last call is done: nothing else holds the first. A swapped-in one that fails or
/// panics on a call, scores no pair of it, or scores one as no finite number, is taken out at once
/// and `rebuild` makes the first again, once however many calls failed together, so a search is never left unscored by a swap. `fingerprint`
/// is the first reranker's for good: the host answers a client by it, and every backend of one
/// model is the same model to a client.
pub struct Swappable {
    /// The reranker, and whether a swap put it there, which may fail; the rebuilt first may not.
    slot: RwLock<(Arc<dyn Reranker>, bool)>,
    rebuild: Rebuild,
    rebuilding: Mutex<()>,
    fingerprint: String,
}

impl Swappable {
    pub fn new(first: Arc<dyn Reranker>, rebuild: Rebuild) -> Swappable {
        Swappable {
            fingerprint: first.fingerprint().to_string(),
            slot: RwLock::new((first, false)),
            rebuild,
            rebuilding: Mutex::new(()),
        }
    }

    /// Scores go to `next` from the next call on.
    pub fn swap(&self, next: Arc<dyn Reranker>) {
        let old = {
            let mut slot = self.slot.write().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *slot, (next, true))
        };
        drop(old);
    }

    /// The reranker and whether it may fail, read together so a call never pairs one with the
    /// other's answer.
    fn current(&self) -> (Arc<dyn Reranker>, bool) {
        let slot = self.slot.read().unwrap_or_else(PoisonError::into_inner);
        (Arc::clone(&slot.0), slot.1)
    }

    /// What scores in place of `failed`: the first, made again unless a call before this one did.
    /// A first that cannot be made again leaves `failed` where it is, no longer expected to fall
    /// back, so the next call fails on its own and no later one loads the model again.
    fn put_back(&self, failed: &Arc<dyn Reranker>) -> anyhow::Result<Arc<dyn Reranker>> {
        let _one = self
            .rebuilding
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (now, _) = self.current();
        if !Arc::ptr_eq(&now, failed) {
            return Ok(now);
        }
        eprintln!(
            "reranking is back on the CPU: the {} reranker failed a search",
            failed.backend()
        );
        match (self.rebuild)() {
            Ok(first) => Ok(self.put_if(failed, first)),
            Err(e) => {
                self.put_if(failed, Arc::clone(failed));
                Err(e)
            }
        }
    }

    /// Puts `next`, which may not fail, where `failed` is; where a swap came meanwhile, that one
    /// stays and is returned.
    fn put_if(&self, failed: &Arc<dyn Reranker>, next: Arc<dyn Reranker>) -> Arc<dyn Reranker> {
        let (old, now) = {
            let mut slot = self.slot.write().unwrap_or_else(PoisonError::into_inner);
            if Arc::ptr_eq(&slot.0, failed) {
                let old = std::mem::replace(&mut *slot, (Arc::clone(&next), false)).0;
                (old, next)
            } else {
                (next, Arc::clone(&slot.0))
            }
        };
        drop(old);
        now
    }
}

impl Reranker for Swappable {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        let (current, swapped_in) = self.current();
        if !swapped_in {
            return current.score(query, passages);
        }
        match panic::catch_unwind(AssertUnwindSafe(|| current.score(query, passages))) {
            Ok(Ok(scores))
                if passages.is_empty()
                    || scores.iter().any(Option::is_some)
                        && scores.iter().flatten().all(|score| score.is_finite()) =>
            {
                Ok(scores)
            }
            _ => self.put_back(&current)?.score(query, passages),
        }
    }

    fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    fn backend(&self) -> String {
        self.current().0.backend()
    }
}

/// The place and score of each passage that was scored, best first; equals keep their order.
pub fn best_first(scores: impl IntoIterator<Item = Option<f64>>) -> Vec<(usize, f64)> {
    let mut order: Vec<(usize, f64)> = scores
        .into_iter()
        .enumerate()
        .filter_map(|(at, score)| Some((at, score?)))
        .collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1));
    order
}

/// Threads that each score one pair at a time, taking the next pair not yet taken, so a long pair
/// holds up no other. A call's pairs are all taken before the next call's.
struct Pool {
    threads: Vec<Sender<Arc<Call>>>,
}

struct Call {
    query: String,
    passages: Vec<String>,
    next: AtomicUsize,
    scored: Sender<(usize, Option<f64>)>,
}

impl Pool {
    /// A thread for each of `scorers`.
    fn new<S>(scorers: impl IntoIterator<Item = S>) -> std::io::Result<Pool>
    where
        S: FnMut(&str, &str) -> Option<f64> + Send + 'static,
    {
        let threads = scorers
            .into_iter()
            .map(|mut score| {
                let (send, calls) = mpsc::channel::<Arc<Call>>();
                thread::Builder::new()
                    .name("rerank".into())
                    .spawn(move || {
                        for call in calls {
                            loop {
                                let at = call.next.fetch_add(1, Ordering::Relaxed);
                                let Some(passage) = call.passages.get(at) else {
                                    break;
                                };
                                // A panic costs its own pair, not the thread and every pair
                                // after it.
                                let score = panic::catch_unwind(AssertUnwindSafe(|| {
                                    score(&call.query, read_part(passage))
                                }))
                                .ok()
                                .flatten();
                                // Nothing hears it only when the caller has already given up.
                                let _ = call.scored.send((at, score));
                            }
                        }
                    })?;
                Ok(send)
            })
            .collect::<std::io::Result<_>>()?;
        Ok(Pool { threads })
    }

    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        let (scored, results) = mpsc::channel();
        let call = Arc::new(Call {
            query: read_part(query).to_string(),
            passages: passages.to_vec(),
            next: AtomicUsize::new(0),
            scored,
        });
        for thread in &self.threads {
            let _ = thread.send(Arc::clone(&call));
        }
        drop(call);
        let mut scores = vec![None; passages.len()];
        let mut left = passages.len();
        // No further than the last pair: a thread busy with another call has nothing to add.
        for (at, score) in results.iter().take(passages.len()) {
            scores[at] = score;
            left -= 1;
        }
        ensure!(
            left == 0,
            "a reranker thread stopped before its pair was scored"
        );
        Ok(scores)
    }
}

/// The cross-encoder in this process.
pub struct LocalReranker {
    pool: Pool,
}

impl LocalReranker {
    /// Loads `workers` sessions, each on a thread of its own. Needs ONNX Runtime.
    pub fn load(workers: usize) -> anyhow::Result<LocalReranker> {
        // Refuses a library ort would wait on for ever, and gives the process its shared pool
        // before this first model can, so the embedder has it whichever of the two loads first.
        embed::runtime()?;
        let tokenizer = Arc::new(tokenizer(TOKENIZER)?);
        // Held once between the sessions, which would else each keep their own.
        let weights = PrepackedWeights::new();
        let scorers = (0..workers)
            .map(|_| {
                let mut session = session(&weights)?;
                let tokenizer = Arc::clone(&tokenizer);
                Ok(move |query: &str, passage: &str| {
                    score_pair(&mut session, &tokenizer, query, passage)
                })
            })
            .collect::<ort::Result<Vec<_>>>()?;
        Ok(LocalReranker {
            pool: Pool::new(scorers)?,
        })
    }
}

impl Reranker for LocalReranker {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        self.pool.score(query, passages)
    }

    fn fingerprint(&self) -> &str {
        RERANK_MODEL_FINGERPRINT
    }
}

const DIRECTML_BACKEND: &str = "directml-gpu(b1)";

/// DirectML on a GPU, and of two the faster.
pub(crate) fn directml() -> ep::ExecutionProviderDispatch {
    ep::DirectML::default()
        .with_device_filter(ep::directml::DeviceFilter::Gpu)
        .with_performance_preference(ep::directml::PerformancePreference::HighPerformance)
        .build()
}

pub(crate) fn unregistered(backend: &str, e: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("registering {backend}: {e}")
}

/// The reranker on a GPU.
pub struct GpuReranker {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    backend: &'static str,
}

impl GpuReranker {
    /// Fails where `gpu` is known to be out of reach before there is a model to load, so nothing
    /// is downloaded for it: DirectML looks for its device when it is registered. Core ML says
    /// nothing until it compiles.
    pub fn reachable(gpu: Gpu) -> anyhow::Result<()> {
        if gpu == Gpu::DirectMl {
            embed::load_directml(&embed::runtime()?)?;
            Session::builder()?
                .with_execution_providers([directml().error_on_failure()])
                .map_err(|e| unregistered(DIRECTML_BACKEND, e))?;
        }
        Ok(())
    }

    /// Loads `model` on `gpu`, or fails where there is no GPU that takes it: ort would otherwise
    /// make the session on the CPU and say nothing. Core ML keeps its compile in `cache`.
    pub fn load(gpu: Gpu, model: &Path, cache: &Path) -> anyhow::Result<GpuReranker> {
        let ort = embed::runtime()?;
        let builder = Session::builder()?;
        let (builder, provider, backend) = match gpu {
            Gpu::CoreMl => {
                create_dir_private(cache).with_context(|| format!("making {}", cache.display()))?;
                let provider = ep::CoreML::default()
                    .with_model_format(ep::coreml::ModelFormat::MLProgram)
                    .with_compute_units(ep::coreml::ComputeUnits::CPUAndGPU)
                    .with_static_input_shapes(true)
                    .with_model_cache_dir(cache.to_string_lossy())
                    .build();
                (builder, provider, "coreml-gpu(b1)")
            }
            // DirectML takes no memory pattern and no parallel execution.
            Gpu::DirectMl => {
                embed::load_directml(&ort)?;
                let builder = builder
                    .with_memory_pattern(false)
                    .map_err(|e| anyhow!("{e}"))?
                    .with_parallel_execution(false)
                    .map_err(|e| anyhow!("{e}"))?;
                (builder, directml(), DIRECTML_BACKEND)
            }
        };
        let session = builder
            .with_execution_providers([provider.error_on_failure()])
            .map_err(|e| unregistered(backend, e))?
            .with_dimension_override("batch_size", 1)
            .map_err(|e| anyhow!("{e}"))?
            .with_dimension_override("sequence_length", GPU_SEQ as i64)
            .map_err(|e| anyhow!("{e}"))?
            .commit_from_file(model)
            .with_context(|| format!("{backend}: making the session"))?;
        let mut tokenizer = tokenizer(TOKENIZER)?;
        tokenizer.with_padding(Some(PaddingParams {
            strategy: PaddingStrategy::Fixed(GPU_SEQ),
            ..Default::default()
        }));
        Ok(GpuReranker {
            session: Mutex::new(session),
            tokenizer,
            backend,
        })
    }

    /// `None` for a pair that cannot be read, and an error for a run that fails: a GPU that is
    /// lost says so there, and none of its call is to be trusted.
    fn score_pair(&self, query: &str, passage: &str) -> anyhow::Result<Option<f64>> {
        let row = |ids: &[u32]| {
            let ids: Vec<i64> = ids.iter().map(|&id| i64::from(id)).collect();
            Tensor::from_array(([1, GPU_SEQ], ids.into_boxed_slice())).ok()
        };
        let inputs = || {
            let encoding = self.tokenizer.encode((query, passage), true).ok()?;
            Some(vec![
                ("input_ids", row(encoding.get_ids())?),
                ("attention_mask", row(encoding.get_attention_mask())?),
                ("token_type_ids", row(encoding.get_type_ids())?),
            ])
        };
        let Some(inputs) = inputs() else {
            return Ok(None);
        };
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let outputs = session.run(inputs)?;
        Ok(outputs.iter().next().and_then(|(_, score)| {
            let (_, data) = score.try_extract_tensor::<f32>().ok()?;
            data.first().map(|&score| f64::from(score))
        }))
    }
}

impl Reranker for GpuReranker {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        let query = read_part(query);
        passages
            .iter()
            .map(|passage| self.score_pair(query, read_part(passage)))
            .collect()
    }

    /// The model the CPU pool is, so a client that asked for one is served by the other.
    fn fingerprint(&self) -> &str {
        RERANK_MODEL_FINGERPRINT
    }

    fn backend(&self) -> String {
        self.backend.into()
    }
}

/// Workers for the reranker a daemon holds for every session on the computer: a pool the size of
/// the machine less two cores, between 2 and `HOST_MAX_WORKERS`. `BRAIN_RERANK_WORKERS` asks for
/// another number so it can be measured.
pub fn host_workers() -> usize {
    let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    match std::env::var("BRAIN_RERANK_WORKERS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
    {
        Some(asked) => asked.clamp(1, cores.min(16)),
        None => cores.saturating_sub(2).clamp(2, HOST_MAX_WORKERS),
    }
}

/// The most workers a daemon's pool takes by default.
const HOST_MAX_WORKERS: usize = 12;

/// A deterministic scorer from the words a query and a passage share, for tests that need a
/// reranker without a model: a passage that shares none scores below the floor. Only words of
/// three letters or more count, so a stray "i" or "of" answers nothing.
pub struct WordOverlap;

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(str::to_string)
        .collect()
}

impl Reranker for WordOverlap {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        let asked = words(query);
        Ok(passages
            .iter()
            .map(|passage| {
                let held = words(passage);
                let shared = asked.iter().filter(|w| held.contains(w)).count();
                Some(if shared == 0 {
                    -1.0
                } else {
                    shared as f64 / asked.len() as f64
                })
            })
            .collect())
    }

    fn fingerprint(&self) -> &str {
        RERANK_MODEL_FINGERPRINT
    }
}

/// This process's reranker, loaded when first asked for. A load that fails is tried again on the
/// next call, since a long-lived server can run short of memory or threads for a moment.
pub fn local() -> anyhow::Result<&'static LocalReranker> {
    static LOCAL: OnceLock<LocalReranker> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    once(&LOCAL, &LOADING, || {
        let asked = std::env::var("BRAIN_RERANK_WORKERS").ok();
        let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
        LocalReranker::load(workers(asked.as_deref(), cores))
    })
}

/// What `held` holds, loaded by the first caller while the others wait for it. A failed load
/// leaves it empty.
fn once<'a, T>(
    held: &'a OnceLock<T>,
    loading: &Mutex<()>,
    load: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<&'a T> {
    let _one = loading.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(value) = held.get() {
        return Ok(value);
    }
    let value = load()?;
    Ok(held.get_or_init(|| value))
}

/// `DEFAULT_WORKERS`, or the number `BRAIN_RERANK_WORKERS` asks for so it can be measured: one a
/// core at most, and never more than 16.
fn workers(asked: Option<&str>, cores: usize) -> usize {
    asked
        .and_then(|n| n.parse().ok())
        .unwrap_or(DEFAULT_WORKERS)
        .clamp(1, cores.min(16))
}

fn tokenizer(bytes: &[u8]) -> anyhow::Result<Tokenizer> {
    let mut tokenizer = Tokenizer::from_bytes(bytes)
        .map_err(|e| anyhow!("reading the reranker's tokenizer: {e}"))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: 512,
            ..Default::default()
        }))
        .map_err(|e| anyhow!("{e}"))?;
    // One pair a run: a tokenizer file that pads would change what the model scores.
    tokenizer.with_padding(None);
    Ok(tokenizer)
}

/// A session that scores on the thread that runs it: not on the process's pool, which would hold
/// every session to that pool's threads, and with no threads of its own to spin. No memory
/// pattern: pairs differ in length, and a session planning for them held some 25 MB more.
fn session(weights: &PrepackedWeights) -> ort::Result<Session> {
    Session::builder()?
        .with_execution_providers([ep::CPU::default().build()])?
        .with_memory_pattern(false)?
        .with_independent_thread_pool()?
        .with_intra_threads(1)?
        .with_inter_threads(1)?
        .with_config_entry("session.intra_op.allow_spinning", "0")?
        .with_prepacked_weights(weights)?
        .commit_from_memory(MODEL)
}

/// What the model says of one pair, run on its own: padding a batch changes what the quantised
/// model scores.
fn score_pair(
    session: &mut Session,
    tokenizer: &Tokenizer,
    query: &str,
    passage: &str,
) -> Option<f64> {
    let encoding = tokenizer.encode((query, passage), true).ok()?;
    let row = |ids: &[u32]| {
        let ids: Vec<i64> = ids.iter().map(|&id| i64::from(id)).collect();
        Tensor::from_array(([1, ids.len()], ids.into_boxed_slice())).ok()
    };
    let mut inputs = vec![
        ("input_ids", row(encoding.get_ids())?),
        ("attention_mask", row(encoding.get_attention_mask())?),
    ];
    if session
        .inputs()
        .iter()
        .any(|i| i.name() == "token_type_ids")
    {
        inputs.push(("token_type_ids", row(encoding.get_type_ids())?));
    }
    let outputs = session.run(inputs).ok()?;
    let (_, score) = outputs.iter().next()?;
    let (_, data) = score.try_extract_tensor::<f32>().ok()?;
    data.first().map(|&score| f64::from(score))
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use cpu_time::{ProcessTime, ThreadTime};
    use sha2::{Digest, Sha256};
    use tokenizers::AddedToken;

    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    /// A pool of `threads` that each score a passage as `score` does.
    fn pool(threads: usize, score: impl Fn(&str) -> Option<f64> + Send + Sync + 'static) -> Pool {
        let score = Arc::new(score);
        Pool::new((0..threads).map(|_| {
            let score = Arc::clone(&score);
            move |_: &str, passage: &str| score(passage)
        }))
        .unwrap()
    }

    fn passages(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| t.to_string()).collect()
    }

    /// The receiving end of a channel, for the threads of a pool to share.
    fn gate() -> (Sender<()>, Mutex<Receiver<()>>) {
        let (open, opened) = channel();
        (open, Mutex::new(opened))
    }

    #[test]
    fn pairs_that_finish_out_of_order_keep_their_places() {
        let (done, others) = gate();
        // The first passage is scored only once the three after it are, so they finish first.
        let pool = pool(2, move |passage| {
            if passage == "2" {
                for _ in 0..3 {
                    others.lock().unwrap().recv_timeout(LONG).ok()?;
                }
            } else {
                done.send(()).unwrap();
            }
            passage.parse().ok()
        });
        let scores = pool.score("q", &passages(&["2", "9", "4", "7"])).unwrap();
        assert_eq!(scores, [Some(2.0), Some(9.0), Some(4.0), Some(7.0)]);
        assert_eq!(best_first(scores), [(1, 9.0), (3, 7.0), (2, 4.0), (0, 2.0)]);
    }

    #[test]
    fn a_pair_that_fails_is_left_out_alone() {
        let pool = pool(2, |passage| passage.parse().ok());
        let scores = pool
            .score("q", &passages(&["1", "not scored", "1", "3"]))
            .unwrap();
        assert_eq!(scores, [Some(1.0), None, Some(1.0), Some(3.0)]);
        // Equals keep the order given.
        assert_eq!(best_first(scores), [(3, 3.0), (0, 1.0), (2, 1.0)]);
        assert_eq!(pool.score("q", &[]).unwrap(), []);
    }

    #[test]
    fn a_passage_is_cut_to_what_a_model_is_given() {
        let pool = pool(1, |passage| Some(passage.len() as f64));
        // Two bytes a letter after one of one, so the cut at 64 KiB falls inside a letter.
        let long = format!("a{}", "é".repeat(40_000));
        let scores = pool.score("q", &[long, "title".into()]).unwrap();
        assert_eq!(scores, [Some(65_535.0), Some(5.0)]);
    }

    #[test]
    fn a_query_is_cut_as_a_passage_is() {
        let pool = Pool::new([|query: &str, _: &str| Some(query.len() as f64)]).unwrap();
        let scores = pool.score(&"q".repeat(70_000), &passages(&["a"])).unwrap();
        assert_eq!(scores, [Some(65_536.0)]);
    }

    #[test]
    fn a_query_is_cut_inside_no_letter() {
        let pool = Pool::new([|query: &str, _: &str| Some(query.len() as f64)]).unwrap();
        let long = format!("a{}", "é".repeat(40_000));
        let scores = pool.score(&long, &passages(&["a"])).unwrap();
        assert_eq!(scores, [Some(65_535.0)]);
    }

    #[test]
    fn a_call_does_not_wait_for_a_thread_busy_with_another() {
        let (release, held) = gate();
        let (started, starts) = gate();
        let pool = Arc::new(pool(2, move |passage| {
            if passage == "held" {
                started.send(()).unwrap();
                held.lock().unwrap().recv_timeout(LONG).ok()?;
            }
            Some(1.0)
        }));
        let other = Arc::clone(&pool);
        let slow = thread::spawn(move || other.score("q", &passages(&["held"])).unwrap());
        starts.lock().unwrap().recv_timeout(LONG).unwrap();
        let (answered, answer) = channel();
        let quick = Arc::clone(&pool);
        thread::spawn(move || answered.send(quick.score("q", &passages(&["free"])).unwrap()));
        let got = answer.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        assert_eq!(got.expect("the free thread answers"), [Some(1.0)]);
        assert_eq!(slow.join().unwrap(), [Some(1.0)]);
    }

    #[test]
    fn a_pair_that_panics_is_left_out_and_its_thread_lives_on() {
        let pool = pool(2, |passage| {
            assert_ne!(passage, "boom", "a made-up failure of the model");
            Some(1.0)
        });
        // More panics than there are threads.
        for _ in 0..3 {
            let scores = pool.score("q", &passages(&["a", "boom", "b"])).unwrap();
            assert_eq!(scores, [Some(1.0), None, Some(1.0)]);
        }
    }

    /// Scores every passage as `0`, `1`..., and counts its own drop.
    struct Marked(
        f64,
        Arc<AtomicUsize>,
        Option<(Sender<()>, Mutex<Receiver<()>>)>,
    );

    impl Reranker for Marked {
        fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            if let Some((started, held)) = &self.2 {
                started.send(()).unwrap();
                held.lock().unwrap().recv_timeout(LONG)?;
            }
            Ok(passages.iter().map(|_| Some(self.0)).collect())
        }

        fn fingerprint(&self) -> &str {
            "marked"
        }

        fn backend(&self) -> String {
            format!("marked-{}", self.0)
        }
    }

    impl Drop for Marked {
        fn drop(&mut self) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A `Swappable` over `Marked(1.0)`, which it makes again when it must, and how often it did.
    fn slot(dropped: &Arc<AtomicUsize>) -> (Arc<Swappable>, Arc<AtomicUsize>) {
        let (made, again) = (Arc::new(AtomicUsize::new(0)), Arc::clone(dropped));
        let counted = Arc::clone(&made);
        let rebuild: Rebuild = Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            // Long enough for calls that failed together to get here together.
            thread::sleep(Duration::from_millis(100));
            Ok(Arc::new(Marked(1.0, Arc::clone(&again), None)))
        });
        let first = Arc::new(Marked(1.0, Arc::clone(dropped), None));
        (Arc::new(Swappable::new(first, rebuild)), made)
    }

    #[test]
    fn a_swap_waits_for_no_call_and_the_first_goes_with_its_last_call() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let (slot, _) = slot(&dropped);
        let (release, held) = gate();
        let (started, starts) = channel();
        // The first is not held beside what replaces it: it is the one that is dropped.
        slot.swap(Arc::new(Marked(
            2.0,
            Arc::clone(&dropped),
            Some((started, held)),
        )));
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "the first stays held");
        let running = Arc::clone(&slot);
        let call = thread::spawn(move || running.score("q", &passages(&["a"])).unwrap());
        starts.recv_timeout(LONG).unwrap();
        // The swap returns while the call is still on the one it replaces.
        slot.swap(Arc::new(Marked(3.0, Arc::clone(&dropped), None)));
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "dropped under a call");
        assert_eq!(slot.score("q", &passages(&["a"])).unwrap(), [Some(3.0)]);
        assert_eq!(slot.backend(), "marked-3");
        release.send(()).unwrap();
        assert_eq!(call.join().unwrap(), [Some(2.0)], "finished on the old one");
        assert_eq!(dropped.load(Ordering::SeqCst), 2, "the old one is dropped");
        assert_eq!(slot.fingerprint(), "marked");
    }

    struct Broken(bool);

    impl Reranker for Broken {
        fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            if self.0 {
                anyhow::bail!("the GPU is gone");
            }
            Ok(passages.iter().map(|_| None).collect())
        }

        fn fingerprint(&self) -> &str {
            "marked"
        }

        fn backend(&self) -> String {
            "broken".into()
        }
    }

    /// A swapped-in reranker that fails a call, or scores no pair of it, is taken out and the first
    /// is made again to answer: a search is not left unscored, and status stops naming the failed
    /// one.
    #[test]
    fn a_swapped_in_reranker_that_scores_nothing_is_put_back_out() {
        for errs in [true, false] {
            let (slot, made) = slot(&Arc::default());
            slot.swap(Arc::new(Broken(errs)));
            assert_eq!(slot.backend(), "broken");
            let asked = passages(&["a", "b"]);
            assert_eq!(slot.score("q", &asked).unwrap(), [Some(1.0), Some(1.0)]);
            assert_eq!(
                (slot.backend().as_str(), made.load(Ordering::SeqCst)),
                ("marked-1", 1)
            );
            // The first made again is not asked to fail, and no passages is no failure.
            assert_eq!(slot.score("q", &asked).unwrap().len(), 2);
            slot.swap(Arc::new(Broken(false)));
            assert_eq!(slot.score("q", &[]).unwrap(), []);
            assert_eq!(slot.backend(), "broken");
        }
    }

    /// A swapped-in reranker that panics, or scores what is no number, is taken out as one that
    /// fails is: a NaN is never at the floor, so it would read as no note answering.
    #[test]
    fn a_swapped_in_reranker_that_panics_or_scores_no_number_is_put_back_out() {
        struct Says(Option<f64>);
        impl Reranker for Says {
            fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
                let score = self.0.expect("a made-up failure of the driver");
                let mut scores = vec![Some(1.0); passages.len()];
                scores[0] = Some(score);
                Ok(scores)
            }

            fn fingerprint(&self) -> &str {
                "marked"
            }
        }
        for bad in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
        ] {
            let (slot, made) = slot(&Arc::default());
            slot.swap(Arc::new(Says(bad)));
            let got = slot.score("q", &passages(&["a", "b"])).unwrap();
            assert_eq!(got, [Some(1.0), Some(1.0)], "{bad:?}");
            assert_eq!(
                (slot.backend().as_str(), made.load(Ordering::SeqCst)),
                ("marked-1", 1),
                "{bad:?}"
            );
        }
    }

    /// A GPU lost part way through a call fails the whole of it, so the first answers every pair:
    /// a search never takes the pairs scored before the loss for all there was. The session is a
    /// real one on the CPU, and an id past the model's vocabulary fails the run of its pair.
    #[test]
    fn a_gpu_lost_part_way_through_a_call_is_answered_whole_by_the_first() {
        embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
        let mut words = tokenizer(TOKENIZER).unwrap();
        words.with_padding(Some(PaddingParams {
            strategy: PaddingStrategy::Fixed(GPU_SEQ),
            ..Default::default()
        }));
        words.add_special_tokens(&[AddedToken::from("[LOST]", true)]);
        let lost = GpuReranker {
            session: Mutex::new(session(&PrepackedWeights::new()).unwrap()),
            tokenizer: words,
            backend: "lost",
        };
        let asked = passages(&["first", "[LOST]"]);
        assert!(matches!(
            lost.score("q", &asked[..1]).unwrap()[..],
            [Some(_)]
        ));
        let (slot, made) = slot(&Arc::default());
        slot.swap(Arc::new(lost));
        assert_eq!(slot.score("q", &asked).unwrap(), [Some(1.0), Some(1.0)]);
        assert_eq!(
            (slot.backend().as_str(), made.load(Ordering::SeqCst)),
            ("marked-1", 1)
        );
    }

    /// Calls that fail together on the swapped-in one make the first once, not once each.
    #[test]
    fn calls_that_fail_together_make_the_first_again_once() {
        let (slot, made) = slot(&Arc::default());
        slot.swap(Arc::new(Broken(true)));
        let start = Barrier::new(4);
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    assert_eq!(slot.score("q", &passages(&["a"])).unwrap(), [Some(1.0)]);
                });
            }
        });
        assert_eq!(made.load(Ordering::SeqCst), 1);
    }

    /// A first that cannot be made again is an error to the call, not a silent zero.
    #[test]
    fn a_first_that_cannot_be_made_again_fails_the_call_and_is_tried_once() {
        let first: Arc<dyn Reranker> = Arc::new(Marked(1.0, Arc::default(), None));
        let tried = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&tried);
        let slot = Swappable::new(
            first,
            Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("no memory")
            }),
        );
        slot.swap(Arc::new(Broken(true)));
        for _ in 0..3 {
            assert!(slot.score("q", &passages(&["a"])).is_err());
        }
        assert_eq!(tried.load(Ordering::SeqCst), 1);
    }

    /// A swap that lands while the first is being made again stays.
    #[test]
    fn a_swap_during_a_rebuild_stays() {
        let cell: Arc<OnceLock<Arc<Swappable>>> = Arc::default();
        let at = Arc::clone(&cell);
        let first: Arc<dyn Reranker> = Arc::new(Marked(1.0, Arc::default(), None));
        let slot = Arc::new(Swappable::new(
            first,
            Box::new(move || {
                at.get()
                    .unwrap()
                    .swap(Arc::new(Marked(3.0, Arc::default(), None)));
                Ok(Arc::new(Marked(1.0, Arc::default(), None)))
            }),
        ));
        cell.set(Arc::clone(&slot)).ok();
        slot.swap(Arc::new(Broken(true)));
        let scores = slot.score("q", &passages(&["a"])).unwrap();
        assert_eq!(
            (slot.backend().as_str(), scores),
            ("marked-3", vec![Some(3.0)])
        );
    }

    /// A call that began on the failed reranker leaves a newer one swapped in meanwhile alone.
    #[test]
    fn a_failed_call_does_not_undo_a_newer_swap() {
        let (slot, made) = slot(&Arc::default());
        let failed: Arc<dyn Reranker> = Arc::new(Broken(true));
        slot.swap(Arc::clone(&failed));
        slot.swap(Arc::new(Marked(3.0, Arc::default(), None)));
        slot.put_back(&failed).unwrap();
        assert_eq!(
            (slot.backend().as_str(), made.load(Ordering::SeqCst)),
            ("marked-3", 0)
        );
    }

    #[test]
    fn passages_no_thread_scored_are_an_error() {
        let pool = pool(0, |_| Some(1.0));
        assert!(pool.score("q", &passages(&["a"])).is_err());
    }

    #[test]
    fn first_calls_at_once_load_once() {
        let (held, loading) = (OnceLock::new(), Mutex::new(()));
        let loads = AtomicUsize::new(0);
        let start = Barrier::new(2);
        thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    start.wait();
                    once(&held, &loading, || {
                        // Long enough for the other caller to get here if nothing stops it.
                        thread::sleep(Duration::from_millis(200));
                        Ok(loads.fetch_add(1, Ordering::Relaxed))
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(loads.into_inner(), 1);
    }

    #[test]
    fn a_failed_load_is_tried_again() {
        let (held, loading) = (OnceLock::new(), Mutex::new(()));
        assert!(
            once(&held, &loading, || Err::<u8, _>(anyhow::anyhow!(
                "no model"
            )))
            .is_err()
        );
        assert_eq!(*once(&held, &loading, || Ok(7u8)).unwrap(), 7);
    }

    #[test]
    fn a_tokenizer_file_that_pads_does_not_pad_a_pair() {
        let mut file: serde_json::Value = serde_json::from_slice(TOKENIZER).unwrap();
        file["padding"] = serde_json::json!({
            "strategy": { "Fixed": 64 },
            "direction": "Right",
            "pad_to_multiple_of": null,
            "pad_id": 0,
            "pad_type_id": 0,
            "pad_token": "[PAD]"
        });
        let tokenizer = tokenizer(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(tokenizer.encode(("q", "a"), true).unwrap().len() < 64);
    }

    #[test]
    fn the_threads_are_the_default_or_those_asked_for_and_never_past_the_cores() {
        assert_eq!(workers(None, 64), DEFAULT_WORKERS);
        assert_eq!(workers(None, 2), 2);
        assert_eq!(workers(Some("8"), 64), 8);
        assert_eq!(workers(Some("8"), 6), 6);
        assert_eq!(workers(Some("99"), 64), 16);
        assert_eq!(workers(Some("0"), 8), 1);
        assert_eq!(workers(Some("many"), 8), DEFAULT_WORKERS);
    }

    #[test]
    fn this_process_runs_the_threads_asked_for() {
        // SAFETY: nextest runs each test in its own process, and no other thread reads the env yet.
        unsafe { std::env::set_var("BRAIN_RERANK_WORKERS", "1") };
        assert_eq!(local().unwrap().pool.threads.len(), 1);
    }

    #[test]
    fn the_fingerprint_names_the_bytes_compiled_in() {
        let digest: String = Sha256::digest(MODEL)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(RERANK_MODEL_FINGERPRINT.ends_with(&format!(":int8:{}", &digest[..8])));
        assert_eq!(local().unwrap().fingerprint(), RERANK_MODEL_FINGERPRINT);
    }

    /// The process's pool of four is made before any model loads. A session that took it would
    /// split its work among those four, so sessions past four would wait their turn: each one
    /// scores on the thread that runs it, and the process spends no more than that thread does.
    #[test]
    fn a_session_scores_on_the_thread_that_runs_it() {
        embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
        let mut session = session(&PrepackedWeights::new()).unwrap();
        let tokenizer = tokenizer(TOKENIZER).unwrap();
        let long = "Prune the orchard in July, while the trees are dormant. ".repeat(60);
        let mut score = || {
            score_pair(
                &mut session,
                &tokenizer,
                "when is the orchard pruned",
                &long,
            )
            .unwrap()
        };
        score();
        let (process, thread) = (ProcessTime::now(), ThreadTime::now());
        for _ in 0..20 {
            score();
        }
        let (spent, worked) = (process.elapsed(), thread.elapsed());
        assert!(
            spent < worked.mul_f64(1.3),
            "20 pairs took {worked:?} of the scoring thread and cost {spent:?} of CPU"
        );
    }
}
