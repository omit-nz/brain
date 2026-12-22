//! The model host and its client, with models that need no download.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use brain_index::embed::{self, EMBED_MODEL_FINGERPRINT};
use brain_index::gpu::{self, SwappableEmbedder};
use brain_index::infer::{
    InferBusy, InferClient, InferErr, InferHost, Limits, MAX_BATCH, MAX_QUERY_BYTES,
    MAX_TEXT_BYTES, PROTO_VERSION, Request, Response,
};
use brain_index::rerank::{RERANK_MODEL_FINGERPRINT, Reranker, Swappable};
use brain_index::{HashEmbedder, files};
use brain_platform::fs::Lock;
use brain_platform::ipc::{self, read_frame, write_frame};
use ll_core::embed::EmbeddingProvider;

const DIM: usize = 16;

/// Scores a passage by its length, and keeps how many passages each call brought.
struct Scorer {
    fingerprint: &'static str,
    calls: Mutex<Vec<usize>>,
}

impl Scorer {
    fn new(fingerprint: &'static str) -> Arc<Scorer> {
        Arc::new(Scorer {
            fingerprint,
            calls: Mutex::default(),
        })
    }

    fn calls(&self) -> Vec<usize> {
        self.calls.lock().unwrap().clone()
    }
}

impl Reranker for Scorer {
    fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        self.calls.lock().unwrap().push(passages.len());
        Ok(passages.iter().map(|p| Some(p.len() as f64)).collect())
    }

    fn fingerprint(&self) -> &str {
        self.fingerprint
    }
}

/// An embedder that counts the batches it is given.
struct CountingEmbedder {
    inner: HashEmbedder,
    batches: AtomicUsize,
}

impl EmbeddingProvider for CountingEmbedder {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.inner.embed_batch(texts)
    }

    fn config(&self) -> &ll_core::embed::ModelConfig {
        self.inner.config()
    }
}

fn embedder() -> Arc<CountingEmbedder> {
    Arc::new(CountingEmbedder {
        inner: HashEmbedder::new(DIM),
        batches: AtomicUsize::new(0),
    })
}

fn held(embedder: Arc<CountingEmbedder>) -> Arc<SwappableEmbedder> {
    Arc::new(SwappableEmbedder::new(embedder))
}

fn host(dir: &Path, scorer: &Arc<Scorer>, limits: Limits) -> (InferHost, Arc<CountingEmbedder>) {
    let embedder = embedder();
    let host = InferHost::start(dir, held(embedder.clone()), scorer.clone(), 2, limits).unwrap();
    (host, embedder)
}

fn calm() -> Limits {
    Limits {
        queue_cap: 16,
        pause: Duration::ZERO,
    }
}

/// A client that fails the test if it is made to load a model.
fn client_that_never_loads(dir: &Path) -> InferClient {
    InferClient::with_loaders(
        dir,
        Box::new(|| anyhow::bail!("loaded an embedder")),
        Box::new(|| anyhow::bail!("loaded a reranker")),
    )
}

/// A client whose own models are these, as a process with no host would load.
fn client_with_own_models(dir: &Path, scorer: &Arc<Scorer>) -> InferClient {
    let scorer = scorer.clone();
    InferClient::with_loaders(
        dir,
        Box::new(|| Ok(Box::new(HashEmbedder::new(DIM)))),
        Box::new(move || Ok(scorer.clone())),
    )
}

fn texts(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("passage number {i}")).collect()
}

fn ask(dir: &Path, request: &Request) -> Response {
    let mut stream = ipc::connect(dir, Duration::from_secs(2), Duration::from_secs(5)).unwrap();
    write_frame(&mut stream, &serde_json::to_vec(request).unwrap()).unwrap();
    serde_json::from_slice(&read_frame(&mut stream).unwrap()).unwrap()
}

