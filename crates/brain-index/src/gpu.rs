//! The models on the computer's GPU. The cross-encoder is the same MiniLM as `rerank`, at full
//! precision, on Core ML or DirectML. The embedder, on DirectML alone, is the CPU's own bge-small
//! file. The daemon starts on the CPU, fetches and loads each in the background, and swaps it in
//! when it judges or embeds as the CPU does, on DirectML no slower; any failure leaves the CPU
//! where it is.

use std::fs;
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail, ensure};
use brain_platform::Gpu;
use brain_platform::fs::{
    Privacy, create_dir_private, remove, remove_any, replace_file, write_atomic,
};
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use ll_core::models::bge_small::ensure_model;
use sha2::{Digest, Sha256};

use crate::rerank::{GpuReranker, Reranker, Swappable};
use crate::search::{RERANK_FLOOR, RERANK_TOP};

/// The full-precision file the int8 one was made from, at the same pinned commit.
const MODEL_URL: &str = "https://huggingface.co/Xenova/ms-marco-MiniLM-L-6-v2/resolve/a09144355adeed5f58c8ed011d209bf8ee5a1fec/onnx/model.onnx";
const MODEL_SHA256: &str = "c623d0bcb99f4622beb413eaef00cfbe5db20df9f1dd982da4b4f26022881870";

/// Whether to put the models on `gpu`. `BRAIN_RERANK_BACKEND` outranks the config's
/// `[rerank] backend`. Core ML is on unless that says `cpu`. DirectML is off unless it says
/// `directml`: it may report usage to Microsoft, so only the person's own yes loads it.
pub fn enabled(gpu: Gpu, env: Option<&str>, config: Option<&str>) -> bool {
    let named = env
        .filter(|e| !e.trim().is_empty())
        .or(config)
        .map(str::trim);
    let is = |backend: &str| named.is_some_and(|n| n.eq_ignore_ascii_case(backend));
    match gpu {
        Gpu::CoreMl => !is("cpu"),
        Gpu::DirectMl => is("directml"),
    }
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

/// The steps of loading on the GPU, each with a mark of its own: one that returns takes only its
/// own mark away, so it never clears the count of another that did not.
const REACH: &str = "rerank-reach";
const LOAD: &str = "rerank-load";
const EMBED_REACH: &str = "embed-reach";
const EMBED_LOAD: &str = "embed-load";
const STEPS: [&str; 4] = [REACH, LOAD, EMBED_REACH, EMBED_LOAD];

/// How many starts in a row may not come back from a step before the GPU is left alone. One is
/// what an ordinary quit during a load looks like.
const REFUSE_AT: u64 = 2;

/// Where the mark of `step` running on the GPU under `root` is kept.
fn mark(root: &Path, step: &str) -> PathBuf {
    root.with_extension(format!("loading-{}-{step}", env!("CARGO_PKG_VERSION")))
}

/// How many starts in a row did not come back from the step: the mark holds a byte for each.
fn cut_short(mark: &Path) -> u64 {
    fs::metadata(mark).map_or(0, |held| held.len())
}

/// Runs `native`, a step of loading on the GPU, with the step's mark on disk. A driver can take the
/// process down in there, which nothing here catches, and so can an ordinary quit, so one start
/// that did not come back is let pass and two in a row from any step end it for this version. A
/// panic is caught, and takes the mark with it. Calls made after the swap carry no mark.
fn marked<T>(
    root: &Path,
    step: &str,
    native: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    // A daemon that starts over on another folder does not wait for its last load, whose mark
    // would read as a start that did not come back.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(held) = STEPS
        .map(|step| mark(root, step))
        .iter()
        .find(|held| cut_short(held) >= REFUSE_AT)
    {
        bail!(
            "two starts in a row did not come back from loading the GPU, so this version leaves it alone (delete {} to try again)",
            held.display()
        );
    }
    let mark = mark(root, step);
    let count = vec![b'.'; cut_short(&mark) as usize + 1];
    let held = mark.parent().unwrap_or(root);
    let name = Path::new(mark.file_name().unwrap_or_default());
    // Only a folder that is not there is made: the person's `models` folder may be a link.
    let made = if held.is_dir() {
        Ok(())
    } else {
        create_dir_private(held)
    };
    made.and_then(|()| write_atomic(held, name, &count, Privacy::Normal))
        .with_context(|| format!("writing {}", mark.display()))?;
    let done = panic::catch_unwind(AssertUnwindSafe(native));
    let gone = remove(&mark);
    let value = done.map_err(|_| anyhow!("loading panicked"))??;
    gone.with_context(|| format!("removing {}", mark.display()))?;
    Ok(value)
}

/// What `reach` gets from the GPU's libraries and the model `fetch` brings, which is only asked
/// for where the GPU was reached. No mark is held over the fetch, which an ordinary shutdown may
/// cut.
fn reach_then_fetch<R, M>(
    root: &Path,
    step: &str,
    reach: impl FnOnce() -> anyhow::Result<R>,
    fetch: impl FnOnce() -> anyhow::Result<M>,
) -> anyhow::Result<(R, M)> {
    let reached = marked(root, step, reach)?;
    Ok((reached, fetch()?))
}

/// The file `BRAIN_GPU_MODEL_PATH` names, or the pinned one fetched into `root`.
fn pinned(root: &Path, url: &str) -> anyhow::Result<PathBuf> {
    if let Some(own) = std::env::var_os("BRAIN_GPU_MODEL_PATH").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(own));
    }
    create_dir_private(root).with_context(|| format!("making {}", root.display()))?;
    let model = root.join("model.onnx");
    fetch(url, &model, MODEL_SHA256)?;
    Ok(model)
}

/// Makes the reranker on `gpu` under `root` and swaps it in. `embedder` embeds nothing while the
/// two are timed. Any failure, a panic included, leaves `slot` as it was and says why.
pub fn run(
    slot: &Swappable,
    embedder: &SwappableEmbedder,
    gpu: Gpu,
    root: &Path,
) -> anyhow::Result<()> {
    let ((), model) = reach_then_fetch(
        root,
        REACH,
        || GpuReranker::reachable(gpu),
        || pinned(root, MODEL_URL),
    )?;
    upgrade(slot, embedder, gpu, root, second_run, || {
        let loaded = GpuReranker::load(gpu, &model, &cache_dir(root))?;
        prune_older(root);
        Ok(Arc::new(loaded))
    })
}

