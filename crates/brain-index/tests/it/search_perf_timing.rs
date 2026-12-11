//! The 10k-note timing proof for `Index::search`: lexical plus link walk, and the 384-dimension
//! hybrid scan without the ONNX model. It reads only what `origin/main` already offers, so the same
//! file runs on a detached `origin/main` worktree to take the baseline.

use std::time::Instant;

use brain_index::{HashEmbedder, Index, Query, Scope};
use jiff::civil::Date;
use ll_core::embed::EmbeddingProvider;

use super::Fixture;

const NOTES: usize = 10_000;
const TRIALS: usize = 3;
const WARMUPS: usize = 3;
const TIMED: usize = 20;
const LEXICAL_BUDGET_MS: f64 = 25.0;
const HYBRID_BUDGET_MS: f64 = 30.0;
const TODAY: Date = jiff::civil::date(2026, 11, 28);
const TOPICS: [&str; 8] = [
    "billing",
    "onboarding",
    "deployment",
    "postgres",
    "sqlite",
    "auth",
    "webhook",
    "backup",
];
const CLIENTS: [&str; 6] = [
    "acme",
    "northwind",
    "globex",
    "initech",
    "umbrella",
    "stark",
];
const FOLDERS: [&str; 5] = ["notes", "clients", "ops", "decisions", "guides"];
const KINDS: [&str; 3] = ["knowledge", "rule", "history"];
const QUERIES: [&str; 6] = [
    "northwind billing configuration",
    "postgres backup procedures",
    "acme onboarding retry budgets",
    "webhook failover timeouts",
    "sqlite checksum validation",
    "stark auth connection pooling",
];

/// A vault with the density `scripts/perf-bench.py` makes: every fourth note links two earlier
/// ones, every fiftieth supersedes one, every seventh is overdue for review.
fn put_vault(f: &Fixture) {
    for i in 0..NOTES {
        let topic1 = TOPICS[(i * 7 + i / 8) % TOPICS.len()];
        let topic2 = TOPICS[(i * 5 + i / 3) % TOPICS.len()];
        let client = CLIENTS[(i * 11 + i / 5) % CLIENTS.len()];
        let kind = KINDS[i % KINDS.len()];
        let folder = FOLDERS[i % FOLDERS.len()];
        let mut fm = format!(
            "---\ntitle: {client} {topic1} {topic2} note {i:05}\nkind: {kind}\n\
             date: 2026-{:02}-{:02}\ntags: [{topic1}, {topic2}, {client}]\n",
            1 + (i / 28) % 11,
            1 + i % 28
        );
        if i % 7 == 0 {
            fm.push_str("review: 2026-11-01\n");
        }
        if i > 20 && i % 50 == 0 {
            let prev = i - 10;
            fm.push_str(&format!(
                "supersedes: {}/note-{prev:05}.md\n",
                FOLDERS[prev % FOLDERS.len()]
            ));
        }
        fm.push_str("---\n");
        let links = if i > 5 && i % 4 == 0 {
            format!(
                "\nSee also [[note-{:05}]] and [[note-{:05}]].\n",
                (i.wrapping_mul(2_654_435_761) >> 7) % i,
                (i.wrapping_mul(40_503) >> 3) % i
            )
        } else {
            String::new()
        };
        f.put(
            &format!("{folder}/note-{i:05}.md"),
            &format!(
                "{fm}\n# {client} {topic1} {topic2}\n\nThis {kind} note documents {topic1} \
                 configuration and {topic2} procedures for {client}. The team verified checksum \
                 validation, connection pooling, retry budgets and failover timeouts across \
                 staging and production. Record index {i:05} tracks parameters for {client} \
                 {topic1} workloads.\n{links}"
            ),
        );
    }
}

fn query(text: &str) -> Query<'_> {
    Query {
        text,
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: false,
        include_rooms: false,
        today: TODAY,
    }
}

fn millis(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

/// One search per query, cycling, so a trial is not one query's luck.
fn timed(idx: &Index, provider: Option<&dyn EmbeddingProvider>, round: usize) -> f64 {
    let q = query(QUERIES[round % QUERIES.len()]);
    let started = Instant::now();
    let found = idx.search(&q, provider).unwrap();
    let took = millis(started);
    assert!(!found.hits.is_empty(), "{:?} found nothing", q.text);
    took
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() as f64 * p).ceil() as usize).saturating_sub(1)]
}

/// The best p95 over `TRIALS` trials of warmups then timed searches; every trial's p50 and p95 is
/// printed.
fn best_p95(label: &str, idx: &Index, provider: Option<&dyn EmbeddingProvider>) -> f64 {
    let mut best = f64::MAX;
    for trial in 0..TRIALS {
        for round in 0..WARMUPS {
            timed(idx, provider, round);
        }
        let mut took: Vec<f64> = (0..TIMED)
            .map(|round| timed(idx, provider, round))
            .collect();
        took.sort_by(f64::total_cmp);
        let (p50, p95) = (percentile(&took, 0.50), percentile(&took, 0.95));
        println!("{label} trial {trial}: p50 {p50:.2} ms, p95 {p95:.2} ms");
        best = best.min(p95);
    }
    println!("{label} best p95 {best:.2} ms");
    best
}

fn base_ms(name: &str) -> Option<f64> {
    std::env::var(name).ok().map(|v| {
        v.parse()
            .unwrap_or_else(|_| panic!("{name} is not a number: {v}"))
    })
}

#[test]
#[ignore = "10k hybrid benchmark; run in --release on a quiet host"]
fn hybrid_384d_10k_search_timing() {
    if cfg!(debug_assertions) {
        panic!("run hybrid_384d_10k_search_timing with --release");
    }
    assert_eq!(
        std::env::var("BRAIN_PERF_QUIET").as_deref(),
        Ok("1"),
        "set BRAIN_PERF_QUIET=1 after confirming quiet host load via uptime"
    );
    let f = Fixture::new();
    put_vault(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    let provider = HashEmbedder::new(384);
    let embedded = idx.embed_pending(&provider, 256, crate::today()).unwrap();
    assert_eq!((embedded.done, embedded.pending), (NOTES, 0));

    let cold = f.index();
    let started = Instant::now();
    cold.search(&query(QUERIES[0]), None).unwrap();
    println!("cold lexical first search {:.2} ms", millis(started));
    drop(cold);

    let lexical = best_p95("warm lexical", &idx, None);
    let hybrid = best_p95("warm hybrid 384d", &idx, Some(&provider));

    assert!(
        lexical < LEXICAL_BUDGET_MS,
        "10k lexical+PPR p95 {lexical:.2} ms exceeded {LEXICAL_BUDGET_MS:.1} ms budget"
    );
    assert!(
        hybrid < HYBRID_BUDGET_MS,
        "10k hybrid no-ONNX p95 {hybrid:.2} ms exceeded {HYBRID_BUDGET_MS:.1} ms budget"
    );
    if let Some(base) = base_ms("BRAIN_PERF_BASE_LEXICAL_MS") {
        assert!(
            lexical <= 0.80 * base,
            "lexical p95 {lexical:.2} ms is not 20% under the baseline {base:.2} ms"
        );
    }
    if let Some(base) = base_ms("BRAIN_PERF_BASE_HYBRID_MS") {
        assert!(
            hybrid <= 0.80 * base,
            "hybrid p95 {hybrid:.2} ms is not 20% under the baseline {base:.2} ms"
        );
    }
}
