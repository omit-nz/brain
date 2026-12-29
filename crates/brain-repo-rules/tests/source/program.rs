//! Brain's own binary is found in one place, `update::program`: an install may hold it in an app
//! bundle, and a reader that joins the name onto the install folder itself misses it.

use super::{Source, mentions, repo_sources, src};

const UPDATE_RS: &str = "crates/brain/src/update.rs";
const RUNTIME_RS: &str = "crates/brain/src/runtime.rs";
/// The bridge asks where this binary is, to find the `Brain.app` beside it.
const BRIDGE_RS: &str = "crates/brain/src/update/bridge.rs";
const MCP_RS: &str = "crates/brain/src/mcp.rs";
const SETUP_WINDOW_RS: &str = "crates/brain/src/setup_window.rs";

/// `text` without the body of its top-level function `name`; rustfmt closes one at column 0.
fn without_fn(text: &str, name: &str) -> String {
    let Some(start) = text.find(&format!("fn {name}(")) else {
        return text.into();
    };
    let end = text[start..]
        .find("\n}")
        .map_or(text.len(), |at| start + at + 2);
    format!("{}{}", &text[..start], &text[end..])
}

/// `text` without its inline `#[cfg(test)] mod <name> { ... }` blocks, `cfg(all(test, ..))` ones
/// among them; rustfmt closes one at column 0.
fn without_test_mods(text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    let mut gated = false;
    while let Some(line) = lines.next() {
        if gated && line.starts_with("mod ") && line.ends_with('{') {
            lines.by_ref().find(|line| *line == "}");
        } else {
            out.push_str(line);
            out.push('\n');
        }
        gated = line.starts_with("#[cfg(test)]") || line.starts_with("#[cfg(all(test,");
    }
    out
}

/// Whether the file at `path` is a module only tests build: every declaration of it by a parent is
/// `#[cfg(test)] mod <name>;`. A test binary's own path is not brain's binary.
fn test_only(sources: &[Source], path: &str) -> bool {
    let Some((dir, file)) = path.rsplit_once('/') else {
        return false;
    };
    let Some(name) = file.strip_suffix(".rs") else {
        return false;
    };
    if ["mod", "lib", "main"].contains(&name) {
        return false;
    }
    let declared = format!("mod{name};");
    let gated = format!("#[cfg(test)]{declared}");
    let parents = [
        format!("{dir}/mod.rs"),
        format!("{dir}.rs"),
        format!("{dir}/lib.rs"),
        format!("{dir}/main.rs"),
    ];
    let (mut all, mut tests) = (0, 0);
    for s in sources.iter().filter(|s| parents.contains(&s.path)) {
        let code: String = s
            .text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(str::split_whitespace)
            .collect();
        all += code.matches(&declared).count();
        tests += code.matches(&gated).count();
    }
    all > 0 && all == tests
}

/// Every naming of the binary's file name or of this process's path, however it is written: a
/// call, an import or a function passed on, and every way to write the name again: joined as a
/// literal, or built with the platform's suffix.
fn path_readers(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources
        .iter()
        .filter(|s| s.path != UPDATE_RS && !test_only(sources, &s.path))
    {
        let text = without_test_mods(&s.text);
        for name in ["exe_name", "EXE_SUFFIX"] {
            if mentions(&text, name) {
                out.push(format!("{}: {name}", s.path));
            }
        }
        let squashed: String = text.split_whitespace().collect();
        for join in [r#"join("brain")"#, r#"join("brain.exe")"#] {
            if squashed.contains(join) {
                out.push(format!("{}: {join}", s.path));
            }
        }
        // The runtime library sits beside this process, a room watch runs this process, and the
        // setup window starts itself and runs setup with its own binary, before any install too.
        let own = match s.path.as_str() {
            RUNTIME_RS | BRIDGE_RS => String::new(),
            MCP_RS => without_fn(&text, "watch_command"),
            SETUP_WINDOW_RS => without_fn(&without_fn(&text, "detach"), "brain"),
            _ => text,
        };
        if mentions(&own, "current_exe") {
            out.push(format!("{}: current_exe", s.path));
        }
    }
    out
}