/// One run of the work to be timed.
#[doc(hidden)]
pub type Work<'a> = &'a mut dyn FnMut() -> anyhow::Result<()>;

/// How long the second of two runs of `work` takes: the first pays for what later ones do not.
fn second_run(work: Work) -> anyhow::Result<Duration> {
    work()?;
    let at = Instant::now();
    work()?;
    Ok(at.elapsed())
}

/// A question, a passage that answers it and one that does not. A reranker is trusted only when it
/// puts the two on their sides of the answer floor: a driver can run the model and get it wrong.
const WARM_QUERY: &str = "what is the capital of France";
const WARM_ANSWERS: &str = "Paris is the capital and largest city of France.";
const WARM_DOES_NOT: &str = "The ledger was carried over to the next page.";

/// Keeps the CPU unless `gpu` does in no longer, by `time`, what took the CPU `cpu`.
fn no_slower(
    time: &mut impl FnMut(Work) -> anyhow::Result<Duration>,
    backend: &str,
    cpu: Duration,
    gpu: Work,
) -> anyhow::Result<()> {
    let gpu = time(gpu).with_context(|| format!("timing {backend}"))?;
    ensure!(
        gpu <= cpu,
        "{backend} is slower than the CPU: {gpu:.1?} against {cpu:.1?}"
    );
    Ok(())
}

/// A search's pairs, to time the two rerankers on: notes of a few lengths, and as many as a search
/// scores, since a GPU's time grows with each one and a pool's does not.
fn timed_passages() -> Vec<String> {
    let notes = [
        "Orchard\nPrune the orchard in July, while the trees are dormant.\n".into(),
        "Invoices\nThe café's invoices are signed off on Fridays by whoever opens. A late one waits for the next week, and the supplier is told.\n".into(),
        format!(
            "Minutes\n{}",
            "The ledger was carried over to the next page, and the totals were read back. "
                .repeat(6)
        ),
        format!(
            "Handbook\n{}",
            "Check the pump, log the reading and close the valve before the shift ends. "
                .repeat(20)
        ),
    ];
    notes.into_iter().cycle().take(RERANK_TOP).collect()
}

fn upgrade(
    slot: &Swappable,
    embedder: &SwappableEmbedder,
    gpu: Gpu,
    root: &Path,
    time: impl FnMut(Work) -> anyhow::Result<Duration>,
    load: impl FnOnce() -> anyhow::Result<Arc<dyn Reranker>>,
) -> anyhow::Result<()> {
    let mut time = embedder.alone(time);
    let passages = timed_passages();
    let score = |with: &dyn Reranker| with.score(WARM_QUERY, &passages).map(drop);
    // The pool is what `slot` still holds. It is timed before the mark: a quit in there says
    // nothing of the GPU.
    let pool = match gpu {
        Gpu::DirectMl => Some(time(&mut || score(slot)).context("timing the CPU")?),
        Gpu::CoreMl => None,
    };
    let next = marked(root, LOAD, || {
        let next = load()?;
        let warm = next.score(WARM_QUERY, &[WARM_ANSWERS.into(), WARM_DOES_NOT.into()])?;
        ensure!(
            matches!(warm.as_slice(), [Some(yes), Some(no)] if *yes >= RERANK_FLOOR && *no < RERANK_FLOOR),
            "{} scored a known answer and a known non-answer as {warm:?}",
            next.backend()
        );
        if let Some(pool) = pool {
            no_slower(&mut time, &next.backend(), pool, &mut || score(&*next))?;
        }
        Ok(next)
    })?;
    slot.swap(next);
    Ok(())
}

/// The embedder a process holds: the CPU one for good, and a GPU one in front of it once one is
/// swapped in.
pub struct SwappableEmbedder {
    cpu: Arc<dyn EmbeddingProvider>,
    gpu: RwLock<Option<(Arc<dyn EmbeddingProvider>, &'static str)>>,
    /// Held to read by every call, and to write while a GPU is timed against the CPU.
    timing: RwLock<()>,
}

impl SwappableEmbedder {
    pub fn new(cpu: Arc<dyn EmbeddingProvider>) -> SwappableEmbedder {
        SwappableEmbedder {
            cpu,
            gpu: RwLock::default(),
            timing: RwLock::default(),
        }
    }