fn rerank_request(model: &str, query: String, passages: Vec<String>) -> Request {
    Request::Rerank {
        proto: PROTO_VERSION,
        model: model.into(),
        query,
        passages,
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn embed_rerank_and_status_cross_the_channel_and_no_model_loads_here() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (host, embedder) = host(dir.path(), &scorer, calm());
    let client = client_that_never_loads(dir.path());

    let wanted = texts(3);
    let vectors = client.embed_batch(&wanted).unwrap();
    assert_eq!(
        vectors,
        HashEmbedder::new(DIM).embed_batch(&wanted).unwrap()
    );
    let scores = client.score("a query", &wanted).unwrap();
    assert_eq!(scores, vec![Some(16.0), Some(16.0), Some(16.0)]);
    assert!(client.can_rerank());

    assert!(client.remote_calls() >= 2);
    assert_eq!(client.local_loads(), 0);
    assert!(!embed::runtime_loaded());
    let status = host.status();
    assert_eq!(status.proto, PROTO_VERSION);
    assert_eq!(status.embed_model, EMBED_MODEL_FINGERPRINT);
    assert_eq!(status.rerank_model, RERANK_MODEL_FINGERPRINT);
    assert_eq!(status.rerank_workers, 2);
    assert_eq!((status.embed_calls, status.rerank_calls), (1, 1));
    assert_eq!(embedder.batches.load(Ordering::SeqCst), 1);
    assert_eq!(scorer.calls(), vec![3]);
}

#[test]
fn a_full_queue_is_busy_at_once_and_never_loads_a_model_here() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let limits = Limits {
        queue_cap: 1,
        pause: Duration::from_millis(200),
    };
    let (host, _) = host(dir.path(), &scorer, limits);
    let client = Arc::new(client_that_never_loads(dir.path()));

    let callers: Vec<_> = (0..4)
        .map(|_| {
            let client = client.clone();
            thread::spawn(move || client.score("q", &texts(10)))
        })
        .collect();
    let results: Vec<_> = callers.into_iter().map(|c| c.join().unwrap()).collect();

    let busy = results
        .iter()
        .filter(|r| {
            r.as_ref()
                .is_err_and(|e| e.downcast_ref::<InferBusy>().is_some())
        })
        .count();
    assert!(busy >= 1, "{results:?}");
    assert!(results.iter().any(Result::is_ok));
    assert_eq!(
        results.len(),
        busy + results.iter().filter(|r| r.is_ok()).count()
    );
    assert!(host.status().busy_rejections >= 1);
    assert_eq!(client.busy_hits(), busy);
    assert_eq!(client.local_loads(), 0);
}

#[test]
fn the_refusal_is_quick() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let limits = Limits {
        queue_cap: 1,
        pause: Duration::from_millis(400),
    };
    let (host, _) = host(dir.path(), &scorer, limits);
    let path = dir.path().to_path_buf();
    let first = thread::spawn({
        let path = path.clone();
        move || {
            ask(
                &path,
                &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(10)),
            )
        }
    });
    until("the first request to be scored", || {
        host.interactive_rerank_waiting().load(Ordering::SeqCst) == 1
            && host.status().queue_depth == 0
    });
    let second = thread::spawn({
        let path = path.clone();
        move || {
            ask(
                &path,
                &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(10)),
            )
        }
    });
    until("the second to queue", || host.status().queue_depth == 1);

    let started = Instant::now();
    let response = ask(
        &path,
        &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(10)),
    );
    assert!(matches!(
        response,
        Response::Err(InferErr::Busy { queue_depth: 1 })
    ));
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
    first.join().unwrap();
    second.join().unwrap();
}

