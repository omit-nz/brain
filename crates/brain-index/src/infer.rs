//! Model inference between processes. The daemon holds the models once and answers embed and
//! rerank requests over a private local channel; every other process asks it instead of loading
//! its own copy. Only texts and vectors go in, and only numbers and hashes of texts come out: no
//! note ids, paths, scopes or index handles cross the channel.

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use brain_platform::fs::Lock;
use brain_platform::ipc::{self, ConnectError, Server, Stream};
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use serde::{Deserialize, Serialize};

use crate::embed::{self, EMBED_MODEL_FINGERPRINT};
use crate::files;
use crate::gpu::SwappableEmbedder;
use crate::matrix::{CEILING, Matrix};
use crate::rerank::{self, RERANK_MODEL_FINGERPRINT, Reranker};

/// Raised when either side of the wire changes shape.
pub const PROTO_VERSION: u32 = 1;

/// Texts or passages in one request.
pub const MAX_BATCH: usize = 64;
/// Bytes of a query.
pub const MAX_QUERY_BYTES: usize = 8 * 1024;
/// Bytes of one text or passage: all a model reads of it.
pub const MAX_TEXT_BYTES: usize = embed::READ_BYTES;

/// Rerank requests waiting for the scorer, past which the next is refused at once.
pub const DEFAULT_QUEUE_CAP: usize = 16;
/// How long a rerank request waits its turn before it is refused. Checked when the scorer takes
/// it, so a request is refused late, not early.
pub const QUEUE_DEADLINE: Duration = Duration::from_secs(5);
/// A request this short is scored ahead of longer ones that queued before it.
const SHORT_JOB: usize = 5;

const CONNECT_TIMEOUT: Duration = Duration::from_millis(20);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a search waits for held vectors before it scans for itself.
const NEAREST_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a client waits for a daemon that holds its lock but does not answer, which is one
/// that is starting or restarting, before trying once more.
const RESTART_WAIT: Duration = Duration::from_millis(100);

/// `RESTART_WAIT`, or in a debug build the milliseconds `BRAIN_TEST_INFER_RESTART_WAIT_MS` names,
/// so a test of a host that starts during it is not a race with a slow runner.
fn restart_wait() -> Duration {
    cfg!(debug_assertions)
        .then(|| {
            std::env::var("BRAIN_TEST_INFER_RESTART_WAIT_MS")
                .ok()?
                .parse()
                .ok()
        })
        .flatten()
        .map_or(RESTART_WAIT, Duration::from_millis)
}
/// How long a daemon that answered no host is not waited on again.
const GONE_FOR: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Embed {
        proto: u32,
        model: String,
        texts: Vec<String>,
    },
    Rerank {
        proto: u32,
        model: String,
        query: String,
        passages: Vec<String>,
    },
    Status {
        proto: u32,
    },
    /// The `k` texts whose vector of `model` lies nearest `vector`.
    Nearest {
        proto: u32,
        model: String,
        recipe: i64,
        vector: Vec<f32>,
        k: usize,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Embedded(Vec<Vec<f32>>),
    Reranked(Vec<Option<f64>>),
    Status(HostStatus),
    /// Each text's hash in hex and its score, or `None` for the caller to scan.
    Nearest(Option<Vec<(String, f32)>>),
    Err(InferErr),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum InferErr {
    /// The caller and the host are not the same build: what the host speaks and holds.
    VersionMismatch {
        expected_proto: u32,
        expected_model: String,
    },
    /// The scorer's queue is full, or this request waited past its deadline.
    Busy {
        queue_depth: usize,
    },
    InvalidInput(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostStatus {
    pub proto: u32,
    pub embed_model: String,
    pub rerank_model: String,
    pub rerank_workers: usize,
    /// What scores now: `cpu`, or `coreml-gpu(b1)` or `directml-gpu(b1)` once the daemon has swapped
    /// a GPU in. A host from
    /// before this field says nothing.
    #[serde(default)]
    pub rerank_backend: String,
    /// What embeds now: `cpu`, or `directml-gpu(b1)`. A host from before this field says nothing.
    #[serde(default)]
    pub embed_backend: String,
    pub embed_calls: usize,
    pub rerank_calls: usize,
    pub busy_rejections: usize,
    pub queue_depth: usize,
}

/// The host is running and too busy to take the request. A caller backs off or tells the person;
/// it never loads models of its own, which would be the copy this channel exists to prevent.
#[derive(Debug)]
pub struct InferBusy {
    /// Requests waiting when it was refused; 0 when the host did not say.
    pub queue_depth: usize,
}

impl fmt::Display for InferBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the model host is busy ({} waiting)", self.queue_depth)
    }
}

impl std::error::Error for InferBusy {}

/// The host's limits. `Default` is the real ones; a debug build reads the two test overrides.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub queue_cap: usize,
    /// How long the scorer holds each rerank request before scoring it.
    pub pause: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        let read = |name: &str| {
            cfg!(debug_assertions)
                .then(|| std::env::var(name).ok()?.parse::<u64>().ok())
                .flatten()
        };
        Limits {
            queue_cap: read("BRAIN_TEST_INFER_QUEUE_CAP").map_or(DEFAULT_QUEUE_CAP, |n| n as usize),
            pause: Duration::from_millis(read("BRAIN_TEST_INFER_PAUSE_MS").unwrap_or(0)),
        }
    }
}

