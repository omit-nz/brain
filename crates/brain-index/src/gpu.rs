//! The cross-encoder on the computer's GPU: the same MiniLM as `rerank`, at full precision, on Core
//! ML or DirectML. The daemon starts on its CPU pool, fetches and loads this in the background, and
//! swaps it in when it judges as the model should; any failure leaves the pool where it is.

use std::fs;
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use anyhow::{Context, anyhow, bail, ensure};
use brain_platform::Gpu;
use brain_platform::fs::{create_dir_private, remove, remove_any, replace_file};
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
