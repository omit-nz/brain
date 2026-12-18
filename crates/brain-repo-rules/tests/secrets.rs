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

#[test]
fn the_secret_test_switch_is_read_in_debug_builds_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = fs::read_to_string(root.join(SECRET_RS)).unwrap();
    assert!(
        source.contains(SWITCH),
        "the switch moved: scan its new file"
    );
    assert_eq!(release_reads(&source), Vec::<usize>::new());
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