    /// `time`, with nothing embedded here while it runs. The CPU embeds one call at a time, so a
    /// time taken beside indexing would include the wait for it, and favour the GPU.
    fn alone(
        &self,
        mut time: impl FnMut(Work) -> anyhow::Result<Duration>,
    ) -> impl FnMut(Work) -> anyhow::Result<Duration> {
        move |work| {
            let _alone = self.timing.write().unwrap_or_else(PoisonError::into_inner);
            time(work)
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

/// `gpu`'s vectors for `texts`, or why they are not to be used.
fn answer(
    gpu: &dyn EmbeddingProvider,
    texts: &[String],
    dim: usize,
) -> anyhow::Result<Vec<Vec<f32>>> {
    // A panic on the daemon's loop would end it, and the next start would bind the same GPU.
    let vectors = panic::catch_unwind(AssertUnwindSafe(|| gpu.embed_batch(texts)))
        .map_err(|_| anyhow!("it panicked"))??;
    let usable = vectors.iter().all(|v| {
        let norm: f32 = v.iter().map(|x| x * x).sum();
        v.len() == dim && norm.is_finite() && norm > 0.0
    });
    anyhow::ensure!(
        usable && vectors.len() == texts.len(),
        "its {} vectors for {} texts have the wrong count, width or length",
        vectors.len(),
        texts.len()
    );
    Ok(vectors)
}

impl EmbeddingProvider for SwappableEmbedder {
    /// A call the GPU fails or panics on, or answers with what is no vector, is the CPU's to
    /// answer, and takes the GPU out if the CPU can: texts neither takes say nothing against the
    /// GPU.
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let _beside = self.timing.read().unwrap_or_else(PoisonError::into_inner);
        let Some((gpu, backend)) = self.current() else {
            return self.cpu.embed_batch(texts);
        };
        let why = match answer(&*gpu, texts, self.cpu.config().dim) {
            Ok(vectors) => return Ok(vectors),
            Err(why) => why,
        };
        let vectors = self.cpu.embed_batch(texts)?;
        let mut slot = self.gpu.write().unwrap_or_else(PoisonError::into_inner);
        if slot.take_if(|(held, _)| Arc::ptr_eq(held, &gpu)).is_some() {
            eprintln!(
                "embedding is back on the CPU: the {backend} embedder failed a call: {why:#}"
            );
        }
        Ok(vectors)
    }

    fn config(&self) -> &ModelConfig {
        self.cpu.config()
    }
}

/// Makes the embedder on DirectML and swaps it in, with marks of its own beside the reranker's for
/// `root`: a GPU that took the process down while loading either model is left alone for both. Any
/// failure, a panic included, leaves `slot` as it was and says why.
pub fn run_embedder(slot: &SwappableEmbedder, root: &Path) -> anyhow::Result<()> {
    let (builder, (model, tokenizer)) = reach_then_fetch(
        root,
        EMBED_REACH,
        crate::embed::directml_builder,
        ensure_model,
    )?;
    upgrade_embedder(slot, root, second_run, || {
        crate::embed::on_directml(builder, &model, &tokenizer)
    })
}

/// What a GPU embedder is tried and timed on before it is trusted, each in one run: texts of
/// different lengths, so padding is tried, one past the model's window and letters outside ASCII;
/// notes of a middle width, as most of an index run is; and one alone behind the query prefix, as
/// a search sends it.
fn warm_runs(config: &ModelConfig) -> [Vec<String>; 3] {
    let pruning = "Prune the orchard in July, while the trees are dormant. ";
    let query = "when is the orchard pruned";
    [
        vec![
            query.into(),
            pruning.repeat(80),
            "Zoë signs off the café's invoices on Fridays.".into(),
            "brain".into(),
        ],
        vec![pruning.repeat(15); 8],
        vec![format!(
            "{}{query}",
            config.query_prefix.as_deref().unwrap_or_default()
        )],
    ]
}

/// Queries of a new width each call, as searches are. The runs above are timed at a shape met
/// twice before, and a GPU can be much slower at one it has not met.
fn new_widths<'a>(
    embedder: &'a dyn EmbeddingProvider,
    prefix: &'a str,
) -> impl FnMut() -> anyhow::Result<()> + 'a {
    // In words, past the width of the query compared above.
    let mut words = 16;
    move || {
        words += 1;
        let query = format!("{prefix}{}", "orchard ".repeat(words));
        embedder.embed_batch(&[query]).map(drop)
    }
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
    root: &Path,
    time: impl FnMut(Work) -> anyhow::Result<Duration>,
    load: impl FnOnce() -> anyhow::Result<(Arc<dyn EmbeddingProvider>, &'static str)>,
) -> anyhow::Result<()> {
    let mut time = slot.alone(time);
    // The CPU's part comes before the mark: a quit in it says nothing of the GPU.
    let runs = warm_runs(slot.cpu.config());
    let tried = runs
        .iter()
        .map(|run| {
            let ours = slot.cpu.embed_batch(run)?;
            let took = time(&mut || slot.cpu.embed_batch(run).map(drop));
            Ok((run, ours, took.context("timing the CPU")?))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let prefix = slot
        .cpu
        .config()
        .query_prefix
        .as_deref()
        .unwrap_or_default();
    let cpu_new = time(&mut new_widths(&*slot.cpu, prefix)).context("timing the CPU")?;
    let next = marked(root, EMBED_LOAD, || {
        let (next, backend) = load()?;
        for (run, ours, took) in &tried {
            let theirs = next.embed_batch(run)?;
            ensure!(
                ours.len() == theirs.len()
                    && ours.iter().zip(&theirs).all(|(ours, theirs)| {
                        ours.len() == theirs.len() && cosine(ours, theirs) >= SAME_VECTOR
                    }),
                "{backend} does not make the vectors the CPU makes"
            );
            no_slower(&mut time, backend, *took, &mut || {
                next.embed_batch(run).map(drop)
            })?;
        }
        no_slower(&mut time, backend, cpu_new, &mut new_widths(&*next, prefix))?;
        Ok((next, backend))
    })?;
    *slot.gpu.write().unwrap_or_else(PoisonError::into_inner) = Some(next);
    Ok(())
}

#[cfg(test)]
mod embedder_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use brain_platform::fs::{Privacy, write_atomic};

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
            config: ModelConfig {
                query_prefix: Some("query: ".into()),
                ..ModelConfig::new("says".into(), 2, 512)
            },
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

    /// `upgrade_embedder` with a GPU that times as the CPU does, over a folder of its own.
    fn upgraded(
        slot: &SwappableEmbedder,
        load: impl FnOnce() -> anyhow::Result<(Arc<dyn EmbeddingProvider>, &'static str)>,
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        upgrade_embedder(slot, &dir.path().join("directml"), alike, load)
    }

    fn alike(work: Work) -> anyhow::Result<Duration> {
        work()?;
        Ok(Duration::from_millis(5))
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

    #[test]
    fn a_call_the_gpu_panics_on_is_answered_by_the_cpu_and_the_gpu_is_taken_out() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let panics = Odd(says(Some(&[0.0, 1.0])), |_| {
            panic!("a made-up failure of the driver")
        });
        *slot.gpu.write().unwrap() = Some((Arc::new(panics), "gpu"));
        assert_eq!(ask(&slot).unwrap(), [[1.0, 0.0], [1.0, 0.0]]);
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn an_embedder_wrong_only_for_a_run_of_middle_width_is_not_swapped_in() {
        // Notes of a couple of hundred tokens, eight to a run, as an index run mostly is.
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let odd = Odd(says(Some(&[1.0, 0.0])), |v| {
            if v.len() == 8 {
                v[7] = vec![0.0, 1.0];
            }
        });
        assert!(upgraded(&slot, || Ok((Arc::new(odd), "gpu"))).is_err());
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn the_text_tried_alone_is_a_query_as_a_search_sends_it() {
        /// Keeps the texts it was given on their own.
        struct Alone(Arc<Says>, Arc<std::sync::Mutex<Vec<String>>>);
        impl EmbeddingProvider for Alone {
            fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
                if let [one] = texts {
                    self.1.lock().unwrap().push(one.clone());
                }
                self.0.embed_batch(texts)
            }
            fn config(&self) -> &ModelConfig {
                self.0.config()
            }
        }
        let asked = Arc::default();
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let gpu = Alone(says(Some(&[1.0, 0.0])), Arc::clone(&asked));
        upgraded(&slot, || Ok((Arc::new(gpu), "gpu"))).unwrap();
        let asked = asked.lock().unwrap();
        assert!(
            !asked.is_empty() && asked.iter().all(|a| a.starts_with("query: ")),
            "{asked:?}"
        );
        // The last is the one of a new width: past the width of the one compared.
        let words = |at: Option<&String>| at.unwrap().split_whitespace().count();
        assert!(words(asked.last()) > words(asked.first()), "{asked:?}");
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
        assert!(upgraded(&slot, || Ok((Arc::new(odd), "gpu"))).is_err());
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn a_call_both_fail_is_the_texts_fault_and_the_gpu_stays() {
        let (cpu, gpu) = (says(None), says(None));
        let slot = with_gpu(&cpu, &gpu);
        assert!(ask(&slot).is_err());
        assert_eq!(slot.backend(), "gpu");
    }

    /// The line that says the GPU was given up is all there is to tell a lost device from a bad
    /// vector on a computer we do not have.
    #[test]
    fn a_gpu_embedder_that_is_given_up_says_what_it_did() {
        let texts = ["a".to_string()];
        let why = |vector: Option<&[f32]>| {
            format!("{:#}", answer(&*says(vector), &texts, 2).unwrap_err())
        };
        assert!(why(None).contains("made to fail"), "{}", why(None));
        let empty = why(Some(&[0.0, 0.0]));
        assert!(empty.contains("1 vectors for 1 texts"), "{empty}");
    }

    #[test]
    fn an_embedder_that_agrees_with_the_cpu_is_swapped_in() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        upgraded(&slot, || Ok((says(Some(&[0.9999, 0.01])), "gpu"))).unwrap();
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
                upgraded(&slot, || Ok((says(Some(wrong)), "gpu"))).is_err(),
                "{wrong:?}"
            );
            assert_eq!(slot.backend(), "cpu", "{wrong:?}");
        }
    }

    #[test]
    fn an_embedder_that_fails_to_load_to_run_or_panics_leaves_the_cpu() {
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        assert!(upgraded(&slot, || Err(anyhow!("no gpu"))).is_err());
        assert!(upgraded(&slot, || Ok((says(None), "gpu"))).is_err());
        assert!(upgraded(&slot, || panic!("a made-up failure of DirectML")).is_err());
        assert_eq!(slot.backend(), "cpu");
    }

    /// Who embedded how many texts, for a timer that goes by it and not by a clock.
    type Log = Arc<std::sync::Mutex<Vec<(&'static str, usize)>>>;

    /// Answers as `Says` does, keeps who was asked for how many, and fails a call `fails` picks by
    /// what was kept before it.
    struct Logged(&'static str, Arc<Says>, Log, Fails);

    impl EmbeddingProvider for Logged {
        fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            let mut log = self.2.lock().unwrap();
            log.push((self.0, texts.len()));
            anyhow::ensure!(!(self.3)(&log), "{} is made to fail", self.0);
            self.1.embed_batch(texts)
        }

        fn config(&self) -> &ModelConfig {
            self.1.config()
        }
    }

    /// Whether a call is made to fail, by who has embedded what so far.
    type Fails = fn(&[(&str, usize)]) -> bool;

    const NEVER: Fails = |_| false;

    /// Upgrades a CPU to a GPU that agrees with it, timed by `ms`: what the run of so many texts
    /// takes on the one asked, or none where it cannot be timed.
    fn raced(
        fails: [Fails; 2],
        ms: impl Fn(&str, usize) -> Option<u64>,
    ) -> (anyhow::Result<()>, &'static str, Log) {
        let log = Log::default();
        let one = |name, fails| {
            let says = says(Some(&[1.0, 0.0]));
            Arc::new(Logged(name, says, log.clone(), fails))
        };
        let slot = SwappableEmbedder::new(one("cpu", fails[0]));
        let gpu = one("gpu", fails[1]);
        let dir = tempfile::tempdir().unwrap();
        let timed = log.clone();
        let said = upgrade_embedder(
            &slot,
            &dir.path().join("directml"),
            |work: Work| {
                work()?;
                let (who, texts) = *timed.lock().unwrap().last().unwrap();
                Ok(Duration::from_millis(ms(who, texts).context("no clock")?))
            },
            || Ok((gpu, "gpu")),
        );
        (said, slot.backend(), log)
    }

    #[test]
    fn a_gpu_embedder_no_slower_on_every_run_is_swapped_in() {
        for gpu_ms in [1, 5] {
            let (said, backend, log) = raced([NEVER, NEVER], |who, _| {
                Some(if who == "cpu" { 5 } else { gpu_ms })
            });
            said.unwrap();
            assert_eq!(backend, "gpu", "{gpu_ms}");
            // Each run is made to be compared and again to be timed: all of the CPU's, then the GPU's.
            // Then one query of a new width.
            let all = |who| {
                let runs = [4, 8, 1].map(|texts| [(who, texts); 2]).concat();
                [runs, vec![(who, 1)]].concat()
            };
            assert_eq!(*log.lock().unwrap(), [all("cpu"), all("gpu")].concat());
        }
    }

    #[test]
    fn a_gpu_embedder_slower_on_any_one_run_is_not_swapped_in() {
        for slow in [4, 8, 1] {
            let (said, backend, _) = raced([NEVER, NEVER], |who, texts| {
                Some(if who == "gpu" && texts == slow { 6 } else { 5 })
            });
            let why = format!("{:#}", said.unwrap_err());
            assert!(why.starts_with("gpu is slower than the CPU: "), "{why}");
            assert_eq!(backend, "cpu", "{slow}");
        }
    }

    /// Adds what a call costs to a clock: `.2` at a shape not met before, else `.3`.
    struct Costs(
        Arc<Says>,
        Arc<AtomicUsize>,
        usize,
        usize,
        std::sync::Mutex<Vec<(usize, usize)>>,
    );

    impl EmbeddingProvider for Costs {
        fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
            let width = texts.iter().map(String::len).max().unwrap_or(0);
            let shape = (texts.len(), width);
            let mut met = self.4.lock().unwrap();
            let cost = if met.contains(&shape) { self.3 } else { self.2 };
            met.push(shape);
            self.1.fetch_add(cost, Ordering::SeqCst);
            self.0.embed_batch(texts)
        }
        fn config(&self) -> &ModelConfig {
            self.0.config()
        }
    }

    #[test]
    fn a_gpu_slow_at_each_new_width_is_not_swapped_in() {
        let clock = Arc::new(AtomicUsize::new(0));
        let one = |new, met| {
            let says = says(Some(&[1.0, 0.0]));
            Arc::new(Costs(
                says,
                Arc::clone(&clock),
                new,
                met,
                Default::default(),
            ))
        };
        let slot = SwappableEmbedder::new(one(5, 5));
        let gpu = one(100, 1);
        let dir = tempfile::tempdir().unwrap();
        let second = |work: Work| {
            work()?;
            let at = clock.load(Ordering::SeqCst);
            work()?;
            let took = clock.load(Ordering::SeqCst) - at;
            Ok(Duration::from_millis(took as u64))
        };
        let said = upgrade_embedder(&slot, &dir.path().join("directml"), second, || {
            Ok((gpu, "gpu"))
        });
        let why = format!("{:#}", said.unwrap_err());
        assert!(why.starts_with("gpu is slower than the CPU: "), "{why}");
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn a_gpu_embedder_that_cannot_be_timed_is_not_swapped_in() {
        // The second time the one asked embeds the batch is the one that is timed.
        let cpu_fails: Fails = |log| log.iter().filter(|c| **c == ("cpu", 4)).count() == 2;
        let gpu_fails: Fails = |log| {
            log.last() == Some(&("gpu", 4)) && log.iter().filter(|c| c.0 == "gpu").count() > 1
        };
        let cpu_fails_new: Fails = |log| {
            log.last() == Some(&("cpu", 1)) && log.iter().filter(|c| **c == ("cpu", 1)).count() == 3
        };
        let gpu_fails_new: Fails = |log| {
            log.last() == Some(&("gpu", 1)) && log.iter().filter(|c| **c == ("gpu", 1)).count() == 3
        };
        for (fails, untimed, whose) in [
            ([cpu_fails_new, NEVER], "", "timing the CPU"),
            ([NEVER, gpu_fails_new], "", "timing gpu"),
            ([NEVER, NEVER], "cpu", "timing the CPU"),
            ([NEVER, NEVER], "gpu", "timing gpu"),
            ([cpu_fails, NEVER], "", "timing the CPU"),
            ([NEVER, gpu_fails], "", "timing gpu"),
        ] {
            let (said, backend, _) = raced(fails, |who, _| (who != untimed).then_some(5));
            let why = format!("{:#}", said.unwrap_err());
            assert!(why.starts_with(whose), "{why}");
            assert_eq!(backend, "cpu");
        }
    }

    /// Whether `slot` answers a call while this one waits: indexing goes through it, and a time
    /// taken beside indexing includes the wait for the CPU's one session.
    pub(super) fn answers_meanwhile(slot: &Arc<SwappableEmbedder>) -> bool {
        let (slot, (done, finished)) = (Arc::clone(slot), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            slot.embed_batch(&["a note being indexed".into()]).unwrap();
            let _ = done.send(());
        });
        finished.recv_timeout(Duration::from_millis(200)).is_ok()
    }

    #[test]
    fn nothing_else_is_embedded_while_the_two_are_timed() {
        let slot = Arc::new(SwappableEmbedder::new(says(Some(&[1.0, 0.0]))));
        let dir = tempfile::tempdir().unwrap();
        let indexing = Arc::clone(&slot);
        let mut timings = 0;
        let time = |work: Work| {
            anyhow::ensure!(
                !answers_meanwhile(&indexing),
                "a note was indexed during a timing"
            );
            timings += 1;
            work()?;
            Ok(Duration::from_millis(5))
        };
        upgrade_embedder(&slot, &dir.path().join("directml"), time, || {
            Ok((says(Some(&[1.0, 0.0])), "gpu"))
        })
        .unwrap();
        // The CPU's and the GPU's, and both are let go of again.
        assert!(timings >= 6, "{timings}");
        assert!(answers_meanwhile(&slot));
    }

    /// A quit while the CPU embeds or is timed says nothing of the GPU.
    #[test]
    fn the_cpu_embeds_for_the_comparison_and_the_timing_with_no_mark() {
        struct Unmarked(Arc<Says>, std::path::PathBuf);
        impl EmbeddingProvider for Unmarked {
            fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
                assert!(!self.1.exists(), "the CPU ran under the mark");
                self.0.embed_batch(texts)
            }
            fn config(&self) -> &ModelConfig {
                self.0.config()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        let cpu = Unmarked(says(Some(&[1.0, 0.0])), mark(&root, EMBED_LOAD));
        let slot = SwappableEmbedder::new(Arc::new(cpu));
        upgrade_embedder(&slot, &root, alike, || Ok((says(Some(&[1.0, 0.0])), "gpu"))).unwrap();
        assert_eq!(slot.backend(), "gpu");
    }

    /// Each start takes the reranker's steps before the embedder's load. Those return, and take no
    /// part of its count with them.
    #[test]
    fn an_embedder_load_cut_short_twice_is_not_tried_a_third_time() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        let left = mark(&root, EMBED_LOAD);
        let mut loads = 0;
        for _ in 0..3 {
            let _ = marked(&root, REACH, || Ok(()));
            let _ = marked(&root, LOAD, || Ok(()));
            let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
            let mut held = None;
            let _ = upgrade_embedder(&slot, &root, alike, || {
                loads += 1;
                held = Some(std::fs::read(&left)?);
                Ok((says(Some(&[1.0, 0.0])), "gpu"))
            });
            // The load's mark is put back as a start cut short leaves it.
            if let Some(held) = held {
                write_atomic(
                    dir.path(),
                    Path::new(left.file_name().unwrap()),
                    &held,
                    Privacy::Normal,
                )
                .unwrap();
            }
        }
        assert_eq!(loads, 2);
    }

    /// Each model's reach has a mark of its own, so one that returns clears no count but its own.
    #[test]
    fn a_reach_that_returns_clears_its_own_count_and_no_other() {
        // Where DirectML can be had, both would go on to fetch a model.
        if GpuReranker::reachable(Gpu::DirectMl).is_ok() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        for step in [REACH, EMBED_REACH] {
            let left = mark(&root, step);
            let name = Path::new(left.file_name().unwrap());
            write_atomic(dir.path(), name, b".", Privacy::Normal).unwrap();
        }
        let held = || [REACH, EMBED_REACH].map(|step| mark(&root, step).exists());
        let embedder = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        assert!(run_embedder(&embedder, &root).is_err());
        assert_eq!(held(), [true, false]);
        let pool: Arc<dyn Reranker> = Arc::new(crate::rerank::WordOverlap);
        let reranker = Swappable::new(pool, Box::new(|| bail!("not asked to")));
        assert!(run(&reranker, &embedder, Gpu::DirectMl, &root).is_err());
        assert_eq!(held(), [false, false]);
    }

    #[test]
    fn a_mark_left_in_place_keeps_the_embedder_on_the_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        let left = mark(&root, EMBED_LOAD);
        write_atomic(
            dir.path(),
            Path::new(left.file_name().unwrap()),
            b"..",
            Privacy::Normal,
        )
        .unwrap();
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        // Neither asked of DirectML nor loaded.
        let asked = run_embedder(&slot, &root);
        let loaded = upgrade_embedder(&slot, &root, alike, || panic!("loaded over a mark"));
        for said in [asked, loaded] {
            let why = format!("{:#}", said.unwrap_err());
            assert!(why.contains(&left.display().to_string()), "{why}");
        }
        assert_eq!(slot.backend(), "cpu");
    }

    #[test]
    fn the_mark_is_there_while_the_embedder_loads_and_runs_and_gone_after() {
        /// Says whether the mark was there each time it ran.
        struct Looks(Arc<Says>, std::path::PathBuf);
        impl EmbeddingProvider for Looks {
            fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
                assert!(self.1.exists(), "the warm-up ran unmarked");
                self.0.embed_batch(texts)
            }
            fn config(&self) -> &ModelConfig {
                self.0.config()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        let slot = SwappableEmbedder::new(says(Some(&[1.0, 0.0])));
        let said = upgrade_embedder(&slot, &root, alike, || {
            assert!(mark(&root, EMBED_LOAD).exists(), "the load ran unmarked");
            let gpu = Looks(says(Some(&[1.0, 0.0])), mark(&root, EMBED_LOAD));
            Ok((Arc::new(gpu), "gpu"))
        });
        said.unwrap();
        assert_eq!(slot.backend(), "gpu");
        assert!(!mark(&root, EMBED_LOAD).exists(), "the mark is left");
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

    fn embedder() -> SwappableEmbedder {
        SwappableEmbedder::new(Arc::new(crate::HashEmbedder::new(8)))
    }

    fn asked(slot: &Swappable) -> Option<f64> {
        slot.score("q", &["a".to_string()]).unwrap()[0]
    }

    /// `upgrade` to a GPU that is not timed, over a folder of its own.
    fn untimed(
        slot: &Swappable,
        load: impl FnOnce() -> anyhow::Result<Arc<dyn Reranker>>,
    ) -> anyhow::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        upgrade(
            slot,
            &embedder(),
            Gpu::CoreMl,
            &root,
            |_: Work| panic!("Core ML is not timed"),
            load,
        )
    }

    #[test]
    fn a_reranker_that_answers_is_swapped_in() {
        let slot = slot();
        untimed(&slot, || Ok(Arc::new(Fixed(Some(2.0), "gpu")))).unwrap();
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
            assert!(untimed(&slot, || Ok(Arc::new(Constant(constant)))).is_err());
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
        let asked = reach_then_fetch(
            &root,
            REACH,
            || GpuReranker::reachable(Gpu::DirectMl),
            || pinned(&root, "file:///nowhere"),
        );
        assert!(asked.is_err());
        assert!(!root.exists());
    }

    #[test]
    fn a_load_that_fails_leaves_the_pool() {
        let slot = slot();
        assert!(untimed(&slot, || Err(anyhow!("no gpu"))).is_err());
        assert_eq!((asked(&slot), slot.backend().as_str()), (Some(1.0), "cpu"));
    }

    #[test]
    fn a_load_that_panics_leaves_the_pool() {
        let slot = slot();
        let said = untimed(&slot, || panic!("a made-up failure of Core ML"));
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
        assert!(untimed(&slot, || Ok(Arc::new(Panics))).is_err());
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
        assert!(untimed(&slot, || Ok(Arc::new(Errs))).is_err());
        assert!(untimed(&slot, || Ok(Arc::new(Fixed(None, "gpu")))).is_err());
        assert_eq!((asked(&slot), slot.backend().as_str()), (Some(1.0), "cpu"));
    }

    #[test]
    fn a_search_during_a_slow_load_is_answered_by_the_pool() {
        let slot = Arc::new(slot());
        let loading = Arc::clone(&slot);
        let (started, starts) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let load = std::thread::spawn(move || {
            untimed(&loading, || {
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
    fn core_ml_is_on_unless_a_setting_says_cpu() {
        let on = |env, config| enabled(Gpu::CoreMl, env, config);
        assert!(on(None, None));
        assert!(on(None, Some("auto")));
        assert!(!on(Some("cpu"), None));
        assert!(!on(None, Some("cpu")));
        // The environment outranks the config in both directions.
        assert!(on(Some("auto"), Some("cpu")));
        assert!(!on(Some("cpu"), Some("auto")));
        // An empty variable names nothing, and the word is not case sensitive.
        assert!(!on(Some(""), Some("cpu")));
        assert!(!on(Some(" CPU "), None));
    }

    /// DirectML may report usage to Microsoft, so nothing but its own name is a yes to it.
    #[test]
    fn directml_is_off_until_a_setting_names_it() {
        let on = |env, config| enabled(Gpu::DirectMl, env, config);
        for unasked in [None, Some("auto"), Some("cpu"), Some("gpu"), Some("")] {
            assert!(!on(None, unasked), "{unasked:?}");
            assert!(!on(unasked, None), "{unasked:?}");
        }
        assert!(on(None, Some("directml")));
        assert!(on(Some(" DirectML "), None));
        assert!(on(Some(""), Some("directml")));
        // The environment outranks the config in both directions.
        assert!(on(Some("directml"), Some("cpu")));
        assert!(!on(Some("cpu"), Some("directml")));
        assert!(!on(Some("auto"), Some("directml")));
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

    /// A driver can take the process down inside its library, which nothing catches. Two starts
    /// that did not come back from one step then keep every later one off the GPU, at every step.
    #[test]
    fn a_mark_left_in_place_keeps_the_pool() {
        for step in STEPS {
            a_step_cut_short_twice_keeps_the_pool(step);
        }
    }

    fn a_step_cut_short_twice_keeps_the_pool(step: &str) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        write(&mark(&root, step), b"..");
        let slot = slot();
        let said = upgrade(
            &slot,
            &embedder(),
            Gpu::CoreMl,
            &root,
            |_: Work| panic!("Core ML is not timed"),
            || panic!("the GPU was loaded over a mark"),
        );
        let why = format!("{:#}", said.unwrap_err());
        assert!(
            why.contains(&mark(&root, step).display().to_string()),
            "{why}"
        );
        assert_eq!(slot.backend(), "cpu");
        // Not so much as asked whether it can be reached, and nothing fetched for it.
        let asked = reach_then_fetch(
            &root,
            REACH,
            || -> anyhow::Result<()> { panic!("asked of the GPU over a mark") },
            || -> anyhow::Result<()> { panic!("fetched over a mark") },
        );
        let why = format!("{:#}", asked.unwrap_err());
        assert!(
            why.contains(&mark(&root, step).display().to_string()),
            "{why}"
        );
        // Nor by the daemon's own way in.
        let why = format!(
            "{:#}",
            run(&slot, &embedder(), Gpu::DirectMl, &root).unwrap_err()
        );
        assert!(
            why.contains(&mark(&root, step).display().to_string()),
            "{why}"
        );
        assert!(
            mark(&root, step).exists(),
            "the mark stays for the next start"
        );
    }

    /// A daemon that starts over on another folder does not wait for the load it began before.
    #[test]
    fn a_load_waits_for_one_already_running_here() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        let ended = std::sync::atomic::AtomicBool::new(false);
        let (started, starts) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                marked(&root, LOAD, || {
                    started.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(200));
                    ended.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                })
                .unwrap();
            });
            starts.recv().unwrap();
            marked(&root, LOAD, || {
                assert!(
                    ended.load(std::sync::atomic::Ordering::SeqCst),
                    "loaded beside the load already running"
                );
                Ok(())
            })
            .unwrap();
        });
    }

    /// A mark that stays counts against the next start, so it is not left unsaid.
    #[test]
    fn a_mark_that_cannot_be_removed_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        let done = marked(&root, LOAD, || {
            remove(&mark(&root, LOAD))?;
            create_dir_private(&mark(&root, LOAD))?;
            Ok(())
        });
        assert!(done.is_err());
    }