#[test]
fn a_model_that_is_not_the_hosts_is_refused_at_once_and_the_client_goes_local() {
    let dir = tempfile::tempdir().unwrap();
    let hosted = Scorer::new("another-model:int8:00000000");
    let (host, _) = host(dir.path(), &hosted, calm());

    let started = Instant::now();
    let response = ask(
        dir.path(),
        &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(2)),
    );
    assert!(
        started.elapsed() < Duration::from_millis(10),
        "{:?}",
        started.elapsed()
    );
    match response {
        Response::Err(InferErr::VersionMismatch {
            expected_proto,
            expected_model,
        }) => {
            assert_eq!(expected_proto, PROTO_VERSION);
            assert_eq!(expected_model, "another-model:int8:00000000");
        }
        other => panic!("{other:?}"),
    }
    let wrong_proto = Request::Status {
        proto: PROTO_VERSION + 1,
    };
    assert!(matches!(
        ask(dir.path(), &wrong_proto),
        Response::Err(InferErr::VersionMismatch { .. })
    ));

    let own = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let client = client_with_own_models(dir.path(), &own);
    assert_eq!(client.score("q", &texts(2)).unwrap().len(), 2);
    assert_eq!(client.local_loads(), 1);
    assert_eq!(own.calls(), vec![2]);
    // The rest of the process does not ask a host that is not its build.
    client.embed_batch(&texts(2)).unwrap();
    assert_eq!(client.remote_calls(), 0);
    assert_eq!(host.status().rerank_calls, 0);
    assert_eq!(client.local_loads(), 2);
}

#[test]
fn with_no_host_the_client_loads_its_own_models_once() {
    let dir = tempfile::tempdir().unwrap();
    let own = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let client = client_with_own_models(dir.path(), &own);

    let started = Instant::now();
    assert_eq!(client.score("q", &texts(3)).unwrap().len(), 3);
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(client.local_loads(), 1);
    client.score("q", &texts(3)).unwrap();
    assert_eq!(client.local_loads(), 1);
    assert_eq!(client.embed_batch(&texts(2)).unwrap().len(), 2);
    assert_eq!(client.local_loads(), 2);
    assert_eq!(client.remote_calls(), 0);
}

#[test]
fn a_host_that_is_restarting_is_given_one_more_try_before_the_client_goes_local() {
    // SAFETY: nextest runs each test in its own process, and no other thread reads the env yet.
    unsafe { std::env::set_var("BRAIN_TEST_INFER_RESTART_WAIT_MS", "1000") };
    let dir = tempfile::tempdir().unwrap();
    let _daemon = Lock::acquire(&dir.path().join(files::DAEMON_LOCK)).unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let client = client_that_never_loads(dir.path());

    let path = dir.path().to_path_buf();
    let starting = thread::spawn({
        let scorer = scorer.clone();
        move || {
            thread::sleep(Duration::from_millis(40));
            InferHost::start(&path, held(embedder()), scorer, 1, calm()).unwrap()
        }
    });
    assert_eq!(client.score("q", &texts(2)).unwrap().len(), 2);
    assert_eq!((client.remote_calls(), client.local_loads()), (1, 0));
    drop(starting.join().unwrap());

    // Held and never answering: after the one more try it is local.
    let own = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let client = client_with_own_models(dir.path(), &own);
    let started = Instant::now();
    client.score("q", &texts(2)).unwrap();
    assert!(started.elapsed() >= Duration::from_millis(1000));
    assert_eq!(client.local_loads(), 1);
}

