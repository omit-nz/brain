//! What ONNX Runtime's shared pool costs the machine.

use cpu_time::{ProcessTime, ThreadTime};

/// Left to its defaults, ONNX Runtime spins a thread on every spare core between pieces of work,
/// so work cost several times the CPU in it. The process gives it one pool whose threads sleep,
/// before any model loads, the reranker among them: a model loaded after it, as the embedder is,
/// shares that pool. ll-core's reranker stands in for such a model, being a session on ONNX
/// Runtime's defaults. Short notes leave the pool mostly idle, where spinning is nearly all it
/// costs. The calling thread's own time is the measure of the work, so the ratio of the process's
/// CPU to it does not move with how loaded the machine is, run as nextest runs it, one test to a
/// process. A runner whose default pool is two or three threads cannot tell this from no pool.
#[test]
fn a_model_loaded_after_the_reranker_leaves_idle_threads_asleep() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    // The first model this process loads.
    brain_index::answers(
        "where is the tea",
        "Tea",
        "The tea is in the tin.",
        brain_index::rerank::local().unwrap(),
    )
    .unwrap();
    let docs: Vec<(String, String)> = (0..30)
        .map(|i| (i.to_string(), format!("tea note {i}")))
        .collect();
    let score = || ll_core::rerank::rerank("where is the tea", &docs, docs.len());
    // The first call loads the model, which is not what is measured.
    assert_eq!(score().len(), docs.len());
    let (cpu, work) = (ProcessTime::now(), ThreadTime::now());
    for _ in 0..20 {
        score();
    }
    let (spent, worked) = (cpu.elapsed().as_secs_f64(), work.elapsed().as_secs_f64());
    assert!(
        spent < 2.5 * worked,
        "600 pairs took {worked:.2} s of the calling thread and cost {spent:.2} CPU seconds"
    );
}