struct Job {
    query: String,
    passages: Vec<String>,
    queued: Instant,
    reply: SyncSender<Response>,
}

struct Shared {
    embedder: Arc<SwappableEmbedder>,
    reranker: Arc<dyn Reranker>,
    rerank_workers: usize,
    limits: Limits,
    stop: AtomicBool,
    embed_waiting: Arc<AtomicUsize>,
    rerank_waiting: Arc<AtomicUsize>,
    embed_calls: AtomicUsize,
    rerank_calls: AtomicUsize,
    busy_rejections: AtomicUsize,
    queue: Mutex<VecDeque<Job>>,
    queued: Condvar,
    matrix: Arc<Matrix>,
}

/// Counts a request as waiting for as long as it is held.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Waiting<'a> {
        count.fetch_add(1, Ordering::SeqCst);
        Waiting(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves embed and rerank requests for a data folder until dropped.
pub struct InferHost {
    shared: Arc<Shared>,
    data_dir: PathBuf,
    threads: Vec<JoinHandle<()>>,
}

impl InferHost {
    /// Binds the data folder's channel and serves it. The caller holds the daemon lock, which says
    /// no other host is up. `rerank_workers` is what the reranker was loaded with, for the status.
    pub fn start(
        data_dir: &Path,
        embedder: Arc<SwappableEmbedder>,
        reranker: Arc<dyn Reranker>,
        rerank_workers: usize,
        limits: Limits,
    ) -> anyhow::Result<InferHost> {
        let server = Server::bind(data_dir)?;
        let shared = Arc::new(Shared {
            embedder,
            reranker,
            rerank_workers,
            limits,
            stop: AtomicBool::new(false),
            embed_waiting: Arc::default(),
            rerank_waiting: Arc::default(),
            embed_calls: AtomicUsize::new(0),
            rerank_calls: AtomicUsize::new(0),
            busy_rejections: AtomicUsize::new(0),
            queue: Mutex::default(),
            queued: Condvar::new(),
            matrix: Arc::new(Matrix::new(data_dir.join(files::CACHE), CEILING)),
        });
        let accepting = Arc::clone(&shared);
        let scoring = Arc::clone(&shared);
        let threads = vec![
            thread::Builder::new()
                .name("infer-accept".into())
                .spawn(move || accept(&server, &accepting))?,
            thread::Builder::new()
                .name("infer-rerank".into())
                .spawn(move || score_queue(&scoring))?,
        ];
        Ok(InferHost {
            shared,
            data_dir: data_dir.to_path_buf(),
            threads,
        })
    }

    /// Interactive embeds in flight, for background indexing to yield to between batches.
    pub fn interactive_embed_waiting(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.shared.embed_waiting)
    }

    /// Rerank requests queued or being scored, for background rechecks to yield to.
    pub fn interactive_rerank_waiting(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.shared.rerank_waiting)
    }

    pub fn status(&self) -> HostStatus {
        self.shared.status()
    }

    /// How many vectors are held in memory.
    #[cfg(test)]
    pub(crate) fn held_vectors(&self) -> usize {
        self.shared.matrix.held()
    }
}