#[test]
fn input_past_a_cap_is_refused_before_a_model_sees_it() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (host, embedder) = host(dir.path(), &scorer, calm());
    let long = "x".repeat(MAX_TEXT_BYTES + 1);

    let refused = |request: Request| {
        assert!(
            matches!(
                ask(dir.path(), &request),
                Response::Err(InferErr::InvalidInput(_))
            ),
            "{request:?}"
        );
    };
    refused(rerank_request(
        RERANK_MODEL_FINGERPRINT,
        "q".into(),
        texts(MAX_BATCH + 1),
    ));
    refused(rerank_request(
        RERANK_MODEL_FINGERPRINT,
        "q".into(),
        vec![long.clone()],
    ));
    refused(rerank_request(
        RERANK_MODEL_FINGERPRINT,
        "q".repeat(MAX_QUERY_BYTES + 1),
        texts(1),
    ));
    let embed = |texts| Request::Embed {
        proto: PROTO_VERSION,
        model: EMBED_MODEL_FINGERPRINT.into(),
        texts,
    };
    refused(embed(texts(MAX_BATCH + 1)));
    refused(embed(vec![long]));

    assert_eq!(embedder.batches.load(Ordering::SeqCst), 0);
    assert!(scorer.calls().is_empty());
    assert_eq!(
        (host.status().embed_calls, host.status().rerank_calls),
        (0, 0)
    );

    // At the caps, all of it goes through.
    let at_cap = "y".repeat(MAX_TEXT_BYTES);
    assert!(matches!(
        ask(dir.path(), &rerank_request(
            RERANK_MODEL_FINGERPRINT,
            "q".repeat(MAX_QUERY_BYTES),
            vec![at_cap; MAX_BATCH],
        )),
        Response::Reranked(scores) if scores.len() == MAX_BATCH
    ));

    // The client says so rather than going local, which would quietly take a size the host does not.
    let client = client_that_never_loads(dir.path());
    let err = client.score("q", &texts(MAX_BATCH + 1)).unwrap_err();
    assert!(err.downcast_ref::<InferBusy>().is_none());
    assert_eq!(client.local_loads(), 0);
}

#[test]
fn a_slow_rerank_holds_up_no_embed_and_a_short_one_goes_ahead_of_long_ones() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let limits = Limits {
        queue_cap: 16,
        pause: Duration::from_millis(300),
    };
    let (host, _) = host(dir.path(), &scorer, limits);
    let path = dir.path().to_path_buf();
    let rerank = |passages: usize| {
        let path = path.clone();
        thread::spawn(move || {
            ask(
                &path,
                &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(passages)),
            )
        })
    };

    let mut callers = vec![rerank(30)];
    until("the first long request to be scored", || {
        host.interactive_rerank_waiting().load(Ordering::SeqCst) == 1
            && host.status().queue_depth == 0
    });
    callers.push(rerank(31));
    until("the second long one to queue", || {
        host.status().queue_depth == 1
    });
    callers.push(rerank(32));
    until("the third long one to queue", || {
        host.status().queue_depth == 2
    });
    callers.push(rerank(1));
    until("the short one to queue", || host.status().queue_depth == 3);

    // Three reranks are waiting and one is in its pause: an embed does not wait for them.
    let started = Instant::now();
    let client = client_that_never_loads(dir.path());
    assert_eq!(client.embed_batch(&texts(4)).unwrap().len(), 4);
    assert!(
        started.elapsed() < Duration::from_millis(150),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(host.interactive_embed_waiting().load(Ordering::SeqCst), 0);

    for caller in callers {
        assert!(matches!(caller.join().unwrap(), Response::Reranked(_)));
    }
    assert_eq!(scorer.calls(), vec![30, 1, 31, 32]);
    assert_eq!(host.interactive_rerank_waiting().load(Ordering::SeqCst), 0);
}

#[test]
fn dropping_the_host_takes_the_channel_down() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (host, _) = host(dir.path(), &scorer, calm());
    assert!(client_that_never_loads(dir.path()).can_rerank());
    drop(host);
    let err = ipc::connect(
        dir.path(),
        Duration::from_millis(20),
        Duration::from_secs(1),
    );
    assert!(matches!(err, Err(ipc::ConnectError::NotFound)));
    // And a new one can take its place.
    let (_again, _) = self::host(dir.path(), &scorer, calm());
    assert!(client_that_never_loads(dir.path()).can_rerank());
}

/// Panics on its first call, scores after.
struct PanicsOnce(Scorer, AtomicUsize);

impl Reranker for PanicsOnce {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        if self.1.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("a model fell over");
        }
        self.0.score(query, passages)
    }

    fn fingerprint(&self) -> &str {
        RERANK_MODEL_FINGERPRINT
    }
}