    /// An ordinary quit during a load leaves what a crash leaves, so one is not held against the
    /// GPU. Each start reaches it and then loads, and the reach returns.
    #[test]
    fn one_start_cut_short_keeps_the_gpu_and_two_in_a_row_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        // The mark is left as it was during the load.
        let start_quit_mid_load = || {
            let mut held = Vec::new();
            reach_then_fetch(&root, REACH, || Ok(()), || Ok(()))?;
            upgrade(
                &slot(),
                &embedder(),
                Gpu::CoreMl,
                &root,
                |_: Work| panic!("Core ML is not timed"),
                || {
                    held = fs::read(mark(&root, LOAD)).unwrap();
                    Ok(Arc::new(Fixed(Some(2.0), "gpu")))
                },
            )?;
            write(&mark(&root, LOAD), &held);
            anyhow::Ok(())
        };
        start_quit_mid_load().unwrap();
        start_quit_mid_load().unwrap();
        assert!(
            start_quit_mid_load().is_err(),
            "two in a row are the GPU's doing"
        );
    }

    #[test]
    fn nothing_is_embedded_while_the_two_rerankers_are_timed() {
        let quiet = Arc::new(embedder());
        let pool: Arc<dyn Reranker> = Arc::new(Fixed(Some(2.0), "cpu"));
        let slot = Swappable::new(pool, Box::new(|| bail!("not asked to")));
        let dir = tempfile::tempdir().unwrap();
        upgrade(
            &slot,
            &quiet,
            Gpu::DirectMl,
            &dir.path().join("directml"),
            |work: Work| {
                ensure!(
                    !super::embedder_tests::answers_meanwhile(&quiet),
                    "a note was indexed during a timing"
                );
                work()?;
                Ok(Duration::from_millis(5))
            },
            || Ok(Arc::new(Fixed(Some(2.0), "gpu"))),
        )
        .unwrap();
        assert!(super::embedder_tests::answers_meanwhile(&quiet));
    }

