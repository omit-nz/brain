//! The models on a GPU. The cross-encoder on Core ML is held to the CPU pool's answers, which
//! needs the full-precision file (`BRAIN_GPU_MODEL_PATH`) and a Mac with Apple silicon. What a
//! computer does when brain tries its GPU is held to `BRAIN_TEST_GPU_EXPECT`: the reranker's needs
//! that file too, the embedder's is DirectML's alone. Each says so where it is skipped.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use brain_index::gpu::{self, SwappableEmbedder, cache_dir};
use brain_index::rerank::{self, GpuReranker, LocalReranker, Reranker, Swappable, WordOverlap};
use brain_index::{HashEmbedder, embed};
use brain_platform::Gpu;
use ll_core::embed::EmbeddingProvider;

fn core_ml_model() -> Option<PathBuf> {
    if brain_platform::GPU != Some(Gpu::CoreMl) {
        eprintln!("skipped: this computer has no Core ML GPU");
        return None;
    }
    let path = std::env::var_os("BRAIN_GPU_MODEL_PATH").map(PathBuf::from);
    if path.is_none() {
        eprintln!("skipped: BRAIN_GPU_MODEL_PATH names no full-precision model");
    }
    path
}

/// An embedder for the reranker's turn to hold quiet.
fn embedder() -> SwappableEmbedder {
    SwappableEmbedder::new(Arc::new(HashEmbedder::new(8)))
}

const QUERIES: [&str; 4] = [
    "when is the orchard pruned",
    "what is the capital of France",
    "wann wird der Obstgarten geschnitten",
    "who signs off the café's invoices 🧾",
];

fn passages() -> Vec<String> {
    vec![
        "Orchard\nPrune the orchard in July, while the trees are dormant.\n".into(),
        "France\nParis is the capital and largest city of France.\n".into(),
        "Obstgarten\nDer Obstgarten wird im Juli geschnitten, sagt Frau Müller.\n".into(),
        "Rechnungen\nZoë signs off the café's invoices on Fridays. 🧾✅\n".into(),
        "Notes\nThe ledger was carried over to the next page.\n".into(),
        String::new(),
        format!(
            "Long\n{}Prune the orchard in July.",
            "Nothing else in this minute matters. ".repeat(300)
        ),
    ]
}

/// Core ML scores the pairs the pool does: no pair changes side of the answer floor (0.0), and
/// the order of what scored best is the same. A second load reads the compile from disk.
#[test]
fn core_ml_agrees_with_the_cpu_pool_on_what_answers() {
    let Some(model) = core_ml_model() else { return };
    let cache = tempfile::tempdir().unwrap();
    let at = Instant::now();
    let gpu = GpuReranker::load(Gpu::CoreMl, &model, &cache_dir(cache.path())).unwrap();
    let first = at.elapsed();
    let passages = passages();
    let cpu = rerank::local().unwrap();
    let mut flips = Vec::new();
    for query in QUERIES {
        let on_cpu = cpu.score(query, &passages).unwrap();
        let on_gpu = gpu.score(query, &passages).unwrap();
        assert_eq!(on_gpu.len(), passages.len());
        for (i, (c, g)) in on_cpu.iter().zip(&on_gpu).enumerate() {
            let (c, g) = (
                c.unwrap(),
                g.unwrap_or_else(|| panic!("{query:?} {i} unscored")),
            );
            eprintln!("{query:?} #{i}: cpu {c:.3} core ml {g:.3}");
            if (c >= 0.0) != (g >= 0.0) {
                flips.push((query, i, c, g));
            }
        }
        let best = |s: &[Option<f64>]| {
            s.iter()
                .enumerate()
                .max_by(|a, b| a.1.unwrap().total_cmp(&b.1.unwrap()))
                .unwrap()
                .0
        };
        assert_eq!(best(&on_cpu), best(&on_gpu), "{query:?}: the best passage");
    }
    assert!(
        flips.is_empty(),
        "pairs that change side of the floor: {flips:?}"
    );
    assert_eq!(gpu.backend(), "coreml-gpu(b1)");
    assert!(fs::read_dir(cache_dir(cache.path())).unwrap().count() > 0);
    drop(gpu);
    let at = Instant::now();
    GpuReranker::load(Gpu::CoreMl, &model, &cache_dir(cache.path())).unwrap();
    eprintln!(
        "first load {first:?}, from the compile on disk {:?}",
        at.elapsed()
    );
}

