//! A test left out of the run is listed here with why, so a time limit is never met by turning a
//! test off.

use std::fs;

use super::{Source, crate_dirs, root, rs_files, src};

/// Every ignored test: its file, its name and why the normal run leaves it out.
const LISTED: &[(&str, &str, &str)] = &[
    (
        "crates/brain-index/src/search.rs",
        "the_held_vectors_match_the_scan_on_a_large_vault",
        "minutes in a debug build",
    ),
    (
        "crates/brain-index/tests/it/due_perf_timing.rs",
        "due_and_written_since_over_10k_notes_beat_the_same_store_without_the_indexes",
        "a timing run that needs a release build and a quiet machine",
    ),
    (
        "crates/brain-index/tests/it/fold.rs",
        "fold_child",
        "run only as a child of the crash and full disk tests",
    ),
    (
        "crates/brain-index/tests/it/fold.rs",
        "retire_child",
        "run only as a child of the crash tests",
    ),
    (
        "crates/brain-index/tests/it/fold.rs",
        "stage_b_child",
        "run only as a child of the crash tests",
    ),
    (
        "crates/brain-index/tests/it/main.rs",
        "reindex_child",
        "run only as a child of the killed reindex test",
    ),
    (
        "crates/brain-index/tests/it/profiles_measure.rs",
        "measure_join_bound",
        "a measurement with the bundled model, run by hand",
    ),
    (
        "crates/brain-index/tests/it/profiles_measure.rs",
        "measure_join_bound_reranker",
        "a measurement with the bundled reranker, run by hand",
    ),
    (
        "crates/brain-index/tests/it/profiles_measure.rs",
        "the_cosine_bound_fails_the_gate",
        "a measurement to repeat when the model changes",
    ),
    (
        "crates/brain-index/tests/it/upgrade.rs",
        "upgrade_child",
        "run only as a child of the crash tests",
    ),
    (
        "crates/brain-platform/tests/it/main.rs",
        "closed_pipe_child",
        "run only as a child of a_closed_pipe_reader_is_gone",
    ),
    (
        "crates/brain-platform/tests/it/main.rs",
        "lock_holder_child",
        "run only as a child that holds a lock until killed",
    ),
    (
        "crates/brain-repo-rules/tests/source.rs",
        "every_shipped_step_is_released",
        "run by the release workflow on its tag",
    ),
    (
        "crates/brain/tests/it/room.rs",
        "unprinted_post_child",
        "run only as a child of the unprinted post test",
    ),
];

/// `(path, test)` for every `ignore` attribute, `cfg_attr` ones included.
fn ignored(sources: &[Source]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for source in sources {
        let mut attribute = String::new();
        let mut pending = false;
        for line in source.text.lines().map(str::trim) {
            if !attribute.is_empty() || line.starts_with("#[") {
                attribute.push_str(line);
                if attribute.matches('[').count() > attribute.matches(']').count() {
                    continue;
                }
                pending |= attribute.contains("#[ignore")
                    || (attribute.starts_with("#[cfg_attr(")
                        && attribute.replace(' ', "").contains(",ignore"));
                attribute.clear();
            }
            let Some((_, rest)) = line.split_once("fn ") else {
                continue;
            };
            if std::mem::take(&mut pending) {
                let name = rest.split(['(', '<']).next().unwrap_or_default();
                found.push((source.path.clone(), name.to_string()));
            }
        }
    }
    found.sort();
    found
}

/// What differs between the tree and the list, either way.
fn unlisted(sources: &[Source], listed: &[(&str, &str, &str)]) -> Vec<String> {
    let found = ignored(sources);
    let is = |f: &(String, String), l: &(&str, &str, &str)| f.0 == l.0 && f.1 == l.1;
    let new = found
        .iter()
        .filter(|f| !listed.iter().any(|l| is(f, l) && !l.2.is_empty()))
        .map(|f| format!("{}: {} is ignored and not listed with a reason", f.0, f.1));
    let stale = listed
        .iter()
        .filter(|l| !found.iter().any(|f| is(f, l)))
        .map(|l| format!("{}: {} is listed and not ignored", l.0, l.1));
    new.chain(stale).collect()
}

/// Every Rust file of every crate, tests included.
fn all_rust() -> Vec<Source> {
    let root = root();
    let mut out = Vec::new();
    for (krate, dir) in crate_dirs() {
        let mut files = Vec::new();
        rs_files(&dir, &mut files);
        for file in files {
            if file.components().any(|c| c.as_os_str() == "target") {
                continue;
            }
            let path = file.strip_prefix(&root).unwrap();
            let path = path.to_string_lossy().replace('\\', "/");
            out.push(src(&krate, &path, &fs::read_to_string(&file).unwrap()));
        }
    }
    out
}

#[test]
fn every_ignored_test_is_listed() {
    assert_eq!(unlisted(&all_rust(), LISTED), Vec::<String>::new());
}

#[test]
fn the_ignore_scan_catches_each_way_of_turning_a_test_off() {
    let text = [
        "#[test]",
        "#[ignore]",
        "fn bare() {}",
        "#[ignore = \"slow\"]",
        "#[test]",
        "async fn reasoned() {}",
        "#[test]",
        "#[cfg_attr(",
        "    windows,",
        "    ignore",
        ")]",
        "fn on_one_system<T>() {}",
        "#[test] #[ignore] fn on_one_line() {}",
        "let s = \"#[ignore]\";",
        "fn not_a_test() {}",
    ]
    .join("\n");
    let found = unlisted(
        &[src("a", "a.rs", &text)],
        &[("a.rs", "reasoned", "why"), ("a.rs", "gone", "why")],
    );
    assert_eq!(
        found,
        [
            "a.rs: bare is ignored and not listed with a reason",
            "a.rs: on_one_line is ignored and not listed with a reason",
            "a.rs: on_one_system is ignored and not listed with a reason",
            "a.rs: gone is listed and not ignored",
        ]
    );
}
