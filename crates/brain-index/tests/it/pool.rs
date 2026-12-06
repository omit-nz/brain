//! What a reranked search costs the machine.

use std::time::Instant;

use brain_index::Query;
use cpu_time::ProcessTime;

use super::Fixture;

/// Left to its defaults, ONNX Runtime spins a thread on every spare core between pieces of work,
/// so a search cost several times the work in it. Short notes leave those threads mostly idle,
/// where spinning is nearly all they cost.
#[test]
fn a_reranked_search_leaves_idle_threads_asleep() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does"
    );
    let f = Fixture::new();
    for i in 0..30 {
        f.put(&format!("n{i}.md"), &format!("tea note {i}\n"));
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    let q = Query {
        text: "where is the tea",
        limit: 5,
        kinds: None,
        scope: brain_index::Scope::Mine,
        rerank: true,
        today: jiff::civil::date(2026, 11, 28),
    };
    // The first search loads the model, which is not what is measured.
    idx.search(&q, None).unwrap();
    let (cpu, from) = (ProcessTime::now(), Instant::now());
    for _ in 0..20 {
        idx.search(&q, None).unwrap();
    }
    let (spent, wall) = (cpu.elapsed().as_secs_f64(), from.elapsed().as_secs_f64());
    assert!(
        spent < 1.7 * wall,
        "20 searches took {wall:.2} s and cost {spent:.2} CPU seconds"
    );
}
