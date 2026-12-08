//! Each crate is an owned folder: its rules are in its `CONTEXT.md`, which its one-line
//! `CLAUDE.md` imports so a session working in the crate loads them, and `ARCHITECTURE.md` is
//! the router every session loads through the root `CLAUDE.md`. Each check is a function over a
//! repository root, run on this repository and on a fixture with one fault planted.

use std::fs;
use std::path::{Path, PathBuf};

const HEADINGS: [&str; 4] = ["## Inputs", "## Process", "## Outputs", "## Check"];
const ROUTER_MAX: usize = 9_000;
const CONTRACT_MAX: usize = 40_000;

/// What a `brain-index` session needs from outside its crate: which crate decides what a note may
/// disclose, and how a Unix-only test is written for CI.
const KEPT: [&str; 2] = [
    "- `brain-note`: one note. Frontmatter that round-trips byte for byte, the one function that decides what a note may disclose, who the person's choice lets read it (`Sharing`), the vault's own id file `.brain` (`Mark`), ids, wikilinks, the vault walk and the promote gate.",
    "A test that means something only on Unix (file modes) asserts the Unix fact under `cfg(unix)` and the Windows fact under `cfg(windows)` inside `brain-platform`'s tests; neither is skipped.",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every directory under `crates/` with a `Cargo.toml`, as (name, path).
fn crates(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("Cargo.toml").exists())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    out.sort();
    out
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// The lines under `heading` in `text`, up to the next `## ` heading.
fn section<'a>(text: &'a str, heading: &str) -> Vec<&'a str> {
    text.lines()
        .skip_while(|l| *l != heading)
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .collect()
}

fn contract_faults(root: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, dir) in crates(root) {
        if read(&dir.join("CLAUDE.md")).as_deref() != Some("@CONTEXT.md\n") {
            faults.push(format!("{name}: CLAUDE.md is not exactly @CONTEXT.md"));
        }
        let Some(text) = read(&dir.join("CONTEXT.md")) else {
            faults.push(format!("{name}: no CONTEXT.md"));
            continue;
        };
        if text.lines().next() != Some(&format!("# {name}")) {
            faults.push(format!("{name}: CONTEXT.md does not start # {name}"));
        }
        let found: Vec<&str> = text.lines().filter(|l| l.starts_with("## ")).collect();
        if found != HEADINGS {
            faults.push(format!("{name}: CONTEXT.md headings are {found:?}"));
        }
    }
    faults
}

/// The brain crates a contract's Inputs names against those its `[dependencies]` names.
fn input_faults(root: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, dir) in crates(root) {
        let Some(text) = read(&dir.join("CONTEXT.md")) else {
            continue;
        };
        let mut named: Vec<String> = section(&text, "## Inputs")
            .join("\n")
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|w| *w == "brain" || w.starts_with("brain-"))
            .map(str::to_string)
            .collect();
        named.sort();
        named.dedup();
        let manifest: toml::Table = read(&dir.join("Cargo.toml")).unwrap().parse().unwrap();
        let mut deps: Vec<String> = manifest
            .get("dependencies")
            .and_then(|d| d.as_table())
            .map(|d| d.keys().filter(|k| k.starts_with("brain")).cloned().collect())
            .unwrap_or_default();
        deps.sort();
        if named != deps {
            faults.push(format!("{name}: Inputs name {named:?}, Cargo.toml {deps:?}"));
        }
    }
    faults
}

fn router_faults(root: &Path) -> Vec<String> {
    let router = read(&root.join("ARCHITECTURE.md")).unwrap_or_default();
    crates(root)
        .into_iter()
        .map(|(name, _)| format!("`crates/{name}/CONTEXT.md`"))
        .filter(|path| !router.contains(path.as_str()))
        .collect()
}

fn size_faults(root: &Path) -> Vec<String> {
    let len = |p: &Path| fs::metadata(p).map(|m| m.len() as usize).unwrap_or(0);
    let mut faults = Vec::new();
    let router = len(&root.join("ARCHITECTURE.md"));
    if router > ROUTER_MAX {
        faults.push(format!("ARCHITECTURE.md is {router} bytes"));
    }
    for (name, dir) in crates(root) {
        let contract = len(&dir.join("CONTEXT.md"));
        if contract > CONTRACT_MAX {
            faults.push(format!("{name}: CONTEXT.md is {contract} bytes"));
        }
    }
    faults
}

