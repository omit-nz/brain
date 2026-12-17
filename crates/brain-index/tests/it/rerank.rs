//! brain's own cross-encoder, held to ll-core's, which it took the place of.

use std::fs;

use brain_index::embed;
use brain_index::rerank::{self, Reranker, best_first};

const QUERIES: [&str; 4] = [
    "when is the orchard pruned",
    "what is the capital of France",
    "wann wird der Obstgarten geschnitten",
    "who signs off the café's invoices 🧾",
];

/// Made-up notes: short, empty, not ASCII, past the model's 512 tokens, and one given twice.
fn passages() -> Vec<String> {
    vec![
        "Orchard\nPrune the orchard in July, while the trees are dormant.\n".into(),
        "France\nParis is the capital and largest city of France.\n".into(),
        "Obstgarten\nDer Obstgarten wird im Juli geschnitten, sagt Frau Müller.\n".into(),
        "Rechnungen\nZoë signs off the café's invoices on Fridays. 🧾✅\n".into(),
        "果樹園\n果樹園は七月に剪定する。パリはフランスの首都です。\n".into(),
        "Κήπος\nΤο περιβόλι κλαδεύεται τον Ιούλιο, e\u{301}te\u{301} comme hiver.\n".into(),
        String::new(),
        format!(
            "Long\n{}",
            "the ledger was carried over to the next page. ".repeat(300)
        ),
        format!(
            "Answer first\nPrune the orchard in July. {}",
            "Nothing else in this minute matters. ".repeat(300)
        ),
        format!(
            "Answer past the cut\n{}Prune the orchard in July.",
            "Nothing else in this minute matters. ".repeat(300)
        ),
        format!(
            "Lang und nicht ASCII\n{}",
            "Über die Äpfel schrieb niemand ein Wort, 𝒳 € ü. ".repeat(200)
        ),
        "Orchard\nPrune the orchard in July, while the trees are dormant.\n".into(),
    ]
}

#[test]
fn brain_scores_each_pair_as_ll_core_does() {
    embed::runtime().expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let passages = passages();
    let docs: Vec<(String, String)> = passages
        .iter()
        .map(|p| (String::new(), p.clone()))
        .collect();
    assert!(QUERIES.len() * passages.len() >= 30);
    for query in QUERIES {
        let ours = rerank::local().unwrap().score(query, &passages).unwrap();
        assert_eq!(ours.len(), passages.len());
        let theirs = ll_core::rerank::rerank(query, &docs, docs.len());
        assert_eq!(theirs.len(), passages.len(), "ll-core scores every pair");
        for r in &theirs {
            let mine = ours[r.index].unwrap_or_else(|| panic!("pair {} not scored", r.index));
            assert!(
                (mine - r.score).abs() <= 1e-6,
                "{query:?}, passage {}: {mine} is not ll-core's {}",
                r.index,
                r.score
            );
        }
        // Best first as ll-core orders them, the two passages that are the same kept as given.
        let order: Vec<usize> = best_first(ours).into_iter().map(|(at, _)| at).collect();
        let their_order: Vec<usize> = theirs.iter().map(|r| r.index).collect();
        assert_eq!(order, their_order, "{query:?}");
    }
}

/// With no runtime named there is no reranker, and none is looked for or downloaded: ll-core's
/// own search for one fetches it from GitHub, with no time limit. `LL_ORT_DIR` holds files that
/// search would refuse by hash, so a brain that asked it says so and reaches no network.
#[test]
fn with_no_runtime_named_none_is_looked_for_or_downloaded() {
    let named = std::env::var_os("ORT_DYLIB_PATH").expect("set ORT_DYLIB_PATH; CI does");
    let dir = tempfile::tempdir().unwrap();
    // Its name on macOS, Linux and Windows.
    for name in [
        "libonnxruntime.1.24.2.dylib",
        "libonnxruntime.so.1.24.2",
        "onnxruntime.dll",
    ] {
        fs::write(dir.path().join(name), "not a runtime").unwrap();
    }
    // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
    unsafe {
        std::env::remove_var("ORT_DYLIB_PATH");
        std::env::set_var("LL_ORT_DIR", dir.path());
    }
    let err = format!("{:#}", rerank::local().err().unwrap());
    assert!(err.contains("ORT_DYLIB_PATH is not set"), "{err}");
    // A failed load is not kept: with the runtime back, the next call loads.
    // SAFETY: as above, no other thread of this test reads the env now.
    unsafe { std::env::set_var("ORT_DYLIB_PATH", named) };
    rerank::local().expect("the next call loads");
}

/// The daemon's pool is the machine less two cores, between two and twelve, unless a measurement
/// asks for another size.
#[test]
fn the_host_pool_is_sized_to_the_machine_and_can_be_asked_for() {
    // SAFETY: nextest runs each test in its own process, and no other thread reads the env yet.
    unsafe { std::env::remove_var("BRAIN_RERANK_WORKERS") };
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    assert_eq!(
        brain_index::rerank::host_workers(),
        cores.saturating_sub(2).clamp(2, 12)
    );
    unsafe { std::env::set_var("BRAIN_RERANK_WORKERS", "1") };
    assert_eq!(brain_index::rerank::host_workers(), 1);
    unsafe { std::env::set_var("BRAIN_RERANK_WORKERS", "999") };
    assert!(brain_index::rerank::host_workers() <= 16);
}
