//! What a reranked search costs the machine.

use brain_index::Query;
use cpu_time::{ProcessTime, ThreadTime};

use super::Fixture;

/// Left to its defaults, ONNX Runtime spins a thread on every spare core between pieces of work,
/// so a search cost several times the work in it. Short notes leave those threads mostly idle,
/// where spinning is nearly all they cost. The searching thread's own time is the measure of the
/// work, so the ratio of the process's CPU to it does not move with how loaded the machine is, run
/// as nextest runs it, one test to a process. A runner whose default pool is two or three threads
/// cannot tell this from no pool.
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
        include_rooms: false,
        today: jiff::civil::date(2026, 11, 28),
    };
    // The first search loads the model, which is not what is measured.
    idx.search(&q, None).unwrap();
    let (cpu, work) = (ProcessTime::now(), ThreadTime::now());
    for _ in 0..20 {
        idx.search(&q, None).unwrap();
    }
    let (spent, worked) = (cpu.elapsed().as_secs_f64(), work.elapsed().as_secs_f64());
    assert!(
        spent < 2.5 * worked,
        "20 searches took {worked:.2} s of the searching thread and cost {spent:.2} CPU seconds"
    );
}
