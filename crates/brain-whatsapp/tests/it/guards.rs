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
    "libsqlite3-sys",
];

/// The library's features, exactly: no `sqlite-storage`, so one SQLite links.
const WA_FEATURES: &[&str] = &[
    "tokio-transport",
    "tokio-runtime",
    "ureq-client",
    "tokio-native",
    "signal",
];

/// What the protocol may link, so no store comes into the helper through it.
const WIRE_ALLOWED: &[&str] = &["brain-platform", "serde", "serde_json"];

/// What is wrong with a manifest: a dependency outside `ALLOWED` (a `wacore` or `waproto` crate
/// is allowed, to name a library type), or a library dependency whose features differ from the
/// constraints'.
fn manifest_faults(manifest: &str, allowed: &[&str]) -> Vec<String> {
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
        let library = name.starts_with("wacore") || name.starts_with("waproto");
        let ok = allowed.contains(&name) || allowed == ALLOWED && library;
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
            "libsqlite3-sys" if features(&flat) != ["bundled"] => {
                faults.push(format!("sqlite features: {line}"));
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
        "[dependencies]\nlibsqlite3-sys = \"0.39\"",
        "[dependencies]\nrusqlite = \"0.41\"",
        "[dependencies.reqwest]\nversion = \"0.12\"",
        "[target.'cfg(unix)'.dependencies]\nreqwest = \"0.12\"",
        "[build-dependencies]\ncc = \"1\"",
        "dependencies.reqwest = \"0.12\"",
    ] {
        assert_eq!(manifest_faults(bad, ALLOWED).len(), 1, "{bad}");
    }
    let good = "[dependencies]\nwhatsapp-rust = { version = \"0.7\", default-features = false, features = [\"signal\", \"tokio-native\", \"tokio-runtime\", \"tokio-transport\", \"ureq-client\"] }\nwacore = \"0.7\"\n\n[dev-dependencies]\ntempfile.workspace = true";
    assert!(
        manifest_faults(good, ALLOWED).is_empty(),
        "{:?}",
        manifest_faults(good, ALLOWED)
    );
}

#[test]
fn the_helper_links_only_what_the_plan_allows() {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let faults = manifest_faults(&manifest, ALLOWED);
    assert!(faults.is_empty(), "{faults:#?}");
    assert!(
        carries_sqlite(&manifest),
        "built alone, the helper links the SQLite it carries and not the computer's"
    );
}

/// Whether a manifest names SQLite's own crate among what ships.
fn carries_sqlite(manifest: &str) -> bool {
    manifest
        .split("[dev-dependencies]")
        .next()
        .unwrap_or_default()
        .lines()
        .any(|l| l.starts_with("libsqlite3-sys =") && l.contains("\"bundled\""))
}

#[test]
fn a_manifest_without_the_bundled_sqlite_is_caught() {
    let line = "libsqlite3-sys = { version = \"0.39\", features = [\"bundled\"] }";
    assert!(carries_sqlite(&format!("[dependencies]\n{line}")));
    for bad in [
        "[dependencies]\nlog = \"0.4\"".to_string(),
        format!("[dependencies]\n# {line}"),
        "[dependencies]\nlibsqlite3-sys = { version = \"0.39\" }".to_string(),
        format!("[dependencies]\n[dev-dependencies]\n{line}"),
    ] {
        assert!(!carries_sqlite(&bad), "{bad}");
    }
}

#[test]
fn the_protocol_needs_no_store() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../brain-whatsapp-wire/Cargo.toml");
    let faults = manifest_faults(&std::fs::read_to_string(path).unwrap(), WIRE_ALLOWED);
    assert!(faults.is_empty(), "{faults:#?}");
    let stray = "[dependencies]\nrusqlite.workspace = true";
    assert_eq!(manifest_faults(stray, WIRE_ALLOWED).len(), 1);
}

