use crate::scan::{leaks, rust_files};
use std::path::Path;

/// Every dependency the helper may link, and nothing that can send on its own.
const ALLOWED: &[&str] = &[
    "whatsapp-rust",
    "whatsapp-rust-sqlite-storage",
    "log",
    "base64",
    "tokio",
    "async-channel",
    "brain-platform",
    "brain-whatsapp-wire",
];

/// The library's features, exactly: no `sqlite-storage`, so one SQLite links.
const WA_FEATURES: &[&str] = &[
    "tokio-transport",
    "tokio-runtime",
    "ureq-client",
    "tokio-native",
    "signal",
];

/// What is wrong with a manifest: a dependency outside `ALLOWED` (a `wacore` or `waproto` crate
/// is allowed, to name a library type), or a library dependency whose features differ from the
/// constraints'.
fn manifest_faults(manifest: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let mut section = String::new();
    for line in manifest
        .lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim())
    {
        if line.starts_with('[') {
            section = line.replace(' ', "");
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if section != "[dependencies]" {
            if section.contains("dependencies") && section != "[dev-dependencies]"
                || section.is_empty() && line.contains("dependencies")
            {
                faults.push(format!("a dependency table the scan can't read: {section}"));
            }
            continue;
        }
        let name = line
            .split(['=', '.'])
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches('"');
        let ok =
            ALLOWED.contains(&name) || name.starts_with("wacore") || name.starts_with("waproto");
        if !ok {
            faults.push(format!("not allowed: {name}"));
        }
        let flat = line.replace(' ', "");
        let features = |l: &str| -> Vec<String> {
            l.split("features=[")
                .nth(1)
                .and_then(|f| f.split(']').next())
                .map(|f| {
                    f.split(',')
                        .map(|s| s.trim().trim_matches('"').to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        match name {
            "whatsapp-rust" => {
                let mut got = features(&flat);
                got.sort();
                let mut want: Vec<String> = WA_FEATURES.iter().map(|s| s.to_string()).collect();
                want.sort();
                if !flat.contains("default-features=false") || got != want {
                    faults.push(format!("whatsapp-rust features: {line}"));
                }
            }
            "whatsapp-rust-sqlite-storage" if !flat.contains("default-features=false") => {
                faults.push(format!("sqlite storage defaults: {line}"));
            }
            _ => {}
        }
    }
    faults
}

#[test]
fn the_manifest_scan_finds_a_stray_dependency_or_feature() {
    for bad in [
        "[dependencies]\nreqwest = \"0.12\"",
        "[dependencies]\nwhatsapp-rust = \"0.7\"",
        "[dependencies]\nwhatsapp-rust = { version = \"0.7\", default-features = false, features = [\"tokio-transport\", \"tokio-runtime\", \"ureq-client\", \"tokio-native\", \"signal\", \"sqlite-storage\"] }",
        "[dependencies]\nwhatsapp-rust-sqlite-storage = \"0.7\"",
        "[dependencies]\nrusqlite = \"0.41\"",
        "[dependencies.reqwest]\nversion = \"0.12\"",
        "[target.'cfg(unix)'.dependencies]\nreqwest = \"0.12\"",
        "[build-dependencies]\ncc = \"1\"",
        "dependencies.reqwest = \"0.12\"",
    ] {
        assert_eq!(manifest_faults(bad).len(), 1, "{bad}");
    }
    let good = "[dependencies]\nwhatsapp-rust = { version = \"0.7\", default-features = false, features = [\"signal\", \"tokio-native\", \"tokio-runtime\", \"tokio-transport\", \"ureq-client\"] }\nwacore = \"0.7\"\n\n[dev-dependencies]\ntempfile.workspace = true";
    assert!(
        manifest_faults(good).is_empty(),
        "{:?}",
        manifest_faults(good)
    );
}

#[test]
fn the_helper_links_only_what_the_plan_allows() {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let faults = manifest_faults(&manifest);
    assert!(faults.is_empty(), "{faults:#?}");
}

#[test]
fn the_log_scan_flags_a_payload_in_a_log_call() {
    assert_eq!(leaks(r#"log::warn!("{}", text);"#, "log").len(), 1);
    assert_eq!(leaks(r#"log::info!("chat {jid}");"#, "log").len(), 1);
    assert_eq!(leaks("use log::warn;", "log").len(), 1);
    assert_eq!(leaks(r#"println!("{}", text);"#, "log").len(), 1);
    assert!(leaks(r#"log::warn!("a download failed");"#, "log").is_empty());
}

#[test]
fn the_helper_logs_no_payload_and_prints_nothing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 2, "the scan reads the helper's sources");
    let mut found = Vec::new();
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        if f.ends_with("logging.rs") {
            let calls = ["trace!", "debug!", "info!", "warn!", "error!"];
            assert!(
                src.matches("eprint").count() == 1 && !calls.iter().any(|m| src.contains(m)),
                "the logger prints its one line and logs nothing of its own"
            );
            continue;
        }
        if src.contains("eprint") {
            found.push(format!("{}: prints to stderr", f.display()));
        }
        found.extend(
            leaks(&src, "log")
                .into_iter()
                .map(|l| format!("{}: {l}", f.display())),
        );
    }
    assert!(found.is_empty(), "{found:#?}");
}