impl Drop for InferHost {
    fn drop(&mut self) {
        {
            // Under the queue's lock, so the scorer is either not yet asleep or is woken.
            let _queue = self.shared.queue.lock().unwrap();
            self.shared.stop.store(true, Ordering::SeqCst);
            self.shared.queued.notify_all();
        }
        // The acceptor is waiting for a client: be one, so it sees the stop.
        let _ = ipc::connect(&self.data_dir, IO_TIMEOUT, IO_TIMEOUT);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn accept(server: &Server, shared: &Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match server.accept() {
            Ok(stream) if !shared.stop.load(Ordering::SeqCst) => {
                let shared = Arc::clone(shared);
                let _ = thread::Builder::new()
                    .name("infer-conn".into())
                    .spawn(move || serve(stream, &shared));
            }
            Ok(_) => {}
            // A client that went away mid-connect says nothing about the next.
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// One request and its answer.
fn serve(mut stream: Stream, shared: &Shared) {
    if stream.set_io_timeout(IO_TIMEOUT).is_err() {
        return;
    }
    let Ok(frame) = ipc::read_frame(&mut stream) else {
        return;
    };
    let response = match serde_json::from_slice::<Request>(&frame) {
        Ok(request) => shared.handle(request),
        Err(e) => Response::Err(InferErr::InvalidInput(format!("not a request: {e}"))),
    };
    if let Ok(bytes) = serde_json::to_vec(&response) {
        let _ = ipc::write_frame(&mut stream, &bytes);
    }
}

impl Shared {
    fn status(&self) -> HostStatus {
        HostStatus {
            proto: PROTO_VERSION,
            embed_model: EMBED_MODEL_FINGERPRINT.to_string(),
            rerank_model: self.reranker.fingerprint().to_string(),
            rerank_workers: self.rerank_workers,
            rerank_backend: self.reranker.backend(),
            embed_backend: self.embedder.backend().to_string(),
            embed_calls: self.embed_calls.load(Ordering::SeqCst),
            rerank_calls: self.rerank_calls.load(Ordering::SeqCst),
            busy_rejections: self.busy_rejections.load(Ordering::SeqCst),
            queue_depth: self.queue.lock().unwrap().len(),
        }
    }

    fn handle(&self, request: Request) -> Response {
        match self.answer(request) {
            Ok(response) => response,
            Err(err) => Response::Err(err),
        }
    }

    fn answer(&self, request: Request) -> Result<Response, InferErr> {
        match request {
            Request::Status { proto } => {
                self.check(proto, None)?;
                Ok(Response::Status(self.status()))
            }
            Request::Embed {
                proto,
                model,
                texts,
            } => {
                self.check(proto, Some((&model, EMBED_MODEL_FINGERPRINT)))?;
                within(&texts, MAX_BATCH, MAX_TEXT_BYTES, "texts")?;
                let _waiting = Waiting::new(&self.embed_waiting);
                self.embed_calls.fetch_add(1, Ordering::SeqCst);
                self.embedder
                    .embed_batch(&texts)
                    .map(Response::Embedded)
                    .map_err(|e| InferErr::Failed(format!("{e:#}")))
            }
            Request::Rerank {
                proto,
                model,
                query,
                passages,
            } => {
                self.check(proto, Some((&model, self.reranker.fingerprint())))?;
                if query.len() > MAX_QUERY_BYTES {
                    return Err(InferErr::InvalidInput(format!(
                        "a query of {} bytes is past {MAX_QUERY_BYTES}",
                        query.len()
                    )));
                }
                within(&passages, MAX_BATCH, MAX_TEXT_BYTES, "passages")?;
                self.rerank(query, passages)
            }
            Request::Nearest {
                proto,
                model,
                recipe,
                vector,
                k,
            } => {
                self.check(proto, None)?;
                let near = self
                    .matrix
                    .nearest(&model, recipe, &vector, k)
                    .map_err(|e| InferErr::Failed(format!("{e:#}")))?;
                Ok(Response::Nearest(near.map(|near| {
                    near.into_iter()
                        .map(|(hash, score)| {
                            (hash.iter().map(|b| format!("{b:02x}")).collect(), score)
                        })
                        .collect()
                })))
            }
        }
    }

    fn check(&self, proto: u32, model: Option<(&str, &str)>) -> Result<(), InferErr> {
        match model {
            Some((asked, held)) if asked != held => Err(InferErr::VersionMismatch {
                expected_proto: PROTO_VERSION,
                expected_model: held.to_string(),
            }),
            _ if proto != PROTO_VERSION => Err(InferErr::VersionMismatch {
                expected_proto: PROTO_VERSION,
                expected_model: self.reranker.fingerprint().to_string(),
            }),
            _ => Ok(()),
        }
    }

    /// Queues the request for the scorer and waits for its turn and its scores.
    fn rerank(&self, query: String, passages: Vec<String>) -> Result<Response, InferErr> {
        let (reply, answer) = mpsc::sync_channel(1);
        let _waiting = {
            let mut queue = self.queue.lock().unwrap();
            // Checked under the lock the scorer clears the queue under, so a job is never left
            // waiting on a scorer that has gone.
            if self.stop.load(Ordering::SeqCst) {
                return Err(InferErr::Failed("the model host stopped".into()));
            }
            if queue.len() >= self.limits.queue_cap {
                self.busy_rejections.fetch_add(1, Ordering::SeqCst);
                return Err(InferErr::Busy {
                    queue_depth: queue.len(),
                });
            }
            let waiting = Waiting::new(&self.rerank_waiting);
            queue.push_back(Job {
                query,
                passages,
                queued: Instant::now(),
                reply,
            });
            waiting
        };
        self.queued.notify_one();
        // The scorer always answers a job it took; a dropped reply is a host shutting down.
        answer
            .recv()
            .map_err(|_| InferErr::Failed("the model host stopped".into()))
            .and_then(|response| match response {
                Response::Err(err) => Err(err),
                response => Ok(response),
            })
    }
}

/// `items` fit `max_items` of at most `max_bytes` each.
fn within(
    items: &[String],
    max_items: usize,
    max_bytes: usize,
    what: &str,
) -> Result<(), InferErr> {
    if items.len() > max_items {
        return Err(InferErr::InvalidInput(format!(
            "{} {what} is past {max_items}",
            items.len()
        )));
    }
    match items.iter().position(|item| item.len() > max_bytes) {
        Some(at) => Err(InferErr::InvalidInput(format!(
            "{what} {at} is {} bytes, past {max_bytes}",
            items[at].len()
        ))),
        None => Ok(()),
    }
}

/// Scores one queued request at a time, to completion: a short one before longer ones that came
/// first, otherwise in the order they came. A request that has waited past its deadline is
/// refused rather than scored for a caller that has given up.
fn score_queue(shared: &Shared) {
    loop {
        let job = {
            let mut queue = shared.queue.lock().unwrap();
            loop {
                if shared.stop.load(Ordering::SeqCst) {
                    // Dropping the waiting jobs drops their replies, which their callers read
                    // as a host that stopped.
                    queue.clear();
                    return;
                }
                let next = queue
                    .iter()
                    .position(|job| job.passages.len() <= SHORT_JOB)
                    .or(if queue.is_empty() { None } else { Some(0) });
                if let Some(job) = next.and_then(|at| queue.remove(at)) {
                    break job;
                }
                queue = shared.queued.wait(queue).unwrap();
            }
        };
        let response = if job.queued.elapsed() > QUEUE_DEADLINE {
            shared.busy_rejections.fetch_add(1, Ordering::SeqCst);
            Response::Err(InferErr::Busy {
                queue_depth: shared.queue.lock().unwrap().len(),
            })
        } else {
            thread::sleep(shared.limits.pause);
            shared.rerank_calls.fetch_add(1, Ordering::SeqCst);
            let scored = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                shared.reranker.score(&job.query, &job.passages)
            }));
            match scored {
                Ok(Ok(scores)) => Response::Reranked(scores),
                Ok(Err(e)) => Response::Err(InferErr::Failed(format!("{e:#}"))),
                Err(_) => Response::Err(InferErr::Failed("the reranker panicked".into())),
            }
        };
        // Nothing hears it only when the caller has already given up.
        let _ = job.reply.send(response);
    }
}

type LoadEmbedder = Box<dyn Fn() -> anyhow::Result<Box<dyn EmbeddingProvider>> + Send + Sync>;
type LoadReranker = Box<dyn Fn() -> anyhow::Result<Arc<dyn Reranker>> + Send + Sync>;

/// The process's own reranker, as a `Reranker` that can be shared.
struct ProcessReranker(&'static rerank::LocalReranker);

impl Reranker for ProcessReranker {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        self.0.score(query, passages)
    }

    fn fingerprint(&self) -> &str {
        self.0.fingerprint()
    }
}

/// What a request came to.
enum Outcome {
    Answer(Response),
    /// There is no host to ask, or it is not this build: the models load here.
    Local,
}

/// Embeds and reranks through the data folder's host, and in this process only where there is no
/// host to ask. It does not load a model while a host answers, and never because a host is busy.
pub struct InferClient {
    data_dir: PathBuf,
    config: ModelConfig,
    embedder: OnceLock<Result<Box<dyn EmbeddingProvider>, String>>,
    reranker: OnceLock<Result<Arc<dyn Reranker>, String>>,
    load_embedder: LoadEmbedder,
    load_reranker: LoadReranker,
    /// A host that is not this build is not asked again by this process.
    local_only: AtomicBool,
    /// Whether the last rerank was scored by a model loaded here.
    scored_here: AtomicBool,
    gone_until: Mutex<Option<Instant>>,
    remote_calls: AtomicUsize,
    local_loads: AtomicUsize,
    busy_hits: AtomicUsize,
}

impl InferClient {
    pub fn new(data_dir: &Path) -> InferClient {
        InferClient::with_loaders(
            data_dir,
            Box::new(embed::load),
            Box::new(|| Ok(Arc::new(ProcessReranker(rerank::local()?)))),
        )
    }

