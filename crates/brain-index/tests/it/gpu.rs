//! The cross-encoder on Core ML, held to the CPU pool's answers. It needs the full-precision file
//! (`BRAIN_GPU_MODEL_PATH`) and a Mac with Apple silicon, and says so where it is skipped.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use brain_index::gpu::cache_dir;
use brain_index::rerank::{self, GpuReranker, Reranker};
use brain_platform::Gpu;

fn model() -> Option<PathBuf> {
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
    let Some(model) = model() else { return };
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