/// What this computer does when brain tries its GPU, held to what `BRAIN_TEST_GPU_EXPECT` says it
/// should: the GPU backend's name where there is one, `cpu` where there is none. CI sets it, with
/// `BRAIN_GPU_MODEL_PATH`, on the runners it knows.
#[test]
fn this_computer_reranks_on_what_is_expected_of_it() {
    let Ok(expected) = std::env::var("BRAIN_TEST_GPU_EXPECT") else {
        eprintln!("skipped: BRAIN_TEST_GPU_EXPECT says nothing of this computer");
        return;
    };
    let model = PathBuf::from(
        std::env::var_os("BRAIN_GPU_MODEL_PATH").expect("BRAIN_GPU_MODEL_PATH names the model"),
    );
    assert!(model.is_file(), "{} is not a file", model.display());
    let gpu = brain_platform::GPU.expect("this build has a way to a GPU");
    let pool = || -> anyhow::Result<Arc<dyn Reranker>> { Ok(Arc::new(LocalReranker::load(1)?)) };
    let slot = Swappable::new(pool().unwrap(), Box::new(pool));
    let root = tempfile::tempdir().unwrap();
    // A folder inside, as the daemon's is: the load's mark is kept beside it.
    let made = gpu::run(&slot, &embedder(), gpu, &root.path().join("gpu"));
    match &made {
        Ok(()) => eprintln!("{gpu:?}: bound"),
        Err(e) => eprintln!("{gpu:?}: not bound: {e:#}"),
    }
    assert_eq!(slot.backend(), expected, "{made:?}");
    // On the CPU for the one right reason: the runtime and DirectML loaded, and it was the
    // provider that found no GPU. A bad model file or a missing DLL leaves the CPU too.
    if expected == "cpu" {
        let why = format!("{:#}", made.unwrap_err());
        assert!(
            why.starts_with("registering directml-gpu(b1): ")
                && why.contains("No devices detected that match the filter criteria"),
            "{why}"
        );
    }
    let scores = slot
        .score(
            "what is the capital of France",
            &[
                "Paris is the capital and largest city of France.".into(),
                "The ledger was carried over to the next page.".into(),
            ],
        )
        .unwrap();
    assert!(
        matches!(scores.as_slice(), [Some(yes), Some(no)] if *yes >= 0.0 && *no < 0.0),
        "{scores:?}"
    );
    // Still on it after a search: a backend that failed one would have been taken out.
    assert_eq!(slot.backend(), expected);
}

/// What this computer does when brain tries its GPU for the embedder, on the runner that has
/// DirectML and no GPU: the provider is refused and the CPU goes on embedding.
#[test]
fn this_computer_embeds_on_what_is_expected_of_it() {
    let Ok(expected) = std::env::var("BRAIN_TEST_GPU_EXPECT") else {
        eprintln!("skipped: BRAIN_TEST_GPU_EXPECT says nothing of this computer");
        return;
    };
    if brain_platform::GPU != Some(Gpu::DirectMl) {
        eprintln!("skipped: only DirectML has an embedder");
        return;
    }
    // The one variable names the reranker, whose label says its batch size. The embedder's does not.
    let expected = expected.trim_end_matches("(b1)");
    let slot = SwappableEmbedder::new(Arc::from(embed::load().unwrap()));
    let root = tempfile::tempdir().unwrap();
    let made = gpu::run_embedder(&slot, &root.path().join("directml"));
    match &made {
        Ok(()) => eprintln!("embedder: bound"),
        Err(e) => eprintln!("embedder: not bound: {e:#}"),
    }
    assert_eq!(slot.backend(), expected, "{made:?}");
    if expected == "cpu" {
        let why = format!("{:#}", made.unwrap_err());
        assert!(
            why.starts_with("registering directml-gpu: ")
                && why.contains("No devices detected that match the filter criteria"),
            "{why}"
        );
    }
    let vectors = slot.embed_batch(&["brain".to_string()]).unwrap();
    assert_eq!(vectors[0].len(), 384);
    assert_eq!(slot.backend(), expected);
}

/// A models folder linked to another disk is how a person keeps the models there, and brain still
/// gets as far as asking the GPU. Unix has no DirectML, so nothing is fetched.
#[cfg(unix)]
#[test]
fn a_linked_models_folder_does_not_keep_the_gpu_from_being_asked() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("elsewhere");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join("models")).unwrap();
    let pool = || -> anyhow::Result<Arc<dyn Reranker>> { Ok(Arc::new(WordOverlap)) };
    let slot = Swappable::new(pool().unwrap(), Box::new(pool));
    let root = dir.path().join("models/directml");
    let made = gpu::run(&slot, &embedder(), Gpu::DirectMl, &root);
    let why = format!("{:#}", made.unwrap_err());
    assert!(why.contains("DirectML"), "{why}");
}