    /// A client that loads its own models with these when it has to.
    pub fn with_loaders(
        data_dir: &Path,
        load_embedder: LoadEmbedder,
        load_reranker: LoadReranker,
    ) -> InferClient {
        InferClient {
            data_dir: data_dir.to_path_buf(),
            config: embed::model_config(),
            embedder: OnceLock::new(),
            reranker: OnceLock::new(),
            load_embedder,
            load_reranker,
            local_only: AtomicBool::new(false),
            scored_here: AtomicBool::new(false),
            gone_until: Mutex::new(None),
            remote_calls: AtomicUsize::new(0),
            local_loads: AtomicUsize::new(0),
            busy_hits: AtomicUsize::new(0),
        }
    }

    /// Requests a host answered.
    pub fn remote_calls(&self) -> usize {
        self.remote_calls.load(Ordering::SeqCst)
    }

    /// Models this process loaded for itself.
    pub fn local_loads(&self) -> usize {
        self.local_loads.load(Ordering::SeqCst)
    }

    /// Requests a host refused as busy.
    pub fn busy_hits(&self) -> usize {
        self.busy_hits.load(Ordering::SeqCst)
    }

    /// Whether a rerank can be had: from a host of this build, which costs this process no
    /// runtime, else from a runtime this process can load.
    pub fn can_rerank(&self) -> bool {
        match self.ask(&Request::Status {
            proto: PROTO_VERSION,
        }) {
            Ok(Outcome::Answer(Response::Status(host))) => {
                (host.proto == PROTO_VERSION && host.rerank_model == RERANK_MODEL_FINGERPRINT)
                    || embed::runtime().is_ok()
            }
            // A host that is there and too busy to answer is a host that can rerank.
            Err(e) if e.downcast_ref::<InferBusy>().is_some() => true,
            _ => embed::runtime().is_ok(),
        }
    }

