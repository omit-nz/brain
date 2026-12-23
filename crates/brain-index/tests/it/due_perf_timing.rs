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

/// What a model's sight costs over 4,000 notes against the person's, whose rows are not checked by
/// their files: with every row current, with every file's time changed since the pass, and with an
/// index made under older rules. It prints the numbers and holds only that the answers agree.
#[test]
#[ignore = "4k timing: needs a release build and BRAIN_PERF_QUIET=1"]
fn a_models_sight_over_4k_notes_against_the_persons() {
    if cfg!(debug_assertions) {
        panic!("run with --release");
    }
    assert_eq!(std::env::var("BRAIN_PERF_QUIET").as_deref(), Ok("1"));
    let f = Fixture::new();
    let name = |i: usize| format!("suppliers/n{i:05}.md");
    let words = "The florist's order goes out on Monday.\n".repeat(60);
    for i in 0..4_000 {
        let review = if i < 5 { "review: 2026-11-01\n" } else { "" };
        let date = if i < 15 { "2026-11-10" } else { "2025-03-04" };
        let head = format!("---\nowner: bench\ndate: {date}\n{review}---\n");
        f.put(&name(i), &format!("{head}note {i}\n{words}"));
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    let day = jiff::civil::date(2026, 12, 12);
    let since = jiff::civil::date(2026, 11, 1);
    let measure = |state: &str| {
        for model in [false, true] {
            let idx = Index::open(f.data.path()).unwrap();
            if model {
                idx.as_model();
            } else {
                idx.as_person();
            }
            assert_eq!(idx.note_count().unwrap(), 4_000);
            assert_eq!(idx.due("bench", day).unwrap().len(), 5);
            assert_eq!(idx.written_since("bench", since, day).unwrap().len(), 15);
            let count = median(|| assert!(idx.note_count().is_ok()));
            let due = median(|| drop(idx.due("bench", day).unwrap()));
            let written = median(|| drop(idx.written_since("bench", since, day).unwrap()));
            let who = if model { "model" } else { "person" };
            println!("{state}, {who}: count {count:?}, due {due:?}, written_since {written:?}");
        }
    };
    measure("current");
    f.sql()
        .execute("UPDATE meta SET value = '0' WHERE key = 'rules'", [])
        .unwrap();
    measure("older rules");
    let now = brain_note::RULES.to_string();
    f.sql()
        .execute("UPDATE meta SET value = ?1 WHERE key = 'rules'", [now])
        .unwrap();
    for i in 0..4_000 {
        let file = std::fs::File::options()
            .write(true)
            .open(f.vault.path().join(name(i)));
        let past = std::time::SystemTime::from(crate::now()) - Duration::from_secs(60);
        file.unwrap().set_modified(past).unwrap();
    }
    measure("times changed");
}