#[test]
fn a_scorer_that_panics_fails_that_request_and_the_host_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let reranker = Arc::new(PanicsOnce(
        Scorer {
            fingerprint: RERANK_MODEL_FINGERPRINT,
            calls: Mutex::default(),
        },
        AtomicUsize::new(0),
    ));
    let _host = InferHost::start(dir.path(), held(embedder()), reranker, 1, calm()).unwrap();
    let request = || rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(2));
    assert!(matches!(
        ask(dir.path(), &request()),
        Response::Err(InferErr::Failed(_))
    ));
    assert!(matches!(ask(dir.path(), &request()), Response::Reranked(_)));
}

#[test]
fn stopping_the_host_answers_the_requests_still_queued() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let limits = Limits {
        queue_cap: 16,
        pause: Duration::from_millis(300),
    };
    let (host, _) = host(dir.path(), &scorer, limits);
    let path = dir.path().to_path_buf();
    let callers: Vec<_> = (0..3)
        .map(|_| {
            let path = path.clone();
            thread::spawn(move || {
                ask(
                    &path,
                    &rerank_request(RERANK_MODEL_FINGERPRINT, "q".into(), texts(10)),
                )
            })
        })
        .collect();
    until("two requests to queue", || host.status().queue_depth == 2);

    let started = Instant::now();
    drop(host);
    for caller in callers {
        // The one being scored finishes; the queued ones are told the host stopped.
        let response = caller.join().unwrap();
        assert!(
            matches!(
                response,
                Response::Reranked(_) | Response::Err(InferErr::Failed(_))
            ),
            "{response:?}"
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_request_too_big_for_the_channel_is_refused_not_run_locally() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (_host, _) = host(dir.path(), &scorer, calm());
    let client = client_that_never_loads(dir.path());
    // Under every item cap, and over 5 MiB once written out as JSON escapes.
    let heavy = vec!["\u{1}".repeat(MAX_TEXT_BYTES); MAX_BATCH];
    assert!(client.score("q", &heavy).is_err());
    assert_eq!(client.local_loads(), 0);
}

#[test]
fn empty_calls_skip_the_channel_and_load_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let client = client_that_never_loads(dir.path());
    assert!(client.embed_batch(&[]).unwrap().is_empty());
    assert!(client.score("q", &[]).unwrap().is_empty());
    assert_eq!((client.remote_calls(), client.local_loads()), (0, 0));
}

/// A socket file left with nothing listening refuses connections, as a full backlog does.
#[cfg(unix)]
#[test]
fn a_refused_socket_beside_a_held_lock_is_busy_and_beside_a_free_one_is_local() {
    let dir = tempfile::tempdir().unwrap();
    drop(std::os::unix::net::UnixListener::bind(dir.path().join("infer.sock")).unwrap());
    let own = Scorer::new(RERANK_MODEL_FINGERPRINT);

    let local = client_with_own_models(dir.path(), &own);
    assert_eq!(local.score("q", &texts(2)).unwrap().len(), 2);
    assert_eq!(local.local_loads(), 1);

    let _daemon = Lock::acquire(&dir.path().join(files::DAEMON_LOCK)).unwrap();
    let client = client_that_never_loads(dir.path());
    let err = client.score("q", &texts(2)).unwrap_err();
    assert!(err.downcast_ref::<InferBusy>().is_some(), "{err:?}");
    assert_eq!((client.busy_hits(), client.local_loads()), (1, 0));
}

#[test]
fn a_passage_past_what_a_model_reads_is_cut_as_a_local_model_cuts_it() {
    let dir = tempfile::tempdir().unwrap();
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (_host, embedder) = host(dir.path(), &scorer, calm());
    let client = client_that_never_loads(dir.path());
    // A title and a body that ran to the cap: past it by the newline between them.
    let passage = format!("Title\n{}", "x".repeat(MAX_TEXT_BYTES));
    assert_eq!(
        client.score("q", std::slice::from_ref(&passage)).unwrap(),
        vec![Some(MAX_TEXT_BYTES as f64)]
    );
    assert_eq!(client.embed_batch(&[passage]).unwrap().len(), 1);
    assert_eq!(embedder.batches.load(Ordering::SeqCst), 1);
}

