//! What one build leaves for the next. A command that names one crate and one that names the
//! workspace share `target/`, so each finds the other's work there, and a changed file is always
//! compiled again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn toml_at(path: &Path) -> toml::Table {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.parse()
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every crate of the workspace: its name and its manifest.
fn crates() -> Vec<(String, toml::Table)> {
    let mut out: Vec<_> = fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .map(|p| {
            let manifest = toml_at(&p);
            let name = manifest["package"]["name"].as_str().unwrap().to_string();
            (name, manifest)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn cargo(dir: &Path, args: &[&str]) -> std::process::Output {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    // The profile as Cargo.toml writes it: CI's compile cache turns incremental builds off.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text == "CARGO_INCREMENTAL" || text.starts_with("CARGO_PROFILE_") {
            command.env_remove(&name);
        }
    }
    let out = command
        .args(args)
        .current_dir(dir)
        .env("CARGO_TERM_COLOR", "never")
        .output()
        .expect("run cargo");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "cargo {args:?}: {err}");
    out
}

/// Crates that link as a `cdylib` and that another crate depends on. Cargo writes a `cdylib` crate's
/// files with no hash in their names, so two builds that differ in one feature overwrite each other
/// and everything above the crate is compiled again on each switch.
fn linked_cdylibs(crates: &[(String, toml::Table)]) -> Vec<String> {
    let depends_on = |manifest: &toml::Table, name: &str| {
        let has = |t: &toml::Table| {
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .iter()
                .any(|k| t.get(*k).is_some_and(|d| d.get(name).is_some()))
        };
        has(manifest)
            || manifest
                .get("target")
                .and_then(|t| t.as_table())
                .is_some_and(|t| t.values().any(|t| t.as_table().is_some_and(has)))
    };
    crates
        .iter()
        .filter(|(_, m)| {
            let kinds = m.get("lib").and_then(|l| l.get("crate-type"));
            kinds.is_some_and(|k| {
                k.as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k.as_str() == Some("cdylib"))
            })
        })
        .filter(|(name, _)| crates.iter().any(|(n, m)| n != name && depends_on(m, name)))
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn no_crate_another_links_is_a_cdylib() {
    assert_eq!(
        linked_cdylibs(&crates()),
        Vec::<String>::new(),
        "put the crate's Worker shell in a crate of its own"
    );
}

#[test]
fn a_cdylib_another_crate_links_is_found() {
    let made = |name: &str, text: &str| (name.to_string(), text.parse::<toml::Table>().unwrap());
    let cdylib = "[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n";
    for user in [
        "[dependencies]\nlow = { path = \"../low\" }\n",
        "[dev-dependencies]\nlow = { path = \"../low\" }\n",
        "[target.'cfg(unix)'.dependencies]\nlow = { path = \"../low\" }\n",
    ] {
        assert_eq!(
            linked_cdylibs(&[made("low", cdylib), made("top", user)]),
            ["low"],
            "{user}"
        );
    }
    assert!(linked_cdylibs(&[made("low", cdylib), made("top", "")]).is_empty());
}

/// A workspace the shape of this one, under its profile: `low` is linked by `top`, whose own build
/// asks for one feature fewer of it than the workspace's does, and takes `low`'s `[lib]` from
/// `brain-relay`.
fn small_workspace(dir: &Path) {
    let real = toml_at(&root().join("Cargo.toml"));
    let mut whole: toml::Table =
        "[workspace]\nresolver = \"3\"\nmembers = [\"low\", \"top\", \"side\"]\n"
            .parse()
            .unwrap();
    whole.insert("profile".into(), real["profile"].clone());
    let relay = toml_at(&root().join("crates/brain-relay/Cargo.toml"));
    let mut low: toml::Table =
        "[package]\nname = \"low\"\nedition = \"2024\"\n[features]\nextra = []\n"
            .parse()
            .unwrap();
    if let Some(lib) = relay.get("lib") {
        low.insert("lib".into(), lib.clone());
    }
    let user = |name: &str, features: &str| {
        format!(
            "[package]\nname = \"{name}\"\nedition = \"2024\"\n[dependencies]\nlow = {{ path = \"../low\", features = [{features}] }}\n"
        )
    };
    let put = |path: &str, text: &str| {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    put("Cargo.toml", &whole.to_string());
    put("low/Cargo.toml", &low.to_string());
    put(
        "low/src/lib.rs",
        "pub fn said() -> &'static str { \"first\" }\n",
    );
    put("top/Cargo.toml", &user("top", ""));
    put(
        "top/src/main.rs",
        "fn main() { println!(\"{}\", low::said()) }\n",
    );
    put("side/Cargo.toml", &user("side", "\"extra\""));
    put(
        "side/src/lib.rs",
        "pub fn said() -> &'static str { low::said() }\n",
    );
}

/// The crates `cargo build` compiled for `selection`.
fn compiled(dir: &Path, selection: &[&str]) -> Vec<String> {
    let mut args = vec!["build", "--offline", "--target-dir", "target"];
    args.extend(selection);
    let err = String::from_utf8(cargo(dir, &args).stderr).unwrap();
    let mut names: Vec<String> = err
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Compiling "))
        .map(|l| l.split(' ').next().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn said(dir: &Path, selection: &[&str]) -> String {
    compiled(dir, selection);
    let exe = format!("target/debug/top{}", std::env::consts::EXE_SUFFIX);
    let out = Command::new(dir.join(exe)).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Going back and forth between one crate and the workspace compiles nothing twice, and a changed
/// file is seen by both.
#[test]
fn a_switch_of_selection_compiles_nothing_and_a_change_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    small_workspace(dir);
    let (one, all): (&[&str], &[&str]) = (&["-p", "top"], &["--workspace"]);
    assert_eq!(said(dir, one), "first");
    assert_eq!(said(dir, all), "first");
    for selection in [one, all, one] {
        assert_eq!(
            compiled(dir, selection),
            Vec::<String>::new(),
            "{selection:?}"
        );
    }

    let source = dir.join("low/src/lib.rs");
    let text = fs::read_to_string(&source).unwrap();
    // The last is the first again: the text that is there now is what counts, not one seen before.
    for word in ["second", "third", "first"] {
        fs::write(&source, text.replace("first", word)).unwrap();
        assert_eq!(compiled(dir, one), ["low", "top"], "{word}");
        assert_eq!(said(dir, one), word);
        assert_eq!(said(dir, all), word);
    }
}