#[test]
fn the_log_scan_flags_payloads_and_passes_counts() {
    for bad in [
        r#"log::warn!("{}", text);"#,
        r#"log::warn!("chat {:?}", jid);"#,
        r#"log::info!(chat = %jid, "x");"#,
        r#"log::info!(name, "x");"#,
        r#"log::info!("from {jid}");"#,
        r#"log::debug!(?event, "x");"#,
        r#"match e { _ => log::warn!("{}", text), }"#,
        r#"log::info!(kind = text, "x");"#,
        "use log::warn;\nwarn!(\"{}\", text);",
        "#[log::instrument]\nfn f(text: &str) {}",
        r#"log::info!(n = jid, "x");"#,
        r#"log::info!(count = push_name, "x");"#,
        r#"let kind = text; log::info!(kind, "x");"#,
        r#"let seq = jid; log::info!(seq, "x");"#,
        r#"let n = jid; log::info!("chat {n}");"#,
        r#"log::info!("stored {count} events");"#,
        r#"log::info!(kind = kind(text), "x");"#,
        r#"log::info!(stored = text, "x");"#,
        r#"log::info!(lost = a.stored, "x");"#,
        r#"log::info!(status = code, "x");"#,
        r#"log::info!(status = qr.code, "x");"#,
        r#"log::info!(skipped, "x");"#,
        "use ::log::warn;",
        "extern crate log as t;",
        r#"eprintln!("{}", text);"#,
        r#"println!("{}", text);"#,
        "dbg!(text);",
    ] {
        assert_eq!(leaks(bad, "log").len(), 1, "{bad}");
    }
    for good in [
        r#"log::debug!(n = batch.len(), "applied");"#,
        r#"log::info!(stored = a.stored, replayed = a.replayed, skipped = a.skipped, lost = a.lost, "applied a batch");"#,
        r#"log::warn!(status = exit.code(), "the helper exited");"#,
        r#"log::warn!(seq = e.seq, kind = "gap", "a gap, so the batch waits (for it)");"#,
        "fn kind(e: &Event) -> &'static str { \"x\" }\n\
         log::info!(seq = e.seq, kind = kind(&e.event), \"skipped\");",
    ] {
        assert!(leaks(good, "log").is_empty(), "{good}");
    }
}

/// What a source file outside the logger does that it may not.
fn wiring_faults(name: &str, src: &str) -> Vec<&'static str> {
    let mut faults = Vec::new();
    if src.contains("eprint") || src.contains("stderr") {
        faults.push("prints to stderr");
    }
    let own = src.matches("std::io::stdin()").count();
    if src.contains("tokio::io::stdin") || src.matches("stdin()").count() > own {
        faults.push("a read the runtime waits for before it can stop");
    }
    if name != "session.rs" && src.contains("\"whatsapp.db") {
        faults.push("names the store itself, past `store_path`");
    }
    if name != "session.rs" && src.contains("Runtime::new") {
        faults.push("builds a runtime that would wait for every download");
    }
    faults
}

#[test]
fn the_wiring_scan_finds_each_way_past_it() {
    for bad in [
        "eprintln!(\"x\")",
        "std::io::stderr()",
        "BufReader::new(tokio::io::stdin())",
        "use tokio::io::{stdin, stdout};\nBufReader::new(stdin())",
        "SqliteStore::new(data_dir.join(\"whatsapp.db\"))",
        "tokio::runtime::Runtime::new()",
    ] {
        assert_eq!(wiring_faults("main.rs", bad).len(), 1, "{bad}");
    }
    assert!(wiring_faults("main.rs", "detached(std::io::stdin())").is_empty());
    assert!(wiring_faults("session.rs", "[\"whatsapp.db\"]").is_empty());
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
                src.matches("stderr()").count() == 1
                    && !src.contains("eprint")
                    && !calls.iter().any(|m| src.contains(m)),
                "the logger prints its one line and logs nothing of its own"
            );
            continue;
        }
        let name = f.file_name().unwrap().to_str().unwrap();
        found.extend(
            wiring_faults(name, &src)
                .into_iter()
                .map(|w| format!("{}: {w}", f.display())),
        );
        found.extend(
            leaks(&src, "log")
                .into_iter()
                .map(|l| format!("{}: {l}", f.display())),
        );
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// The crates NOTICE says the reader builds in.
fn credited(notice: &str) -> Vec<&str> {
    notice
        .split("brain-whatsapp builds in ")
        .skip(1)
        .filter_map(|rest| rest.split_whitespace().next())
        .collect()
}

/// What is wrong with NOTICE's credits for the reader. None read is a fault too, or a reworded
/// NOTICE would pass unchecked.
fn credit_faults(notice: &str, lock: &str) -> Vec<String> {
    let names = credited(notice);
    if names.is_empty() {
        return vec!["no credit for the reader was read".into()];
    }
    names
        .into_iter()
        .filter(|n| !lock.contains(&format!("name = \"{n}\"")))
        .map(|n| format!("NOTICE credits the reader with {n}, which Cargo.lock lacks"))
        .collect()
}

#[test]
fn the_credit_scan_finds_an_unlocked_crate_and_no_credit_at_all() {
    let lock = "name = \"whatsapp-rust\"";
    assert!(credit_faults("brain-whatsapp builds in whatsapp-rust 0.7", lock).is_empty());
    for bad in [
        "brain-whatsapp builds in opus-pure 0.1",
        "brain-whatsapp includes whatsapp-rust 0.7",
    ] {
        assert_eq!(credit_faults(bad, lock).len(), 1, "{bad}");
    }
}

/// NOTICE speaks for what ships, so a crate it says the reader builds in is one the build locks.
#[test]
fn every_crate_notice_credits_the_reader_with_is_locked() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |f| std::fs::read_to_string(root.join(f)).unwrap();
    let faults = credit_faults(&read("NOTICE"), &read("Cargo.lock"));
    assert!(faults.is_empty(), "{faults:#?}");
}