    fn ask(&self, request: &Request) -> anyhow::Result<Outcome> {
        if self.local_only.load(Ordering::SeqCst) {
            return Ok(Outcome::Local);
        }
        let bytes = serde_json::to_vec(request)?;
        if bytes.len() > ipc::MAX_FRAME_BYTES {
            bail!(
                "a request of {} bytes is past what the model host takes",
                bytes.len()
            );
        }
        let mut retried = false;
        loop {
            let failed = match self.exchange(&bytes) {
                Ok(Response::Err(InferErr::Busy { queue_depth })) => {
                    self.busy_hits.fetch_add(1, Ordering::SeqCst);
                    return Err(InferBusy { queue_depth }.into());
                }
                Ok(Response::Err(InferErr::VersionMismatch { .. })) => {
                    self.local_only.store(true, Ordering::SeqCst);
                    return Ok(Outcome::Local);
                }
                Ok(Response::Err(InferErr::InvalidInput(why) | InferErr::Failed(why))) => {
                    bail!("the model host refused the request: {why}")
                }
                Ok(response) => {
                    self.remote_calls.fetch_add(1, Ordering::SeqCst);
                    return Ok(Outcome::Answer(response));
                }
                Err(failed) => failed,
            };
            let running = Lock::is_held(&self.data_dir.join(files::DAEMON_LOCK));
            if running && failed.is_timeout() {
                self.busy_hits.fetch_add(1, Ordering::SeqCst);
                return Err(InferBusy { queue_depth: 0 }.into());
            }
            let gone = *self
                .gone_until
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if running && !retried && gone.is_none_or(|until| Instant::now() >= until) {
                retried = true;
                thread::sleep(restart_wait());
                continue;
            }
            // A socket that refuses beside a held lock is a backlog spike, not a host that is
            // gone: loading models here would be the copy this channel prevents.
            if running && failed.is_refused() {
                self.busy_hits.fetch_add(1, Ordering::SeqCst);
                return Err(InferBusy { queue_depth: 0 }.into());
            }
            if running {
                // A daemon up with no host to ask: the next calls do not wait to find that out.
                *self
                    .gone_until
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now() + GONE_FOR);
            }
            return Ok(Outcome::Local);
        }
    }

