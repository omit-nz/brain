//! Brain's own binary is found in one place, `update::program`: an install may hold it in an app
//! bundle, and a reader that joins the name onto the install folder itself misses it.

use super::{Source, mentions, repo_sources, src};

const UPDATE_RS: &str = "crates/brain/src/update.rs";
const RUNTIME_RS: &str = "crates/brain/src/runtime.rs";
const MCP_RS: &str = "crates/brain/src/mcp.rs";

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

/// Every naming of the binary's file name or of this process's path, however it is written: a
/// call, an import or a function passed on.
fn path_readers(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| s.path != UPDATE_RS) {
        if mentions(&s.text, "exe_name") {
            out.push(format!("{}: exe_name", s.path));
        }
        // The runtime library sits beside this process, and a room watch runs this process.
        let own = match s.path.as_str() {
            RUNTIME_RS => String::new(),
            MCP_RS => without_fn(&s.text, "watch_command"),
            _ => s.text.clone(),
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
    assert_eq!(
        caught(RUNTIME_RS, "std::env::current_exe()"),
        Vec::<String>::new()
    );
    assert_eq!(
        caught(UPDATE_RS, "exe_name(); current_exe()"),
        Vec::<String>::new()
    );
}
