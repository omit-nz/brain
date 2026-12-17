//! The cross-encoder on the computer's GPU: the same MiniLM as `rerank`, at full precision, on Core
//! ML or DirectML. The daemon starts on its CPU pool, fetches and loads this in the background, and
//! swaps it in when it judges as the model should; any failure leaves the pool where it is.

use std::fs;
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, PoisonError, RwLock};

use anyhow::{Context, anyhow, bail, ensure};
use brain_platform::Gpu;
use brain_platform::fs::{create_dir_private, remove, remove_any, replace_file};
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use sha2::{Digest, Sha256};

use crate::rerank::{GpuReranker, Reranker, Swappable};
use crate::search::RERANK_FLOOR;

/// The full-precision file the int8 one was made from, at the same pinned commit.
const MODEL_URL: &str = "https://huggingface.co/Xenova/ms-marco-MiniLM-L-6-v2/resolve/a09144355adeed5f58c8ed011d209bf8ee5a1fec/onnx/model.onnx";
const MODEL_SHA256: &str = "c623d0bcb99f4622beb413eaef00cfbe5db20df9f1dd982da4b4f26022881870";

/// Whether to start the GPU reranker: the computer supports it and nothing switches it off.
/// `BRAIN_RERANK_BACKEND` outranks the config's `[rerank] backend`; `cpu` in either keeps the pool.
pub fn enabled(supported: bool, env: Option<&str>, config: Option<&str>) -> bool {
    let named = env.filter(|e| !e.trim().is_empty()).or(config);
    supported && !named.is_some_and(|n| n.trim().eq_ignore_ascii_case("cpu"))
}

/// Where the compiled model is kept under `root`: a folder per file and shape, so a cache written
/// for another is never read.
pub fn cache_dir(root: &Path) -> PathBuf {
    root.join("coreml-cache")
        .join(format!("{}-b1-512", &MODEL_SHA256[..8]))
}

/// Removes every compiled model under `root` but this one's, which is whole by now.
fn prune_older(root: &Path) {
    let keep = cache_dir(root);
    let Ok(held) = fs::read_dir(keep.parent().unwrap_or(root)) else {
        return;
    };
    for entry in held.flatten() {
        if entry.path() != keep {
            let _ = remove_any(&entry.path());
        }
    }
}

/// Puts the file at `url` at `to` if its bytes are `sha256`, by a name of its own and a rename, so
/// a file there is whole or not there. Shells out to curl as the other models' downloads do.
fn fetch(url: &str, to: &Path, sha256: &str) -> anyhow::Result<()> {
    if is(to, sha256) {
        return Ok(());
    }
    let part = to.with_extension(format!("part-{}", std::process::id()));
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "-o"])
        .arg(&part)
        .arg(url)
        .status()
        .context("running curl")?;
    if !status.success() || !is(&part, sha256) {
        let _ = remove(&part);
        bail!("{url} could not be fetched as the pinned file ({status})");
    }
    replace_file(&part, to).context("moving the download into place")
}