    fn exchange(&self, bytes: &[u8]) -> Result<Response, Unreached> {
        let mut stream = ipc::connect(&self.data_dir, CONNECT_TIMEOUT, IO_TIMEOUT)
            .map_err(Unreached::Connect)?;
        ipc::write_frame(&mut stream, bytes).map_err(Unreached::Io)?;
        let frame = ipc::read_frame(&mut stream).map_err(Unreached::Io)?;
        serde_json::from_slice(&frame).map_err(|e| Unreached::Io(e.into()))
    }

    fn local_embedder(&self) -> anyhow::Result<&dyn EmbeddingProvider> {
        self.embedder
            .get_or_init(|| {
                self.local_loads.fetch_add(1, Ordering::SeqCst);
                (self.load_embedder)().map_err(|e| format!("{e:#}"))
            })
            .as_ref()
            .map(|embedder| &**embedder)
            .map_err(|e| anyhow!("{e}"))
    }

    fn local_reranker(&self) -> anyhow::Result<&dyn Reranker> {
        self.reranker
            .get_or_init(|| {
                self.local_loads.fetch_add(1, Ordering::SeqCst);
                (self.load_reranker)().map_err(|e| format!("{e:#}"))
            })
            .as_ref()
            .map(|reranker| &**reranker)
            .map_err(|e| anyhow!("{e}"))
    }
}