/// `status` reads what a running host says of itself, within a moment, and is `None` where no
/// host runs.
#[test]
fn status_reads_a_running_host_and_nothing_without_one() {
    let dir = tempfile::tempdir().unwrap();
    assert!(brain_index::infer::status(dir.path()).is_none());
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let (host, _) = host(dir.path(), &scorer, calm());
    let said = brain_index::infer::status(dir.path()).expect("a host is running");
    assert_eq!(said.rerank_workers, 2);
    assert_eq!(said.rerank_backend, "cpu");
    assert_eq!(said.rerank_model, RERANK_MODEL_FINGERPRINT);
    assert_eq!(said.rerank_calls, 0);
    drop(host);
    assert!(brain_index::infer::status(dir.path()).is_none());
    assert_eq!(InferClient::new(dir.path()).backend(), "unknown");
}

/// Scores as `Scorer` does and says it runs on the GPU.
struct OnGpu(Arc<Scorer>);

impl Reranker for OnGpu {
    fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
        self.0.score(query, passages)
    }

    fn fingerprint(&self) -> &str {
        self.0.fingerprint()
    }

    fn backend(&self) -> String {
        "coreml-gpu(b1)".into()
    }
}

/// The daemon swaps a faster reranker in under a running host: the status says so, and a client
/// that asked for the same model is served by it and never sent to load its own.
#[test]
fn a_reranker_swapped_in_under_a_host_is_the_one_that_scores_and_shows() {
    let dir = tempfile::tempdir().unwrap();
    let cpu = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let gpu = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let slot = Arc::new(Swappable::new(
        cpu.clone(),
        Box::new(|| anyhow::bail!("not asked to")),
    ));
    let _host = InferHost::start(dir.path(), held(embedder()), slot.clone(), 2, calm()).unwrap();
    let client = client_that_never_loads(dir.path());
    client.score("q", &["a".into()]).unwrap();
    assert_eq!(client.backend(), "cpu");
    slot.swap(Arc::new(OnGpu(gpu.clone())));
    assert_eq!(
        client.backend(),
        "coreml-gpu(b1)",
        "a client says what its host scores on"
    );
    client.score("q", &["a".into(), "b".into()]).unwrap();
    assert_eq!((cpu.calls(), gpu.calls()), (vec![1], vec![2]));
    let said = brain_index::infer::status(dir.path()).unwrap();
    assert_eq!(said.rerank_backend, "coreml-gpu(b1)");
}

/// The daemon swaps a GPU embedder in under a running host, and the status says so. A host from
/// before the field says nothing of it.
#[test]
fn an_embedder_swapped_in_under_a_host_shows_in_its_status() {
    let dir = tempfile::tempdir().unwrap();
    let slot = held(embedder());
    let scorer = Scorer::new(RERANK_MODEL_FINGERPRINT);
    let _host = InferHost::start(dir.path(), slot.clone(), scorer, 2, calm()).unwrap();
    let said = brain_index::infer::status(dir.path()).unwrap();
    assert_eq!(said.embed_backend, "cpu");
    // A timer of the test's own: which of two fakes is quicker is no matter of this computer.
    gpu::upgrade_embedder(
        &slot,
        &dir.path().join("directml"),
        |work: gpu::Work| work().map(|()| Duration::ZERO),
        || Ok((embedder(), "directml-gpu")),
    )
    .unwrap();
    let said = brain_index::infer::status(dir.path()).unwrap();
    assert_eq!(said.embed_backend, "directml-gpu");
    let mut older = serde_json::to_value(&said).unwrap();
    older.as_object_mut().unwrap().remove("embed_backend");
    let older: brain_index::infer::HostStatus = serde_json::from_value(older).unwrap();
    assert_eq!(older.embed_backend, "");
}
