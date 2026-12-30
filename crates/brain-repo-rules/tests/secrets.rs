//! The switch that keeps secrets in files is for tests. A release build must not hold the code that
//! reads it, so its name is written only in files that a debug build alone compiles.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

const SWITCH: &str = "\"BRAIN_TEST_SECRETS\"";
const SECRET_FILE: &str = "crates/brain-platform/src/secret/file.rs";
const DEBUG_ONLY: &str = "#[cfg(debug_assertions)]";

/// The files that `mod name;` lines directly under `#[cfg(debug_assertions)]` bring in, from the
/// repo root. `a/b.rs` holds its modules in `a/b/`, and `lib.rs`, `main.rs` and `mod.rs` in their
/// own folder.
fn debug_only_files(sources: &[(String, String)]) -> HashSet<String> {
    let mut files = HashSet::new();
    for (path, text) in sources {
        let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
        let modules = match file {
            "lib.rs" | "main.rs" | "mod.rs" => folder.to_string(),
            _ => path.trim_end_matches(".rs").to_string(),
        };
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for (at, line) in lines.iter().enumerate().skip(1) {
            let name = line
                .strip_prefix("mod ")
                .or_else(|| line.strip_prefix("pub mod "))
                .or_else(|| line.strip_prefix("pub(crate) mod "))
                .or_else(|| line.strip_prefix("pub(super) mod "))
                .and_then(|rest| rest.strip_suffix(';'));
            if let Some(name) = name.filter(|_| lines[at - 1] == DEBUG_ONLY) {
                files.insert(format!("{modules}/{name}.rs"));
                files.insert(format!("{modules}/{name}/mod.rs"));
            }
        }
    }
    files
}

/// Each line of `sources` that names the switch in a file a release build compiles, as
/// `path:line`. A source is its path from the repo root and its text.
fn release_reads_in(sources: &[(String, String)]) -> Vec<String> {
    let debug_only = debug_only_files(sources);
    sources
        .iter()
        .filter(|(path, _)| !debug_only.contains(path))
        .flat_map(|(path, text)| {
            (1..)
                .zip(text.lines())
                .filter(|(_, line)| line.contains(SWITCH))
                .map(move |(at, _)| format!("{path}:{at}"))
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
fn the_secret_test_switch_is_read_in_debug_builds_only() {
    let sources = repo_sources();
    assert!(
        sources
            .iter()
            .any(|(path, text)| path == SECRET_FILE && text.contains(SWITCH)),
        "the switch moved: name its new file"
    );
    assert_eq!(release_reads_in(&sources), Vec::<String>::new());
}

#[test]
fn a_file_only_a_debug_build_compiles_may_read_the_switch() {
    let read = "fn asked() {\n    var(\"BRAIN_TEST_SECRETS\");\n}\n";
    let parent = "#[cfg(debug_assertions)]\nmod file;\n";
    let sources = [
        ("crates/a/src/secret.rs".to_string(), parent.to_string()),
        ("crates/a/src/secret/file.rs".to_string(), read.to_string()),
    ];
    assert!(release_reads_in(&sources).is_empty());

    let for_every_build = parent.replace("#[cfg(debug_assertions)]\n", "");
    let sources = [
        (
            "crates/a/src/secret.rs".to_string(),
            for_every_build.to_string(),
        ),
        ("crates/a/src/secret/file.rs".to_string(), read.to_string()),
    ];
    assert_eq!(
        release_reads_in(&sources),
        ["crates/a/src/secret/file.rs:2"]
    );

    let the_wrong_build = parent.replace("debug_assertions", "not(debug_assertions)");
    let sources = [
        ("crates/a/src/secret.rs".to_string(), the_wrong_build),
        ("crates/a/src/secret/file.rs".to_string(), read.to_string()),
    ];
    assert_eq!(
        release_reads_in(&sources),
        ["crates/a/src/secret/file.rs:2"]
    );
}

#[test]
fn a_release_read_of_the_switch_in_another_file_is_found() {
    let parent = "#[cfg(debug_assertions)]\nmod file;\n";
    let read = "fn asked() {\n    var(\"BRAIN_TEST_SECRETS\");\n}\n";
    let sources = [
        ("crates/a/src/secret.rs".to_string(), parent.to_string()),
        ("crates/a/src/secret/file.rs".to_string(), read.to_string()),
        ("crates/a/src/secret/other.rs".to_string(), read.to_string()),
        ("crates/b/src/x.rs".to_string(), read.to_string()),
    ];
    assert_eq!(
        release_reads_in(&sources),
        ["crates/a/src/secret/other.rs:2", "crates/b/src/x.rs:2"]
    );
}

#[test]
fn a_function_gate_does_not_excuse_a_file_every_build_compiles() {
    let read = "std::env::var_os(\"BRAIN_TEST_SECRETS\")";
    let after_a_comment = format!(
        "#[cfg(debug_assertions)]\nfn a() {{\n    // the {{ form\n}}\nstatic OFF: bool = {read}.is_some();\n"
    );
    let sources = [("crates/a/src/lib.rs".to_string(), after_a_comment)];
    assert_eq!(release_reads_in(&sources), ["crates/a/src/lib.rs:5"]);

    let inside = format!("#[cfg(debug_assertions)]\nfn a() {{\n    {read};\n}}\n");
    let sources = [("crates/a/src/lib.rs".to_string(), inside)];
    assert_eq!(release_reads_in(&sources), ["crates/a/src/lib.rs:3"]);
}
