//! The switch that keeps secrets in files is for tests. A release build must not hold the code that
//! reads it, so every read of its name sits in a function compiled into debug builds alone.

use std::fs;
use std::path::Path;

const SWITCH: &str = "\"BRAIN_TEST_SECRETS\"";
const SECRET_RS: &str = "crates/brain-platform/src/secret.rs";

/// The lines of `source` that name the switch in a function without `#[cfg(debug_assertions)]`
/// directly above it.
fn release_reads(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let is_function = |line: &&str| line.starts_with("fn ") || line.starts_with("pub fn ");
    (0..lines.len())
        .filter(|&at| lines[at].contains(SWITCH))
        .filter(|&at| {
            let function = lines[..=at].iter().rposition(is_function);
            !function.is_some_and(|f| f > 0 && lines[f - 1] == "#[cfg(debug_assertions)]")
        })
        .map(|at| at + 1)
        .collect()
}

/// Each of `sources` that reads the switch in a release build, as `path:line`. A source is its path
/// from the repo root and its text.
fn release_reads_in(sources: &[(String, String)]) -> Vec<String> {
    sources
        .iter()
        .flat_map(|(path, text)| {
            release_reads(text)
                .into_iter()
                .map(move |line| format!("{path}:{line}"))
        })
        .collect()
}

/// Every Rust file under `dir`, with its path from `root` written with `/`.
fn sources_under(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources_under(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let from_root = path.strip_prefix(root).unwrap();
            let parts: Vec<_> = from_root.iter().map(|p| p.to_string_lossy()).collect();
            out.push((parts.join("/"), fs::read_to_string(&path).unwrap()));
        }
    }
}

/// The production sources of every crate.
fn repo_sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = Vec::new();
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            sources_under(&root, &src, &mut out);
        }
    }
    out
}

#[test]
fn a_release_read_of_the_switch_in_another_file_is_found() {
    let gated = "#[cfg(debug_assertions)]\nfn asked() {\n    var(\"BRAIN_TEST_SECRETS\");\n}\n";
    let stray = "fn elsewhere() {\n    var(\"BRAIN_TEST_SECRETS\");\n}\n";
    let sources = [
        (SECRET_RS.to_string(), gated.to_string()),
        ("crates/brain/src/x.rs".to_string(), stray.to_string()),
    ];
    assert_eq!(release_reads_in(&sources), ["crates/brain/src/x.rs:2"]);
}

#[test]
fn the_secret_test_switch_is_read_in_debug_builds_only() {
    let sources = repo_sources();
    assert!(
        sources
            .iter()
            .any(|(path, text)| path == SECRET_RS && text.contains(SWITCH)),
        "the switch moved: name its new file"
    );
    assert_eq!(release_reads_in(&sources), Vec::<String>::new());
}

#[test]
fn a_release_read_of_the_switch_is_found() {
    let read = "std::env::var_os(\"BRAIN_TEST_SECRETS\")";
    let gated = format!("#[cfg(debug_assertions)]\nfn asked() {{\n    {read}\n}}\n");
    assert!(release_reads(&gated).is_empty());

    let at_runtime = format!("fn place() {{\n    cfg!(debug_assertions).then(|| {read});\n}}\n");
    assert_eq!(release_reads(&at_runtime), [2]);
    let the_wrong_build = gated.replace("cfg(debug_assertions)", "cfg(not(debug_assertions))");
    assert_eq!(release_reads(&the_wrong_build), [3]);
    let after_a_gated_one = format!("{gated}fn place() {{\n    {read}\n}}\n");
    assert_eq!(release_reads(&after_a_gated_one), [6]);
}