    /// A quit while the CPU is timed says nothing of the GPU.
    #[test]
    fn the_cpu_is_timed_with_no_mark_and_the_gpu_with_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("directml");
        let slot = Swappable::new(
            Arc::new(Fixed(Some(2.0), "cpu")),
            Box::new(|| bail!("not asked to")),
        );
        let mut marked_at = Vec::new();
        upgrade(
            &slot,
            &embedder(),
            Gpu::DirectMl,
            &root,
            |work: Work| {
                marked_at.push(STEPS.iter().any(|step| mark(&root, step).exists()));
                work()?;
                Ok(Duration::from_millis(5))
            },
            || Ok(Arc::new(Fixed(Some(2.0), "gpu"))),
        )
        .unwrap();
        assert_eq!(marked_at, [false, true], "the CPU's timing, then the GPU's");
    }

    /// Named for the version, so the next one tries again.
    #[test]
    fn the_mark_is_named_for_the_version_and_kept_beside_the_folder() {
        let named = concat!(
            "directml.loading-",
            env!("CARGO_PKG_VERSION"),
            "-rerank-load"
        );
        assert_eq!(
            mark(Path::new("models/directml"), LOAD),
            Path::new("models").join(named)
        );
    }

    #[test]
    fn the_mark_is_there_while_the_gpu_loads_and_warms_up_and_gone_however_it_ends() {
        /// Scores as `Fixed` does, and says whether the mark was there when it did.
        struct Looks(PathBuf, Fixed);
        impl Reranker for Looks {
            fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
                assert!(self.0.exists(), "the warm-up ran unmarked");
                self.1.score(query, passages)
            }
            fn fingerprint(&self) -> &str {
                "model"
            }
            fn backend(&self) -> String {
                "gpu".into()
            }
        }
        // A models folder that is not there yet, as on a first start.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("models/coreml");
        let ends = |slot: &Swappable, end: &str| {
            upgrade(
                slot,
                &embedder(),
                Gpu::CoreMl,
                &root,
                |_: Work| panic!("Core ML is not timed"),
                || {
                    assert!(mark(&root, LOAD).exists(), "the load ran unmarked");
                    match end {
                        "fails" => bail!("no gpu"),
                        "panics" => panic!("a made-up failure of the load"),
                        _ => Ok(Arc::new(Looks(mark(&root, LOAD), Fixed(Some(2.0), "gpu")))),
                    }
                },
            )
        };
        for (end, swapped) in [("fails", false), ("panics", false), ("loads", true)] {
            let slot = slot();
            assert_eq!(ends(&slot, end).is_ok(), swapped, "{end}");
            assert!(!mark(&root, LOAD).exists(), "{end}: the mark is left");
        }
    }

    /// A download is long and an ordinary shutdown may cut it, so no mark is held over one.
    #[test]
    fn no_mark_is_held_while_the_model_is_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("coreml");
        let got = reach_then_fetch(
            &root,
            REACH,
            || {
                assert!(mark(&root, REACH).exists(), "reaching the GPU unmarked");
                Ok("reached")
            },
            || {
                assert!(!mark(&root, REACH).exists(), "fetching under a mark");
                Ok("fetched")
            },
        );
        assert_eq!(got.unwrap(), ("reached", "fetched"));
    }

    #[test]
    fn a_gpu_whose_mark_cannot_be_made_is_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("models"), b"a file where the folder goes");
        let root = dir.path().join("models/coreml");
        let got = reach_then_fetch(
            &root,
            REACH,
            || -> anyhow::Result<()> { panic!("went on without a mark") },
            || Ok(()),
        );
        assert!(got.is_err());
    }

    /// Who scored what, for a timer that goes by it and not by a clock.
    type Log = Arc<std::sync::Mutex<Vec<(&'static str, Vec<String>)>>>;

    /// Answers as `Fixed` does, keeps what it was asked, and fails what `fails` picks.
    struct Logged(&'static str, Log, fn(&[String]) -> bool);

    impl Reranker for Logged {
        fn score(&self, query: &str, passages: &[String]) -> anyhow::Result<Vec<Option<f64>>> {
            self.1.lock().unwrap().push((self.0, passages.to_vec()));
            ensure!(!(self.2)(passages), "{} is made to fail", self.0);
            Fixed(Some(2.0), self.0).score(query, passages)
        }
        fn fingerprint(&self) -> &str {
            "model"
        }
        fn backend(&self) -> String {
            self.0.into()
        }
    }

    /// Upgrades a pool of `cpu` to a `gpu` on DirectML, with a timer that takes `cpu_ms` or
    /// `gpu_ms` by who did the work, or cannot time the one it has no figure for.
    fn raced(
        fails: [fn(&[String]) -> bool; 2],
        cpu_ms: Option<u64>,
        gpu_ms: Option<u64>,
    ) -> (anyhow::Result<()>, String, Log) {
        let log = Log::default();
        let cpu = Arc::new(Logged("cpu", log.clone(), fails[0]));
        let slot = Swappable::new(cpu.clone(), Box::new(move || bail!("not asked to")));
        let dir = tempfile::tempdir().unwrap();
        let timed = log.clone();
        let said = upgrade(
            &slot,
            &embedder(),
            Gpu::DirectMl,
            &dir.path().join("directml"),
            |work: Work| {
                work()?;
                let ran = timed.lock().unwrap().last().unwrap().0;
                let ms = if ran == "cpu" { cpu_ms } else { gpu_ms };
                Ok(Duration::from_millis(ms.context("no clock")?))
            },
            || Ok(Arc::new(Logged("gpu", log.clone(), fails[1]))),
        );
        (said, slot.backend(), log)
    }

    const NEVER: fn(&[String]) -> bool = |_| false;
    /// The timed passages, and not the two the warm-up asks.
    const TIMED: fn(&[String]) -> bool = |passages| passages.len() > 2;

    #[test]
    fn a_gpu_no_slower_than_the_cpu_on_the_same_texts_is_swapped_in() {
        for gpu_ms in [1, 5] {
            let (said, backend, log) = raced([NEVER, NEVER], Some(5), Some(gpu_ms));
            said.unwrap();
            assert_eq!(backend, "gpu", "{gpu_ms}");
            // Both were timed on one search's worth, the same for each: the pool before the load.
            let log = log.lock().unwrap();
            let [(first, ours), (_, warm), (second, theirs)] = log.as_slice() else {
                panic!("{log:?}");
            };
            assert_eq!((warm.len(), *first, *second), (2, "cpu", "gpu"));
            assert_eq!(ours, theirs);
            assert_eq!(ours.len(), crate::search::RERANK_TOP);
        }
    }

    #[test]
    fn a_gpu_slower_than_the_cpu_is_not_swapped_in() {
        let (said, backend, _) = raced([NEVER, NEVER], Some(5), Some(6));
        let why = format!("{:#}", said.unwrap_err());
        assert!(why.starts_with("gpu is slower than the CPU: "), "{why}");
        assert_eq!(backend, "cpu");
    }

    #[test]
    fn a_gpu_that_cannot_be_timed_against_the_cpu_is_not_swapped_in() {
        for (fails, cpu_ms, gpu_ms, whose) in [
            ([NEVER, NEVER], None, Some(1), "timing the CPU"),
            ([NEVER, NEVER], Some(5), None, "timing gpu"),
            ([TIMED, NEVER], Some(5), Some(1), "timing the CPU"),
            ([NEVER, TIMED], Some(5), Some(1), "timing gpu"),
        ] {
            let (said, backend, _) = raced(fails, cpu_ms, gpu_ms);
            let why = format!("{:#}", said.unwrap_err());
            assert!(why.starts_with(whose), "{why}");
            assert_eq!(backend, "cpu");
        }
    }

    #[test]
    fn a_timing_is_the_second_runs_own() {
        let mut runs = 0;
        let took = second_run(&mut || {
            runs += 1;
            std::thread::sleep(Duration::from_millis(if runs == 1 { 1000 } else { 20 }));
            Ok(())
        })
        .unwrap();
        assert!(took >= Duration::from_millis(20), "{took:?}");
        assert!(took < Duration::from_millis(1000), "{took:?}");
    }

    #[test]
    fn a_timing_is_of_a_run_after_the_first_and_either_failing_is_an_error() {
        for fails_at in [1, 2] {
            let mut runs = 0;
            let timed = second_run(&mut || {
                runs += 1;
                ensure!(runs != fails_at, "made to fail");
                Ok(())
            });
            assert!(timed.is_err(), "{fails_at}");
            assert_eq!(runs, fails_at);
        }
        let mut runs = 0;
        second_run(&mut || {
            runs += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(runs, 2);
    }
}
