//! `due` and `written_since` over 10,000 notes, against the same store with its partial indexes
//! dropped. Run in a release build on a quiet computer:
//! `BRAIN_PERF_QUIET=1 cargo test --release -p brain-index --test it due_perf_timing -- --ignored --nocapture`

use std::time::{Duration, Instant};

use brain_index::Index;

use crate::Fixture;

fn median(mut run: impl FnMut()) -> Duration {
    for _ in 0..3 {
        run();
    }
    let mut times: Vec<Duration> = (0..21)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    times.sort();
    times[10]
}

#[test]
#[ignore = "10k timing: needs a release build and BRAIN_PERF_QUIET=1"]
fn due_and_written_since_over_10k_notes_beat_the_same_store_without_the_indexes() {
    if cfg!(debug_assertions) {
        panic!("run with --release");
    }
    assert_eq!(std::env::var("BRAIN_PERF_QUIET").as_deref(), Ok("1"));
    let f = Fixture::new();
    for i in 0..10_000 {
        let review = match i {
            0..5 => "review: 2026-11-01\n",
            5..1_425 => "review: 2027-06-01\n",
            _ => "",
        };
        let date = match i {
            0..15 => "2026-11-10".to_string(),
            _ => format!("2025-{:02}-{:02}", 1 + i % 12, 1 + i % 28),
        };
        f.put(
            &format!("n{i:05}.md"),
            &format!("---\nowner: bench\ndate: {date}\n{review}---\nnote {i}\n"),
        );
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    let built = Instant::now();
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    println!(
        "building both indexes over 10k notes: {:?}",
        built.elapsed()
    );

    let (by, today) = (
        jiff::civil::date(2026, 12, 12),
        jiff::civil::date(2026, 12, 12),
    );
    let empty = jiff::civil::date(2026, 11, 28);
    let some = jiff::civil::date(2026, 11, 1);
    let answers = |idx: &Index| {
        (
            idx.due("bench", by).unwrap().len(),
            idx.written_since("bench", empty, today).unwrap().len(),
            idx.written_since("bench", some, today).unwrap().len(),
        )
    };
    let indexed = Index::open(f.data.path()).unwrap();
    assert!(indexed.stats().unwrap().search_indexes_built);
    let with = answers(&indexed);
    assert_eq!(with, (5, 0, 15));
    let due_with = median(|| drop(indexed.due("bench", by).unwrap()));
    let written_with = median(|| drop(indexed.written_since("bench", empty, today).unwrap()));
    drop(indexed);

    f.store()
        .execute_batch("DROP INDEX notes_review; DROP INDEX notes_said;")
        .unwrap();
    let plain = Index::open(f.data.path()).unwrap();
    assert!(!plain.stats().unwrap().search_indexes_built);
    assert_eq!(answers(&plain), with);
    let due_without = median(|| drop(plain.due("bench", by).unwrap()));
    let written_without = median(|| drop(plain.written_since("bench", empty, today).unwrap()));
    println!("due: {due_with:?} with, {due_without:?} without");
    println!("written_since, no match: {written_with:?} with, {written_without:?} without");
    assert!(due_with * 2 < due_without);
    assert!(written_with * 2 < written_without);
}