fn is(path: &Path, sha256: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let (mut hash, mut chunk) = (Sha256::new(), vec![0u8; 1 << 16]);
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => hash.update(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    hash.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == sha256
}

/// The reranker on `gpu`, from the file `BRAIN_GPU_MODEL_PATH` names or the pinned one fetched into
/// `root`.
fn load_from(gpu: Gpu, root: &Path, url: &str) -> anyhow::Result<Arc<dyn Reranker>> {
    GpuReranker::reachable(gpu)?;
    let model = match std::env::var_os("BRAIN_GPU_MODEL_PATH").filter(|p| !p.is_empty()) {
        Some(own) => PathBuf::from(own),
        None => {
            create_dir_private(root).with_context(|| format!("making {}", root.display()))?;
            let model = root.join("model.onnx");
            fetch(url, &model, MODEL_SHA256)?;
            model
        }
    };
    let loaded = GpuReranker::load(gpu, &model, &cache_dir(root))?;
    prune_older(root);
    Ok(Arc::new(loaded))
}

/// Makes the reranker on `gpu` under `root` and swaps it in. Any failure, a panic included, leaves
/// `slot` as it was and says why.
pub fn run(slot: &Swappable, gpu: Gpu, root: &Path) -> anyhow::Result<()> {
    upgrade(slot, || load_from(gpu, root, MODEL_URL))
}

/// A question, a passage that answers it and one that does not. A reranker is trusted only when it
/// puts the two on their sides of the answer floor: a driver can run the model and get it wrong.
const WARM_QUERY: &str = "what is the capital of France";
const WARM_ANSWERS: &str = "Paris is the capital and largest city of France.";
const WARM_DOES_NOT: &str = "The ledger was carried over to the next page.";

fn upgrade(
    slot: &Swappable,
    load: impl FnOnce() -> anyhow::Result<Arc<dyn Reranker>>,
) -> anyhow::Result<()> {
    let next = panic::catch_unwind(AssertUnwindSafe(|| {
        let next = load()?;
        let warm = next.score(WARM_QUERY, &[WARM_ANSWERS.into(), WARM_DOES_NOT.into()])?;
        ensure!(
            matches!(warm.as_slice(), [Some(yes), Some(no)] if *yes >= RERANK_FLOOR && *no < RERANK_FLOOR),
            "{} scored a known answer and a known non-answer as {warm:?}",
            next.backend()
        );
        Ok(next)
    }))
    .map_err(|_| anyhow!("loading panicked"))??;
    slot.swap(next);
    Ok(())
}

/// The embedder a process holds: the CPU one for good, and a GPU one in front of it once one is
/// swapped in.
pub struct SwappableEmbedder {
    cpu: Arc<dyn EmbeddingProvider>,
    gpu: RwLock<Option<(Arc<dyn EmbeddingProvider>, &'static str)>>,
}

impl SwappableEmbedder {
    pub fn new(cpu: Arc<dyn EmbeddingProvider>) -> SwappableEmbedder {
        SwappableEmbedder {
            cpu,
            gpu: RwLock::default(),
        }
    }

    /// What embeds now.
    pub fn backend(&self) -> &'static str {
        self.current().map_or("cpu", |(_, backend)| backend)
    }

    fn current(&self) -> Option<(Arc<dyn EmbeddingProvider>, &'static str)> {
        self.gpu
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl EmbeddingProvider for SwappableEmbedder {
    /// A call the GPU fails, or answers with what is no vector, is the CPU's to answer, and takes
    /// the GPU out if the CPU can: texts neither takes say nothing against the GPU.
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let Some((gpu, backend)) = self.current() else {
            return self.cpu.embed_batch(texts);
        };
        if let Ok(vectors) = gpu.embed_batch(texts)
            && vectors.len() == texts.len()
            && vectors.iter().all(|v| {
                let norm: f32 = v.iter().map(|x| x * x).sum();
                v.len() == self.cpu.config().dim && norm.is_finite() && norm > 0.0
            })
        {
            return Ok(vectors);
        }
        let vectors = self.cpu.embed_batch(texts)?;
        let mut slot = self.gpu.write().unwrap_or_else(PoisonError::into_inner);
        if slot.take_if(|(held, _)| Arc::ptr_eq(held, &gpu)).is_some() {
            eprintln!("embedding is back on the CPU: the {backend} embedder failed a call");
        }
        Ok(vectors)
    }

    fn config(&self) -> &ModelConfig {
        self.cpu.config()
    }
}

/// Makes the embedder on DirectML and swaps it in. Any failure, a panic included, leaves `slot` as
/// it was and says why.
pub fn run_embedder(slot: &SwappableEmbedder) -> anyhow::Result<()> {
    upgrade_embedder(slot, crate::embed::on_directml)
}

/// What a GPU embedder is tried on before it is trusted: texts of different lengths in one run, so
/// padding is tried too, one past the model's window, and letters outside ASCII.
fn warm_texts() -> [String; 4] {
    [
        "when is the orchard pruned".into(),
        "Prune the orchard in July, while the trees are dormant. ".repeat(80),
        "Zoë signs off the café's invoices on Fridays.".into(),
        "brain".into(),
    ]
}

/// How close a GPU's vector must be to the CPU's for the same text. Vectors already in the index
/// were made on the CPU, and are compared with what this one makes.
const SAME_VECTOR: f32 = 0.999;

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

#[doc(hidden)]
pub fn upgrade_embedder(
    slot: &SwappableEmbedder,
    load: impl FnOnce() -> anyhow::Result<(Arc<dyn EmbeddingProvider>, &'static str)>,
) -> anyhow::Result<()> {
    let next = panic::catch_unwind(AssertUnwindSafe(|| {
        let (next, backend) = load()?;
        let texts = warm_texts();
        // All in one run, as notes are embedded, and one alone, as a search's query is.
        for run in [&texts[..], &texts[texts.len() - 1..]] {
            let (ours, theirs) = (slot.cpu.embed_batch(run)?, next.embed_batch(run)?);
            ensure!(
                ours.len() == theirs.len()
                    && ours.iter().zip(&theirs).all(|(ours, theirs)| {
                        ours.len() == theirs.len() && cosine(ours, theirs) >= SAME_VECTOR
                    }),
                "{backend} does not make the vectors the CPU makes"
            );
        }
        Ok((next, backend))
    }))
    .map_err(|_| anyhow!("loading panicked"))??;
    *slot.gpu.write().unwrap_or_else(PoisonError::into_inner) = Some(next);
    Ok(())
}

#[cfg(test)]
mod embedder_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Answers every text with `vector`, or fails where there is none, and counts its calls.
    struct Says {
        vector: Option<Vec<f32>>,
        calls: AtomicUsize,
        config: ModelConfig,
    }

    fn says(vector: Option<&[f32]>) -> Arc<Says> {
        Arc::new(Says {
            vector: vector.map(<[f32]>::to_vec),
            calls: AtomicUsize::new(0),
            config: ModelConfig::new("says".into(), 2, 512),
        })
    }

    impl EmbeddingProvider for Says {
        fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let vector = self.vector.clone().context("made to fail")?;
            Ok(vec![vector; texts.len()])
        }

        fn config(&self) -> &ModelConfig {
            &self.config
        }
    }

    fn with_gpu(cpu: &Arc<Says>, gpu: &Arc<Says>) -> SwappableEmbedder {
        let slot = SwappableEmbedder::new(cpu.clone());
        *slot.gpu.write().unwrap() = Some((gpu.clone(), "gpu"));
        slot
    }

    fn ask(slot: &SwappableEmbedder) -> anyhow::Result<Vec<Vec<f32>>> {
        slot.embed_batch(&["a".into(), "b".into()])
    }

    #[test]
    fn a_swapped_in_embedder_answers_and_the_cpu_is_not_asked() {
        let (cpu, gpu) = (says(Some(&[1.0, 0.0])), says(Some(&[0.0, 1.0])));
        let slot = with_gpu(&cpu, &gpu);
        assert_eq!(ask(&slot).unwrap(), [[0.0, 1.0], [0.0, 1.0]]);
        assert_eq!(
            (slot.backend(), cpu.calls.load(Ordering::SeqCst)),
            ("gpu", 0)
        );
    }

    #[test]
    fn a_call_the_gpu_fails_is_answered_by_the_cpu_and_the_gpu_is_taken_out() {
        for bad in [
            None,
            Some(&[f32::NAN, 0.0][..]),
            Some(&[f32::INFINITY, 0.0][..]),
            Some(&[0.0, 0.0][..]),
            Some(&[1.0][..]),
        ] {
            let (cpu, gpu) = (says(Some(&[1.0, 0.0])), says(bad));
            let slot = with_gpu(&cpu, &gpu);
            assert_eq!(ask(&slot).unwrap(), [[1.0, 0.0], [1.0, 0.0]], "{bad:?}");
            assert_eq!(slot.backend(), "cpu", "{bad:?}");
            ask(&slot).unwrap();
            assert_eq!(gpu.calls.load(Ordering::SeqCst), 1, "{bad:?}");
        }
    }

    /// Answers as `Says` does, one vector short, or with another vector for a text on its own.
    struct Odd(Arc<Says>, fn(&mut Vec<Vec<f32>>));

    impl EmbeddingProvider for Odd {
        fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            let mut vectors = self.0.embed_batch(texts)?;
            (self.1)(&mut vectors);
            Ok(vectors)
        }

        fn config(&self) -> &ModelConfig {
            self.0.config()
        }
    }

    #[test]
    fn a_reply_a_vector_short_is_the_cpus_to_answer() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let short = Odd(says(Some(&[0.0, 1.0])), |v| {
            v.pop();
        });
        *slot.gpu.write().unwrap() = Some((Arc::new(short), "gpu"));
        assert_eq!(ask(&slot).unwrap(), [[1.0, 0.0], [1.0, 0.0]]);
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn an_embedder_wrong_only_for_a_text_on_its_own_is_not_swapped_in() {
        // A search query is one short text, a shape of its own to a GPU.
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let odd = Odd(says(Some(&[1.0, 0.0])), |v| {
            if v.len() == 1 {
                v[0] = vec![0.0, 1.0];
            }
        });
        assert!(upgrade_embedder(&slot, || Ok((Arc::new(odd), "gpu"))).is_err());
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn a_call_both_fail_is_the_texts_fault_and_the_gpu_stays() {
        let (cpu, gpu) = (says(None), says(None));
        let slot = with_gpu(&cpu, &gpu);
        assert!(ask(&slot).is_err());
        assert_eq!(slot.backend(), "gpu");
    }

    #[test]
    fn an_embedder_that_agrees_with_the_cpu_is_swapped_in() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        upgrade_embedder(&slot, || Ok((says(Some(&[0.9999, 0.01])), "gpu"))).unwrap();
        assert_eq!(slot.backend(), "gpu");
    }

    #[test]
    fn an_embedder_that_does_not_agree_with_the_cpu_is_not_swapped_in() {
        // Cosines of 0.995, 0 and -1 to the CPU's vector, then no number, no length and another width.
        for wrong in [
            &[0.995, 0.0999][..],
            &[0.0, 1.0],
            &[-1.0, 0.0],
            &[f32::NAN, 0.0],
            &[0.0, 0.0],
            &[1.0],
        ] {
            let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
            assert!(
                upgrade_embedder(&slot, || Ok((says(Some(wrong)), "gpu"))).is_err(),
                "{wrong:?}"
            );
            assert_eq!(slot.backend(), "cpu", "{wrong:?}");
        }
    }

    #[test]
    fn an_embedder_that_fails_to_load_to_run_or_panics_leaves_the_cpu() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        assert!(upgrade_embedder(&slot, || Err(anyhow!("no gpu"))).is_err());
        assert!(upgrade_embedder(&slot, || Ok((says(None), "gpu"))).is_err());
        assert!(upgrade_embedder(&slot, || panic!("a made-up failure of DirectML")).is_err());
        assert_eq!(slot.backend(), "cpu");
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        write_atomic(
            path.parent().unwrap(),
            Path::new(path.file_name().unwrap()),
            bytes,
            Privacy::Normal,
        )
        .unwrap();
    }

    /// Scores `answer` for each passage, or fails them as `answer` is `None`.
    struct Fixed(Option<f64>, &'static str);

    impl Reranker for Fixed {
        fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            Ok(passages
                .iter()
                .map(|p| {
                    if p == WARM_DOES_NOT {
                        self.0.map(|_| -1.0)
                    } else {
                        self.0
                    }
                })
                .collect())
        }

        fn fingerprint(&self) -> &str {
            "model"
        }

        fn backend(&self) -> String {
            self.1.into()
        }
    }

    fn slot() -> Swappable {
        Swappable::new(
            Arc::new(Fixed(Some(1.0), "cpu")),
            Box::new(|| Ok(Arc::new(Fixed(Some(1.0), "cpu")))),
        )
    }

    fn asked(slot: &Swappable) -> Option<f64> {
        slot.score("q", &["a".to_string()]).unwrap()[0]
    }

    #[test]
    fn a_reranker_that_answers_is_swapped_in() {
        let slot = slot();
        upgrade(&slot, || Ok(Arc::new(Fixed(Some(2.0), "gpu")))).unwrap();
        assert_eq!((asked(&slot), slot.backend().as_str()), (Some(2.0), "gpu"));
    }

    #[test]
    fn a_reranker_that_scores_on_the_wrong_side_is_not_swapped_in() {
        // A driver can run the model and get it wrong: everything an answer, or nothing one.
        for constant in [2.0, -2.0, f64::NAN] {
            struct Constant(f64);
            impl Reranker for Constant {
                fn score(&self, _: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
                    Ok(vec![Some(self.0); passages.len()])
                }
                fn fingerprint(&self) -> &str {
                    "model"
                }
                fn backend(&self) -> String {
                    "gpu".into()
                }
            }
            let slot = slot();
            assert!(upgrade(&slot, || Ok(Arc::new(Constant(constant)))).is_err());
            assert_eq!(slot.backend(), "cpu", "{constant}");
        }
    }

    #[test]
    fn nothing_is_fetched_for_a_gpu_that_cannot_be_reached() {
        // Where DirectML cannot be had, for want of its DLL or of a GPU, the refusal comes before the folder for the 91 MB model is so much as made.
        if GpuReranker::reachable(Gpu::DirectMl).is_ok() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        assert!(load_from(Gpu::DirectMl, &root, "file:///nowhere").is_err());
        assert!(!root.exists());
    }

    #[test]
    fn a_load_that_fails_leaves_the_pool() {
        let slot = slot();
        assert!(upgrade(&slot, || Err(anyhow!("no gpu"))).is_err());
        assert_eq!((asked(&slot), slot.backend().as_str()), (Some(1.0), "cpu"));
    }

    #[test]
    fn a_load_that_panics_leaves_the_pool() {
        let slot = slot();
        let said = upgrade(&slot, || panic!("a made-up failure of Core ML"));
        assert!(said.is_err());
        assert_eq!(asked(&slot), Some(1.0));
    }

    #[test]
    fn a_warm_up_that_panics_leaves_the_pool() {
        struct Panics;
        impl Reranker for Panics {
            fn score(&self, _: &str, _: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
                panic!("a made-up failure of the first run")
            }
            fn fingerprint(&self) -> &str {
                "model"
            }
        }
        let slot = slot();
        assert!(upgrade(&slot, || Ok(Arc::new(Panics))).is_err());
        assert_eq!(asked(&slot), Some(1.0));
    }

    #[test]
    fn a_warm_up_that_fails_or_scores_nothing_leaves_the_pool() {
        struct Errs;
        impl Reranker for Errs {
            fn score(&self, _: &str, _: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
                Err(anyhow!("the first run failed"))
            }
            fn fingerprint(&self) -> &str {
                "model"
            }
        }
        let slot = slot();
        assert!(upgrade(&slot, || Ok(Arc::new(Errs))).is_err());
        assert!(upgrade(&slot, || Ok(Arc::new(Fixed(None, "gpu")))).is_err());
        assert_eq!((asked(&slot), slot.backend().as_str()), (Some(1.0), "cpu"));
    }

    #[test]
    fn a_search_during_a_slow_load_is_answered_by_the_pool() {
        let slot = Arc::new(slot());
        let loading = Arc::clone(&slot);
        let (started, starts) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let load = std::thread::spawn(move || {
            upgrade(&loading, || {
                started.send(()).unwrap();
                held.recv_timeout(Duration::from_secs(10))?;
                Ok(Arc::new(Fixed(Some(2.0), "gpu")))
            })
        });
        starts.recv_timeout(Duration::from_secs(10)).unwrap();
        let at = Instant::now();
        assert_eq!(asked(&slot), Some(1.0));
        assert!(at.elapsed() < Duration::from_secs(1));
        release.send(()).unwrap();
        load.join().unwrap().unwrap();
        assert_eq!(asked(&slot), Some(2.0));
    }

    #[test]
    fn it_is_off_where_it_is_not_supported_or_switched_off() {
        assert!(enabled(true, None, None));
        assert!(enabled(true, None, Some("auto")));
        assert!(!enabled(false, None, None));
        assert!(!enabled(true, Some("cpu"), None));
        assert!(!enabled(true, None, Some("cpu")));
        // The environment outranks the config in both directions.
        assert!(enabled(true, Some("auto"), Some("cpu")));
        // An empty variable names nothing, and the word is not case sensitive.
        assert!(!enabled(true, Some(""), Some("cpu")));
        assert!(!enabled(true, Some(" CPU "), None));
        assert!(!enabled(true, Some("cpu"), Some("auto")));
    }

    #[test]
    fn a_compile_is_kept_by_its_file_and_shape_and_the_older_ones_go() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("coreml-cache/0badbeef-b8-512");
        create_dir_private(&old).unwrap();
        write_atomic(&old, Path::new("part"), b"x", Privacy::Normal).unwrap();
        let held = cache_dir(root.path());
        create_dir_private(&held).unwrap();
        prune_older(root.path());
        assert!(held.is_dir());
        assert!(!old.exists());
        assert!(held.ends_with("c623d0bc-b1-512"));
    }

    #[test]
    fn a_download_is_kept_only_when_its_bytes_are_the_pinned_ones() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from.onnx");
        write(&from, b"the model");
        let path = from.display().to_string().replace('\\', "/");
        let url = if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };
        let sha = Sha256::digest(b"the model")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let to = dir.path().join("model.onnx");
        fetch(&url, &to, &"0".repeat(64)).unwrap_err();
        assert!(!to.exists(), "a wrong file is not kept");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no part left");
        fetch(&url, &to, &sha).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"the model");
        // Held and whole: no second fetch, so a url that no longer answers is no matter.
        fetch("file:///nowhere", &to, &sha).unwrap();
        // Bytes of another file at the name are replaced, never read.
        write(&to, b"another");
        fetch(&url, &to, &sha).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"the model");
    }
}