#[test]
fn every_reader_of_the_binary_path_uses_program() {
    assert_eq!(path_readers(&repo_sources()), Vec::<String>::new());

    let caught = |path: &str, text: &str| path_readers(&[src("brain", path, text)]);
    for text in [
        "install.join(update::exe_name())",
        "install.join(brain::update::exe_name())",
        "install.join(exe_name())",
        "install.join(update::\n    exe_name\n    ())",
        "use brain::update::exe_name as name;",
    ] {
        for path in ["crates/brain/src/cli.rs", RUNTIME_RS, MCP_RS] {
            assert_eq!(caught(path, text), [format!("{path}: exe_name")], "{text}");
        }
    }
    let path = "crates/brain/src/cli.rs";
    for (text, found) in [
        (r#"install.join("brain")"#, r#"join("brain")"#),
        ("install.join(\n    \"brain\"\n)", r#"join("brain")"#),
        (r#"install.join("brain.exe")"#, r#"join("brain.exe")"#),
        (r#"format!("brain{EXE_SUFFIX}")"#, "EXE_SUFFIX"),
        (
            r#"format!("brain{}", std::env::consts::EXE_SUFFIX)"#,
            "EXE_SUFFIX",
        ),
    ] {
        assert_eq!(caught(path, text), [format!("{path}: {found}")], "{text}");
    }
    for text in [
        "std::env::current_exe()",
        "env::current_exe()",
        "std::env::\n    current_exe\n    ()",
        "use std::env::current_exe;",
    ] {
        let path = "crates/brain/src/cli.rs";
        assert_eq!(
            caught(path, text),
            [format!("{path}: current_exe")],
            "{text}"
        );
    }
    let beside = "fn watch_command() {\n    current_exe();\n}\nfn run() {\n    current_exe();\n}\n";
    assert_eq!(caught(MCP_RS, beside), [format!("{MCP_RS}: current_exe")]);
    let watch = "fn watch_command() {\n    current_exe();\n}\n";
    assert_eq!(caught(MCP_RS, watch), Vec::<String>::new());
    let window = "fn detach() {\n    current_exe();\n}\nfn brain() {\n    current_exe();\n}\n";
    assert_eq!(caught(SETUP_WINDOW_RS, window), Vec::<String>::new());
    let other = format!("{window}fn run() {{\n    current_exe();\n}}\n");
    assert_eq!(
        caught(SETUP_WINDOW_RS, &other),
        [format!("{SETUP_WINDOW_RS}: current_exe")]
    );
    assert_eq!(caught(path, window), [format!("{path}: current_exe")]);
    let body =
        "mod tests {\n    fn this() {\n        current_exe();\n        exe_name();\n    }\n}\n";
    for gate in ["#[cfg(test)]", "#[cfg(all(test, unix))]"] {
        assert_eq!(
            caught(path, &format!("{gate}\n{body}")),
            Vec::<String>::new(),
            "{gate}"
        );
        assert_eq!(
            caught(
                path,
                &format!("{gate}\n{body}fn run() {{\n    current_exe();\n}}\n")
            ),
            [format!("{path}: current_exe")],
            "{gate}"
        );
    }
    assert_eq!(
        caught(path, body),
        [format!("{path}: exe_name"), format!("{path}: current_exe")]
    );
    let parent = "crates/brain-platform/src/screen/windows/mod.rs";
    let tests = "crates/brain-platform/src/screen/windows/tests.rs";
    let in_tests = |declared: &str| {
        path_readers(&[
            src("brain-platform", parent, declared),
            src(
                "brain-platform",
                tests,
                "fn this_exe() {\n    current_exe();\n}\n",
            ),
        ])
    };
    assert_eq!(
        in_tests("mod front;\n#[cfg(test)]\nmod tests;\n"),
        Vec::<String>::new()
    );
    let caught_in_tests = [format!("{tests}: current_exe")];
    assert_eq!(in_tests("mod front;\nmod tests;\n"), caught_in_tests);
    assert_eq!(
        in_tests("#[cfg(test)]\nmod front;\nmod tests;\n"),
        caught_in_tests
    );
    assert_eq!(
        in_tests("// #[cfg(test)] mod tests;\nmod tests;\n"),
        caught_in_tests
    );
    assert_eq!(
        in_tests("#[cfg(test)]\n// the cases\nmod tests;\n"),
        Vec::<String>::new()
    );
    let file = "crates/brain-platform/src/screen/windows.rs";
    let top = "crates/brain-platform/src/tests.rs";
    let lib = "crates/brain-platform/src/lib.rs";
    let main = "crates/brain-platform/src/main.rs";
    let declared = |parents: &[(&str, &str)], child: &str| {
        let mut sources = vec![src("brain-platform", child, "current_exe();\n")];
        sources.extend(
            parents
                .iter()
                .map(|(path, text)| src("brain-platform", path, text)),
        );
        path_readers(&sources)
    };
    let gated = "#[cfg(test)]\nmod tests;\n";
    for (parent, child) in [(file, tests), (lib, top), (main, top)] {
        assert_eq!(
            declared(&[(parent, gated)], child),
            Vec::<String>::new(),
            "{parent}"
        );
    }
    assert_eq!(
        declared(&[(main, gated), (lib, "mod tests;\n")], top),
        [format!("{top}: current_exe")]
    );
    assert_eq!(
        declared(&[(main, "#[cfg(test)]\nmod lib;\n")], lib),
        [format!("{lib}: current_exe")]
    );
    assert_eq!(
        caught(RUNTIME_RS, "std::env::current_exe()"),
        Vec::<String>::new()
    );
    assert_eq!(
        caught(UPDATE_RS, "exe_name(); current_exe()"),
        Vec::<String>::new()
    );
    assert_eq!(
        caught(BRIDGE_RS, "std::env::current_exe()"),
        Vec::<String>::new()
    );
}