fn kept_faults(root: &Path) -> Vec<String> {
    let router = read(&root.join("ARCHITECTURE.md")).unwrap_or_default();
    let mut faults: Vec<String> = KEPT
        .iter()
        .filter(|kept| !router.contains(*kept))
        .map(|kept| format!("router lost: {}", &kept[..40]))
        .collect();
    let claude = read(&root.join("CLAUDE.md")).unwrap_or_default();
    if !claude.lines().any(|l| l == "@ARCHITECTURE.md") {
        faults.push("CLAUDE.md does not import ARCHITECTURE.md".to_string());
    }
    faults
}

/// A repository of two crates that passes every check, `brain-a` depending on `brain-b`.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    for (name, deps, inputs) in [
        ("brain-a", "brain-b = { path = \"../brain-b\" }\n", "`brain-b`."),
        ("brain-b", "", "No brain crate."),
    ] {
        put(
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{deps}\n[dev-dependencies]\nbrain-c = {{ path = \"../brain-c\" }}\n"),
        );
        put(&format!("crates/{name}/CLAUDE.md"), "@CONTEXT.md\n");
        put(
            &format!("crates/{name}/CONTEXT.md"),
            &format!("# {name}\n\n## Inputs\n\n{inputs}\n\n## Process\n\nx\n\n## Outputs\n\nx\n\n## Check\n\nx\n"),
        );
    }
    put(
        "ARCHITECTURE.md",
        &format!(
            "# Architecture\n\n{} Contract: `crates/brain-a/CONTEXT.md`.\n\n{}\n\n`crates/brain-b/CONTEXT.md`\n",
            KEPT[0], KEPT[1]
        ),
    );
    put("CLAUDE.md", "# x\n\n@ARCHITECTURE.md\n");
    dir
}

/// Runs `check` on this repository and on the clean fixture, both clean, then on the fixture
/// after `plant`, which must fail.
fn holds(check: fn(&Path) -> Vec<String>, plant: impl Fn(&Path)) {
    assert_eq!(check(&repo()), Vec::<String>::new());
    let dir = fixture();
    assert_eq!(check(dir.path()), Vec::<String>::new());
    plant(dir.path());
    assert_ne!(check(dir.path()), Vec::<String>::new());
}

#[test]
fn every_crate_has_a_context_contract_and_imports_it() {
    holds(contract_faults, |root| {
        fs::remove_file(root.join("crates/brain-b/CONTEXT.md")).unwrap()
    });
    holds(contract_faults, |root| {
        fs::write(root.join("crates/brain-b/CLAUDE.md"), "Read CONTEXT.md.\n").unwrap()
    });
    holds(contract_faults, |root| {
        let p = root.join("crates/brain-b/CONTEXT.md");
        let text = read(&p).unwrap().replace("## Outputs", "## Out");
        fs::write(p, text).unwrap()
    });
}

#[test]
fn a_contracts_inputs_are_its_brain_dependencies() {
    holds(input_faults, |root| {
        let p = root.join("crates/brain-b/Cargo.toml");
        let text = read(&p)
            .unwrap()
            .replace("[dependencies]\n", "[dependencies]\nbrain-d = { path = \"../brain-d\" }\n");
        fs::write(p, text).unwrap()
    });
}

#[test]
fn the_architecture_router_names_every_crate_contract() {
    holds(router_faults, |root| {
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p).unwrap().replace("`crates/brain-b/CONTEXT.md`", "");
        fs::write(p, text).unwrap()
    });
}

#[test]
fn the_architecture_router_and_each_contract_stay_small() {
    holds(size_faults, |root| {
        fs::write(root.join("crates/brain-a/CONTEXT.md"), "x".repeat(CONTRACT_MAX + 1)).unwrap()
    });
    holds(size_faults, |root| {
        fs::write(root.join("ARCHITECTURE.md"), "x".repeat(ROUTER_MAX + 1)).unwrap()
    });
}

#[test]
fn the_router_keeps_what_every_crate_needs() {
    holds(kept_faults, |root| {
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p).unwrap().replace(KEPT[1], "");
        fs::write(p, text).unwrap()
    });
    holds(kept_faults, |root| {
        fs::write(root.join("CLAUDE.md"), "How the code fits together: `ARCHITECTURE.md`.\n").unwrap()
    });
}