/// The host of this data folder's status, or `None` when none answers at once.
pub fn status(data_dir: &Path) -> Option<HostStatus> {
    let request = serde_json::to_vec(&Request::Status {
        proto: PROTO_VERSION,
    })
    .ok()?;
    let mut stream = ipc::connect(data_dir, CONNECT_TIMEOUT, CONNECT_TIMEOUT).ok()?;
    ipc::write_frame(&mut stream, &request).ok()?;
    match serde_json::from_slice(&ipc::read_frame(&mut stream).ok()?).ok()? {
        Response::Status(status) => Some(status),
        _ => None,
    }
}

/// The nearest texts from the vectors the data folder's host holds, or `None` when no host answers
/// with them: the caller then scans.
pub(crate) fn nearest(
    data_dir: &Path,
    model: &str,
    vector: &[f32],
    k: usize,
) -> Option<Vec<(String, f32)>> {
    let request = serde_json::to_vec(&Request::Nearest {
        proto: PROTO_VERSION,
        model: model.to_string(),
        recipe: embed::RECIPE,
        vector: vector.to_vec(),
        k,
    })
    .ok()?;
    let mut stream = ipc::connect(data_dir, CONNECT_TIMEOUT, NEAREST_TIMEOUT).ok()?;
    ipc::write_frame(&mut stream, &request).ok()?;
    match serde_json::from_slice(&ipc::read_frame(&mut stream).ok()?).ok()? {
        Response::Nearest(near) => near,
        _ => None,
    }
}

/// Why a request got no answer.
enum Unreached {
    Connect(ConnectError),
    Io(std::io::Error),
}

impl Unreached {
    fn is_refused(&self) -> bool {
        matches!(self, Unreached::Connect(ConnectError::Refused))
    }

    /// The host took the connection or is there, and did not answer in time.
    fn is_timeout(&self) -> bool {
        match self {
            Unreached::Connect(ConnectError::Timeout) => true,
            Unreached::Io(e) => matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ),
            Unreached::Connect(_) => false,
        }
    }
}

impl EmbeddingProvider for InferClient {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let request = Request::Embed {
            proto: PROTO_VERSION,
            model: EMBED_MODEL_FINGERPRINT.to_string(),
            // All of a text a model reads, as a local model would: a caller's text may run past it.
            texts: texts
                .iter()
                .map(|t| embed::read_part(t).to_string())
                .collect(),
        };
        match self.ask(&request)? {
            Outcome::Answer(Response::Embedded(vectors)) => Ok(vectors),
            Outcome::Answer(other) => bail!("the model host answered an embed with {other:?}"),
            Outcome::Local => self.local_embedder()?.embed_batch(texts),
        }
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

impl Reranker for InferClient {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        if passages.is_empty() {
            return Ok(Vec::new());
        }
        let request = Request::Rerank {
            proto: PROTO_VERSION,
            model: RERANK_MODEL_FINGERPRINT.to_string(),
            query: query.to_string(),
            passages: passages
                .iter()
                .map(|p| embed::read_part(p).to_string())
                .collect(),
        };
        let outcome = self.ask(&request)?;
        self.scored_here
            .store(matches!(outcome, Outcome::Local), Ordering::SeqCst);
        match outcome {
            Outcome::Answer(Response::Reranked(scores)) => Ok(scores),
            Outcome::Answer(other) => bail!("the model host answered a rerank with {other:?}"),
            Outcome::Local => self.local_reranker()?.score(query, passages),
        }
    }

