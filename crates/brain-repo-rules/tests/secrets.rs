//! The switch that keeps secrets in files is for tests. A release build must not hold the code that
//! reads it, so every read of its name sits in a function or a module compiled into debug builds
//! alone.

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

/// The lines of `source` that name the switch outside a function with `#[cfg(debug_assertions)]`
/// directly above it or on its line. A function is a line with `fn ` in it, whatever comes before
/// (`pub`, `async`, `unsafe`, `extern "C"`), and the read is in it while its braces are still open.
fn release_reads(source: &str) -> Vec<usize> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let is_function =
        |line: &&str| !line.starts_with("//") && (line.starts_with("fn ") || line.contains(" fn "));
    let open = |lines: &[&str]| {
        let mut quoted = false;
        let mut depth = 0i32;
        for c in lines.iter().flat_map(|l| l.chars()) {
            match c {
                '"' => quoted = !quoted,
                '{' if !quoted => depth += 1,
                '}' if !quoted => depth -= 1,
                _ => {}
            }
        }
        depth > 0
    };
    (0..lines.len())
        .filter(|&at| lines[at].contains(SWITCH))
        .filter(|&at| {
            let function = lines[..=at]
                .iter()
                .rposition(is_function)
                .filter(|&f| f == at || open(&lines[f..at]));
            !function.is_some_and(|f| {
                lines[f].starts_with(DEBUG_ONLY) || (f > 0 && lines[f - 1] == DEBUG_ONLY)
            })
        })
        .map(|at| at + 1)
        .collect()
}

/// Each of `sources` that reads the switch in a release build, as `path:line`. A source is its path
/// from the repo root and its text. A file only a debug build compiles may read it anywhere.
fn release_reads_in(sources: &[(String, String)]) -> Vec<String> {
    let debug_only = debug_only_files(sources);
    sources
        .iter()
        .filter(|(path, _)| !debug_only.contains(path))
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
fn a_release_read_of_the_switch_is_found() {
    let read = "std::env::var_os(\"BRAIN_TEST_SECRETS\")";
    let gated = format!("#[cfg(debug_assertions)]\nfn asked() {{\n    {read}\n}}\n");
    assert!(release_reads(&gated).is_empty());
    let gated_and_public = gated.replace("fn asked", "pub(super) fn asked");
    assert!(release_reads(&gated_and_public).is_empty());

    let at_runtime = format!("fn place() {{\n    cfg!(debug_assertions).then(|| {read});\n}}\n");
    assert_eq!(release_reads(&at_runtime), [2]);
    let the_wrong_build = gated.replace("cfg(debug_assertions)", "cfg(not(debug_assertions))");
    assert_eq!(release_reads(&the_wrong_build), [3]);
    let after_a_gated_one = format!("{gated}fn place() {{\n    {read}\n}}\n");
    assert_eq!(release_reads(&after_a_gated_one), [6]);

    for qualifier in ["async", "const", "unsafe", "pub async", "extern \"C\""] {
        let after = format!("{gated}{qualifier} fn place() {{\n    {read}\n}}\n");
        assert_eq!(release_reads(&after), [6], "{qualifier}");
    }
    let outside_any_function = format!("{gated}static OFF: bool = {read}.is_none();\n");
    assert_eq!(release_reads(&outside_any_function), [5]);
    let on_the_functions_line = format!("#[cfg(debug_assertions)] fn asked() {{ {read}; }}\n");
    assert!(release_reads(&on_the_functions_line).is_empty());
    let gated_async = gated.replace("fn asked", "async fn asked");
    assert!(release_reads(&gated_async).is_empty());
    let many_lines =
        format!("#[cfg(debug_assertions)]\nfn asked(\n    a: u8,\n) -> bool {{\n    {read}\n}}\n");
    assert!(release_reads(&many_lines).is_empty());
    let braces_in_a_string = format!(
        "#[cfg(debug_assertions)]\nfn a() {{ println!(\"{{{{\"); }}\nstatic X: bool = {read}.is_some();\n"
    );
    assert_eq!(release_reads(&braces_in_a_string), [3]);
}