    fn fingerprint(&self) -> &str {
        RERANK_MODEL_FINGERPRINT
    }

    /// What the host scores on, asked of it now, or `unknown` where it does not say in time. A
    /// reranker loaded here is on the CPU.
    fn backend(&self) -> String {
        if self.scored_here.load(Ordering::SeqCst) {
            return "cpu".into();
        }
        status(&self.data_dir)
            .filter(|host| {
                !self.local_only.load(Ordering::SeqCst)
                    && host.rerank_model == RERANK_MODEL_FINGERPRINT
            })
            .map(|host| host.rerank_backend)
            .filter(|backend| !backend.is_empty())
            .unwrap_or_else(|| "unknown".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A daemon up with no host to ask is found out once, and its next calls do not wait to find
    /// it out again for a while.
    #[test]
    fn a_daemon_with_no_host_is_not_waited_on_again() {
        let dir = tempfile::tempdir().unwrap();
        let _daemon = Lock::acquire(&dir.path().join(files::DAEMON_LOCK)).unwrap();
        let client = InferClient::new(dir.path());
        let status = || Request::Status {
            proto: PROTO_VERSION,
        };
        assert!(client.gone_until.lock().unwrap().is_none());
        assert!(matches!(client.ask(&status()).unwrap(), Outcome::Local));
        assert!(client.gone_until.lock().unwrap().is_some());
        // Past the window the wait is made again, and the window with it.
        *client.gone_until.lock().unwrap() = Some(Instant::now());
        assert!(matches!(client.ask(&status()).unwrap(), Outcome::Local));
        assert!(client.gone_until.lock().unwrap().unwrap() > Instant::now());
    }

    struct Idle;

    impl Reranker for Idle {
        fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            Ok(vec![None; passages.len()])
        }

        fn fingerprint(&self) -> &str {
            RERANK_MODEL_FINGERPRINT
        }
    }

    /// A host from before the request refuses it, and the caller scans.
    #[test]
    fn a_host_that_refuses_nearest_leaves_the_caller_to_scan() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::bind(dir.path()).unwrap();
        let host = thread::spawn(move || {
            let mut stream = server.accept().unwrap();
            ipc::read_frame(&mut stream).unwrap();
            let refused = Response::Err(InferErr::InvalidInput("not a request".into()));
            ipc::write_frame(&mut stream, &serde_json::to_vec(&refused).unwrap()).unwrap();
        });
        assert_eq!(nearest(dir.path(), "m", &[1.0], 5), None);
        host.join().unwrap();
    }

    /// A request that comes in after the scorer has gone is refused, not queued for no one.
    #[test]
    fn a_rerank_after_stop_is_refused_at_once() {
        let shared = Shared {
            embedder: Arc::new(SwappableEmbedder::new(Arc::new(crate::HashEmbedder::new(
                4,
            )))),
            reranker: Arc::new(Idle),
            rerank_workers: 1,
            limits: Limits {
                queue_cap: 16,
                pause: Duration::ZERO,
            },
            stop: AtomicBool::new(true),
            embed_waiting: Arc::default(),
            rerank_waiting: Arc::default(),
            embed_calls: AtomicUsize::new(0),
            rerank_calls: AtomicUsize::new(0),
            busy_rejections: AtomicUsize::new(0),
            queue: Mutex::default(),
            queued: Condvar::new(),
            matrix: Arc::new(Matrix::new(PathBuf::new(), CEILING)),
        };
        let started = Instant::now();
        let refused = shared.rerank("q".into(), vec!["a".into()]);
        assert!(matches!(refused, Err(InferErr::Failed(_))));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(shared.queue.lock().unwrap().is_empty());
    }
}
