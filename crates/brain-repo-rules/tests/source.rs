//! Scans of the repo's own source: platform code, file writes and the clock each live in one place,
//! and crates depend only downward. Each scan is a function over files read in, so a fixture can
//! show it fails on a violation.

#[path = "source/screen_read.rs"]
mod screen_read;

use std::fs;
use std::path::{Path, PathBuf};

/// The crates in layer order; each may depend only on crates before it.
const LAYERS: &[&str] = &[
    "brain-report",
    "brain-seal",
    "brain-wire",
    "brain-platform",
    "brain-whatsapp-wire",
    "brain-whatsapp",
    "brain-names",
    "brain-note",
    "brain-index",
    "brain-chats",
    "brain-hours",
    "brain-screen",
    "brain-money",
    "brain-work",
    "brain-release",
    "brain-serve",
    "brain-reflex",
    "brain-sync",
    "brain-relay",
    "brain",
    "brain-usage",
];
const DB_RS: &str = "crates/brain-index/src/db.rs";
const VAULT_RS: &str = "crates/brain-note/src/vault.rs";

const PLATFORM: &str = "brain-platform";
const SEAL: &str = "brain-seal";
const FS_RS: &str = "crates/brain-platform/src/fs.rs";
const CLOCK_RS: &str = "crates/brain-platform/src/clock.rs";

/// One production source file: its crate, its path from the repo root with `/`, and its text.
#[derive(Clone)]
struct Source {
    krate: String,
    path: String,
    text: String,
}

fn src(krate: &str, path: &str, text: &str) -> Source {
    Source {
        krate: krate.into(),
        path: path.into(),
        text: text.into(),
    }
}

fn manifest(name: &str, text: &str) -> (String, toml::Table) {
    (name.into(), text.parse().unwrap())
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn crate_dirs() -> Vec<(String, PathBuf)> {
    fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), p))
        .collect()
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every `.rs` file under a crate's `src/`, which is production code; `tests/` is exempt.
fn repo_sources() -> Vec<Source> {
    let root = root();
    let mut out = Vec::new();
    for (name, dir) in crate_dirs() {
        let mut files = Vec::new();
        rs_files(&dir.join("src"), &mut files);
        for f in files {
            let rel = f.strip_prefix(&root).unwrap();
            let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            out.push(src(&name, &rel.join("/"), &fs::read_to_string(&f).unwrap()));
        }
    }
    assert!(!out.is_empty(), "no production sources found");
    out
}

/// The root manifest's `[workspace.dependencies]`.
fn workspace_dependencies() -> toml::Table {
    let text = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    let mut root: toml::Table = text.parse().unwrap();
    let workspace = root.remove("workspace").and_then(|w| w.as_table().cloned());
    workspace
        .and_then(|mut w| w.remove("dependencies"))
        .and_then(|d| d.as_table().cloned())
        .unwrap()
}

fn repo_manifests() -> Vec<(String, toml::Table)> {
    crate_dirs()
        .into_iter()
        .map(|(name, dir)| {
            let text = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
            manifest(&name, &text)
        })
        .collect()
}

/// The predicate inside each `cfg(`, `cfg!(` or the first argument of `cfg_attr(`.
fn cfg_predicates(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(at) = text[i..].find("cfg") {
        let start = i + at;
        i = start + 3;
        if start > 0 && ident(bytes[start - 1]) {
            continue;
        }
        let rest = &text[i..];
        let (open, attr) = if rest.starts_with('(') {
            (i, false)
        } else if rest.starts_with("!(") {
            (i + 1, false)
        } else if rest.starts_with("_attr(") {
            (i + 5, true)
        } else {
            continue;
        };
        let mut depth = 0;
        let mut end = bytes.len();
        let mut first_comma = None;
        for (k, &b) in bytes.iter().enumerate().skip(open) {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = k;
                        break;
                    }
                }
                b',' if depth == 1 && first_comma.is_none() => first_comma = Some(k),
                _ => {}
            }
        }
        let close = if attr {
            first_comma.unwrap_or(end)
        } else {
            end
        };
        out.push(text[open + 1..close].to_string());
        i = end;
    }
    out
}

#[derive(PartialEq)]
enum Tok {
    Ident(String),
    Str,
    Punct(char),
}

fn tokens(predicate: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut chars = predicate.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c == '"' {
            while let Some(c) = chars.next() {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => break,
                    _ => {}
                }
            }
            out.push(Tok::Str);
        } else if c.is_alphanumeric() || c == '_' {
            let mut s = c.to_string();
            while let Some(&n) = chars.peek().filter(|n| n.is_alphanumeric() || **n == '_') {
                s.push(n);
                chars.next();
            }
            out.push(Tok::Ident(s));
        } else {
            out.push(Tok::Punct(c));
        }
    }
    out
}

/// Whether a cfg predicate names the platform: `unix`, `windows`, `target_os` or `target_family`
/// as an option name anywhere inside `any`, `all` or `not`. A string value is never a name, and a
/// predicate the reader cannot follow counts as platform code.
fn names_platform(predicate: &str) -> bool {
    fn pred(t: &[Tok], i: &mut usize) -> Option<bool> {
        let Some(Tok::Ident(name)) = t.get(*i) else {
            return None;
        };
        *i += 1;
        match t.get(*i) {
            Some(Tok::Punct('(')) => {
                *i += 1;
                let mut hit = false;
                loop {
                    if t.get(*i) == Some(&Tok::Punct(')')) {
                        *i += 1;
                        return Some(hit);
                    }
                    hit |= pred(t, i)?;
                    if t.get(*i) == Some(&Tok::Punct(',')) {
                        *i += 1;
                    }
                }
            }
            Some(Tok::Punct('=')) => {
                *i += 1;
                (t.get(*i) == Some(&Tok::Str)).then(|| {
                    *i += 1;
                    is_platform(name)
                })
            }
            _ => Some(is_platform(name)),
        }
    }
    fn is_platform(name: &str) -> bool {
        matches!(name, "unix" | "windows" | "target_os" | "target_family")
    }
    let t = tokens(predicate);
    let mut i = 0;
    match pred(&t, &mut i) {
        Some(hit) if i == t.len() => hit,
        _ => true,
    }
}

fn platform_code(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| s.krate != PLATFORM) {
        if s.text.contains("std::os::") {
            out.push(format!("{}: std::os outside {PLATFORM}", s.path));
        }
        for p in cfg_predicates(&s.text) {
            if names_platform(&p) {
                out.push(format!("{}: cfg({p}) outside {PLATFORM}", s.path));
            }
        }
    }
    out
}

fn platform_manifests(manifests: &[(String, toml::Table)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, m) in manifests.iter().filter(|(n, _)| n != PLATFORM) {
        for key in m
            .get("target")
            .and_then(|t| t.as_table())
            .into_iter()
            .flatten()
            .map(|(k, _)| k)
        {
            if names_platform(key.trim_start_matches("cfg(").trim_end_matches(')')) {
                out.push(format!("{name}: [target.'{key}'] outside {PLATFORM}"));
            }
        }
    }
    out
}

/// Every std and tempfile route that changes the disk. `rename(` also catches `fs::rename(` but
/// not the platform crate's `rename_within(`.
const WRITES: &[&str] = &[
    "fs::write",
    "fs::copy",
    "create_dir(",
    "create_dir_all(",
    "hard_link",
    "soft_link",
    "symlink_file",
    "symlink_dir",
    "set_permissions",
    "File::create",
    "File::options",
    "OpenOptions",
    "persist(",
    "remove_file",
    "remove_dir",
    "rename(",
];

fn file_writes(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| s.path != FS_RS) {
        for w in WRITES {
            if s.text.contains(w) {
                out.push(format!("{}: {w} outside {FS_RS}", s.path));
            }
        }
    }
    out
}

/// One function opens every SQLite database, so every store gets the same privacy, WAL and
/// migration rules.
fn connection_openers(sources: &[Source]) -> Vec<String> {
    sources
        .iter()
        .filter(|s| s.path != DB_RS && s.text.contains("Connection::open"))
        .map(|s| format!("{}: Connection::open outside {DB_RS}", s.path))
        .collect()
}

#[test]
fn one_connection_opener() {
    assert_eq!(connection_openers(&repo_sources()), Vec::<String>::new());
    let stray = [src(
        "brain",
        "crates/brain/src/usage.rs",
        "let c = rusqlite::Connection::open(path)?;",
    )];
    assert_eq!(connection_openers(&stray).len(), 1);
    let home = [src("brain-index", DB_RS, "Connection::open(path)")];
    assert_eq!(connection_openers(&home), Vec::<String>::new());
}

#[path = "source/screen.rs"]
mod screen;

const FILES_RS: &str = "crates/brain-index/src/files.rs";

/// The data files are named once, in `files.rs`: a second spelling opens a file the writer no
/// longer keeps, as `index.db` did after the store came.
fn data_file_names(sources: &[Source]) -> Vec<String> {
    sources
        .iter()
        .filter(|s| s.path != FILES_RS)
        .flat_map(|s| {
            ["index.db", "index-2.db", "store.db"]
                .into_iter()
                .filter(|name| s.text.contains(name))
                .map(|name| format!("{}: names {name} outside {FILES_RS}", s.path))
        })
        .collect()
}

#[test]
fn the_index_is_opened_by_one_name() {
    assert_eq!(data_file_names(&repo_sources()), Vec::<String>::new());
    let quoted = [src(
        "brain",
        "crates/brain/src/cli.rs",
        r#"dirs.data.join("index.db")"#,
    )];
    assert_eq!(data_file_names(&quoted).len(), 1);
    let comment = [src(
        "brain",
        "crates/brain/src/mcp.rs",
        "// opens index-2.db",
    )];
    assert_eq!(data_file_names(&comment).len(), 1);
    let home = [src(
        "brain-index",
        FILES_RS,
        r#"pub const INDEX: &str = "index-2.db";"#,
    )];
    assert_eq!(data_file_names(&home), Vec::<String>::new());
}

fn clock_allows(sources: &[Source]) -> Vec<String> {
    sources
        .iter()
        .filter(|s| s.text.contains("clippy::disallowed_methods") != (s.path == CLOCK_RS))
        .map(|s| format!("{}: the clock allow belongs in {CLOCK_RS} alone", s.path))
        .collect()
}

/// Every dependency of a manifest, of any kind and for any target, renamed or not, as the table
/// it is in, the name it is given, the package it names and its spec.
fn dependency_specs(m: &toml::Table) -> Vec<(&'static str, &str, &str, &toml::Value)> {
    let targets = m.get("target").and_then(|t| t.as_table());
    let tables = std::iter::once(m).chain(
        targets
            .into_iter()
            .flat_map(|t| t.values().filter_map(|v| v.as_table())),
    );
    let mut out = Vec::new();
    for table in tables {
        for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
            let deps = table.get(kind).and_then(|d| d.as_table());
            for (key, spec) in deps.into_iter().flatten() {
                let package = spec.get("package").and_then(|p| p.as_str());
                out.push((kind, key.as_str(), package.unwrap_or(key), spec));
            }
        }
    }
    out
}

/// Every dependency of a manifest, as the table it is in and the package it names.
fn dependencies(m: &toml::Table) -> Vec<(&'static str, &str)> {
    dependency_specs(m)
        .into_iter()
        .map(|(kind, _, package, _)| (kind, package))
        .collect()
}

/// Every crate is in `LAYERS` (or is this rules crate), and every dependency of any kind, renamed
/// or per-target, points to a crate below it. A crate's own dev-dependency is no edge.
fn layers(manifests: &[(String, toml::Table)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, m) in manifests {
        let Some(rank) = LAYERS.iter().position(|l| l == name) else {
            if name != "brain-repo-rules" {
                out.push(format!("{name} is not in LAYERS"));
            }
            continue;
        };
        for (kind, dep) in dependencies(m) {
            if LAYERS
                .iter()
                .position(|l| *l == dep)
                .is_some_and(|d| d >= rank)
                && (kind, dep) != ("dev-dependencies", name.as_str())
            {
                out.push(format!("{name} depends on {dep}, which is not below it"));
            }
        }
    }
    out
}

/// The brain crates `brain-seal` depends on, itself aside.
fn brain_dependencies(manifests: &[(String, toml::Table)]) -> Vec<String> {
    manifests
        .iter()
        .filter(|(name, _)| name == SEAL)
        .flat_map(|(_, m)| dependencies(m))
        .filter(|(_, dep)| dep.starts_with("brain") && *dep != SEAL)
        .map(|(kind, dep)| format!("{SEAL} has {dep} in its {kind}"))
        .collect()
}

#[test]
fn cfg_scan_reads_nested_predicates() {
    let src = r#"#[cfg(any(test, not(unix)))] fn a() {} fn b() { if cfg!(target_family = "wasm") {} }
        #[cfg(feature = "x")] fn c() {} #[cfg(feature = "windows")] fn d() {}
        #[cfg_attr(unix, derive(Debug))] struct E; #[cfg_attr(test, derive(Debug))] struct F;"#;
    let hits: Vec<bool> = cfg_predicates(src)
        .iter()
        .map(|p| names_platform(p))
        .collect();
    assert_eq!(hits, vec![true, true, false, false, true, false]);
}

#[test]
fn platform_code_lives_in_one_crate() {
    assert_eq!(platform_code(&repo_sources()), Vec::<String>::new());
    assert_eq!(platform_manifests(&repo_manifests()), Vec::<String>::new());
}

#[test]
fn the_platform_scan_catches_os_code_elsewhere() {
    let fixture = [
        src(
            "brain-note",
            "crates/brain-note/src/a.rs",
            "use std::os::unix::fs::PermissionsExt;",
        ),
        src(
            "brain-note",
            "crates/brain-note/src/b.rs",
            "#[cfg(all(test, target_os = \"macos\"))] fn b() {}",
        ),
        src(
            "brain-platform",
            "crates/brain-platform/src/c.rs",
            "#[cfg(unix)] use std::os::unix;",
        ),
    ];
    let found = platform_code(&fixture);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|f| f.starts_with("crates/brain-note/")));
}

#[test]
fn the_platform_scan_catches_a_target_table_elsewhere() {
    let fixture = [
        manifest(
            "brain-note",
            "[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n",
        ),
        manifest(
            "brain-index",
            "[target.x86_64-pc-windows-msvc.dependencies]\nwindows-sys = \"0.59\"\n",
        ),
        manifest(
            "brain-platform",
            "[target.'cfg(windows)'.dependencies]\nwindows-sys = \"0.59\"\n",
        ),
    ];
    let found = platform_manifests(&fixture);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(!found.iter().any(|f| f.starts_with(PLATFORM)));
}

#[test]
fn file_writes_live_in_the_platform_crate() {
    assert_eq!(file_writes(&repo_sources()), Vec::<String>::new());
}

#[test]
fn the_write_scan_catches_every_route_to_disk() {
    let routes = [
        "std::fs::write(p, b)",
        "std::fs::copy(a, b)",
        "std::fs::create_dir_all(p)",
        "std::fs::create_dir(p)",
        "std::fs::hard_link(a, b)",
        "std::fs::set_permissions(p, perm)",
        "std::fs::File::options().write(true).open(p)",
        "OpenOptions::new().append(true).open(p)",
        "tmp.persist(p)",
        "std::fs::remove_file(p)",
        "rename(a, b)",
    ];
    for r in routes {
        let fixture = [src("brain-note", "crates/brain-note/src/a.rs", r)];
        assert!(
            !file_writes(&fixture).is_empty(),
            "{r} passed the write scan"
        );
    }
    let fine = [
        src("brain-platform", FS_RS, "std::fs::write(p, b)"),
        src(
            "brain-note",
            "crates/brain-note/src/a.rs",
            "brain_platform::fs::rename_within(r, a, b); create_dir_private(p); is_symlink()",
        ),
    ];
    assert_eq!(file_writes(&fine), Vec::<String>::new());
}

#[test]
fn the_clock_allow_lives_in_clock_rs() {
    assert_eq!(clock_allows(&repo_sources()), Vec::<String>::new());
}

#[test]
fn the_clock_scan_catches_a_stray_or_missing_allow() {
    let allow = "#[allow(clippy::disallowed_methods)] fn now() {}";
    let stray = [
        src("brain-platform", CLOCK_RS, allow),
        src("brain-note", "crates/brain-note/src/a.rs", allow),
    ];
    assert_eq!(clock_allows(&stray).len(), 1);
    let missing = [src("brain-platform", CLOCK_RS, "fn now() {}")];
    assert_eq!(clock_allows(&missing).len(), 1);
}

/// clippy.toml's `allow-invalid` hides a misspelled path, so the list is read here: every clock
/// read the spec names must be disallowed outside clock.rs.
#[test]
fn clippy_disallows_every_clock_read() {
    let clippy: toml::Table = fs::read_to_string(root().join("clippy.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let paths: Vec<&str> = clippy["disallowed-methods"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.get("path").and_then(|p| p.as_str()))
        .collect();
    for read in [
        "std::time::SystemTime::now",
        "jiff::Timestamp::now",
        "jiff::Zoned::now",
    ] {
        assert!(
            paths.contains(&read),
            "clippy.toml does not disallow {read}"
        );
    }
}

#[test]
fn layers_point_down() {
    assert_eq!(layers(&repo_manifests()), Vec::<String>::new());
}

#[test]
fn the_layer_scan_catches_an_upward_or_unlisted_dependency() {
    let cases = [
        manifest(
            "brain-platform",
            "[dependencies]\nbrain-note = { path = \"../brain-note\" }\n",
        ),
        manifest(
            "brain-platform",
            "[dev-dependencies]\nbrain-note = { path = \"../brain-note\" }\n",
        ),
        manifest(
            "brain-note",
            "[build-dependencies]\nbrain-index = { path = \"../brain-index\" }\n",
        ),
        manifest(
            "brain-note",
            "[dependencies]\nidx = { package = \"brain-index\", path = \"../brain-index\" }\n",
        ),
        manifest(
            "brain-note",
            "[target.'cfg(test)'.dependencies]\nbrain = { path = \"../brain\" }\n",
        ),
        manifest("brain-notes", "[dependencies]\n"),
        manifest(
            "brain-seal",
            "[dependencies]\nbrain-seal = { path = \".\" }\n",
        ),
    ];
    for (name, m) in &cases {
        assert!(
            !layers(&[(name.clone(), m.clone())]).is_empty(),
            "{name}: {m} passed the layer scan"
        );
    }
    let fine = [
        manifest(
            "brain-note",
            "[dependencies]\nbrain-platform = { path = \"../brain-platform\" }\n",
        ),
        manifest("brain-repo-rules", "[dev-dependencies]\ntoml = \"0.9\"\n"),
        // A crate turns its own test features on this way, which is no edge between layers.
        manifest(
            "brain-seal",
            "[dev-dependencies]\nbrain-seal = { path = \".\", features = [\"testing\"] }\n",
        ),
    ];
    assert_eq!(layers(&fine), Vec::<String>::new());
}

/// `brain-seal` is meant to be read and published on its own, so it names no other brain crate.
#[test]
fn brain_seal_depends_on_no_brain_crate() {
    let manifests = repo_manifests();
    assert!(manifests.iter().any(|(name, _)| name == SEAL));
    assert_eq!(brain_dependencies(&manifests), Vec::<String>::new());
    for table in [
        "dependencies",
        "dev-dependencies",
        "build-dependencies",
        "target.'cfg(test)'.dependencies",
    ] {
        let renamed = format!("[{table}]\nx = {{ package = \"brain-report\" }}\n");
        assert!(
            !brain_dependencies(&[manifest(SEAL, &renamed)]).is_empty(),
            "{table}"
        );
    }
}

/// `brain-seal`'s `testing` feature seals with a chosen nonce, and `brain-relay`'s links a cipher,
/// which a release must never do. Each brain crate's is turned on in a dev-dependency alone: not in
/// another kind of dependency, not forwarded by a feature, and not by one of its own features.
fn testing_outside_dev_dependencies(manifests: &[(String, toml::Table)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, m) in manifests {
        let mut names = Vec::new();
        for (kind, key, package, spec) in dependency_specs(m) {
            if !package.starts_with("brain") {
                continue;
            }
            names.push(key);
            let features = spec.get("features").and_then(|f| f.as_array());
            let on = features.is_some_and(|f| f.iter().any(|f| f.as_str() == Some("testing")));
            if on && kind != "dev-dependencies" {
                out.push(format!("{name} turns {package}'s testing on in its {kind}"));
            }
        }
        let features = m.get("features").and_then(|f| f.as_table());
        for (feature, list) in features.into_iter().flatten() {
            for item in list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| i.as_str())
            {
                let forwarded = item
                    .strip_suffix("/testing")
                    .map(|dep| dep.trim_end_matches('?'))
                    .is_some_and(|dep| names.contains(&dep));
                let own = name.starts_with("brain") && item == "testing";
                if forwarded || own {
                    out.push(format!("{name}: feature {feature} turns on {item}"));
                }
            }
        }
    }
    out
}

#[test]
fn a_testing_feature_is_for_dev_dependencies_alone() {
    let mut manifests = repo_manifests();
    let workspace: toml::Table = fs::read_to_string(root().join("Cargo.toml"))
        .unwrap()
        .parse()
        .unwrap();
    // The root's `[workspace.dependencies]` are dependencies of whoever inherits them.
    manifests.push((
        "workspace".into(),
        workspace["workspace"].as_table().unwrap().clone(),
    ));
    assert_eq!(
        testing_outside_dev_dependencies(&manifests),
        Vec::<String>::new()
    );

    let on = "{ path = \"../brain-seal\", features = [\"testing\"] }";
    for text in [
        format!("[dependencies]\nbrain-seal = {on}\n"),
        format!("[build-dependencies]\nbrain-seal = {on}\n"),
        format!("[target.'cfg(unix)'.dependencies]\nbrain-seal = {on}\n"),
        "[dependencies]\nseal = { package = \"brain-seal\", features = [\"testing\"] }\n".into(),
        "[dependencies]\nbrain-seal = { workspace = true, features = [\"a\", \"testing\"] }\n"
            .into(),
        "[dependencies.brain-seal]\nworkspace = true\nfeatures = [\"testing\"]\n".into(),
        "[dependencies]\nbrain-seal = { path = \"../brain-seal\", optional = true }\n\
         [features]\nsync = [\"brain-seal/testing\"]\n"
            .into(),
        "[dependencies]\nbrain-seal = { path = \"../brain-seal\", optional = true }\n\
         [features]\nsync = [\"brain-seal?/testing\"]\n"
            .into(),
        "[dependencies]\nseal = { package = \"brain-seal\", path = \"../brain-seal\" }\n\
         [features]\nsync = [\"seal/testing\"]\n"
            .into(),
        "[features]\ndefault = [\"testing\"]\ntesting = []\n".into(),
        "[dependencies]\nbrain-relay = { path = \"../brain-relay\", features = [\"testing\"] }\n"
            .into(),
        "[dependencies]\nbrain = { path = \"../brain\", features = [\"testing\"] }\n".into(),
    ] {
        let seal = text.contains("testing = []");
        let name = if seal { SEAL } else { "brain-sync" };
        assert_eq!(
            testing_outside_dev_dependencies(&[manifest(name, &text)]).len(),
            1,
            "{text}"
        );
    }
    for name in ["brain", "brain-relay"] {
        let own = "[features]\ndefault = [\"testing\"]\n";
        let found = testing_outside_dev_dependencies(&[manifest(name, own)]);
        assert_eq!(found.len(), 1, "{name}");
    }
    let workspace =
        "[dependencies]\nbrain-seal = { path = \"crates/brain-seal\", features = [\"testing\"] }\n";
    assert_eq!(
        testing_outside_dev_dependencies(&[manifest("workspace", workspace)]).len(),
        1
    );

    for text in [
        format!("[dev-dependencies]\nbrain-seal = {on}\n"),
        format!("[target.'cfg(unix)'.dev-dependencies]\nbrain-seal = {on}\n"),
        "[dependencies]\nbrain-seal = { path = \"../brain-seal\" }\n".into(),
        "[dependencies]\nbrain-seal = { path = \"../brain-seal\", features = [\"other\"] }\n"
            .into(),
        "[dependencies]\nother = { path = \"../other\", features = [\"testing\"] }\n".into(),
        "[dependencies]\nbrain-seal = { path = \"../brain-seal\", optional = true }\n\
         [features]\nsync = [\"brain-seal\"]\nother = [\"other/testing\"]\n"
            .into(),
        "[features]\ntesting = []\n".into(),
    ] {
        let name = if text.starts_with("[features]") {
            SEAL
        } else {
            "brain-sync"
        };
        assert_eq!(
            testing_outside_dev_dependencies(&[manifest(name, &text)]),
            Vec::<String>::new(),
            "{text}"
        );
    }
}

/// The folders `Layout` names, each compared only through its case-folding methods: macOS and
/// Windows disks ignore case, so `Working-Memory/` is the memory folder.
const FOLDERS: &[&str] = &["inbox", "private", "archive", "memory"];

/// What stands inside the parenthesis that opens at the start of `rest`.
fn argument(rest: &str) -> &str {
    let mut depth = 0;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &rest[..i];
                }
            }
            _ => {}
        }
    }
    rest
}

/// Whether `text` holds `name` as a whole word.
fn mentions(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word))
}

/// Comparisons of a path with a layout folder, or with a local bound to one.
fn folder_compares(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| s.path != VAULT_RS) {
        let mut names: Vec<String> = FOLDERS.iter().map(|f| format!("layout.{f}")).collect();
        let bound: Vec<String> = s
            .text
            .lines()
            .filter(|l| names.iter().any(|n| mentions(l, n)))
            .filter_map(|l| l.trim_start().strip_prefix("let "))
            .map(|l| {
                l.trim_start_matches("mut ")
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect()
            })
            .collect();
        names.extend(bound);
        let hit = |text: &str| names.iter().any(|n| mentions(text, n));
        for method in [".starts_with(", ".strip_prefix(", ".ends_with("] {
            for (at, _) in s.text.match_indices(method) {
                let on = s.text[..at].trim_end();
                if hit(argument(&s.text[at + method.len() - 1..]))
                    || names.iter().any(|n| on.ends_with(n.as_str()))
                {
                    let line = s.text[..at].matches('\n').count() + 1;
                    out.push(format!("{}:{line}: {method}) on a layout folder", s.path));
                }
            }
        }
        for (i, line) in s.text.lines().enumerate() {
            if (line.contains(" == ") || line.contains(" != ")) && hit(line) {
                out.push(format!("{}:{}: a layout folder compared", s.path, i + 1));
            }
        }
    }
    out
}

#[test]
fn layout_folders_are_compared_only_without_case() {
    assert_eq!(folder_compares(&repo_sources()), Vec::<String>::new());
}

#[test]
fn the_folder_scan_catches_a_case_sensitive_compare() {
    let caught = [
        "!rel.starts_with(&dst.layout.memory)",
        "path.strip_prefix(&vault.layout.memory).ok()?",
        "vault.layout.archive.ends_with(name)",
        "first == vault.layout.private.as_os_str()",
        "rel.starts_with(\n    &self.layout.inbox,\n)",
        "let inbox = rel_key(&dst.layout.inbox);\np.starts_with(&format!(\"{inbox}/\"))",
    ];
    for code in caught {
        let fixture = [src("brain", "crates/brain/src/a.rs", code)];
        assert!(
            !folder_compares(&fixture).is_empty(),
            "{code} passed the folder scan"
        );
    }
    let fine = [
        src(
            "brain-note",
            VAULT_RS,
            "rel.starts_with(&self.layout.memory)",
        ),
        src(
            "brain",
            "crates/brain/src/a.rs",
            "let inbox = &vault.layout.inbox;\nlet rel = inbox.join(name);\n\
             if vault.layout.is_memory(rel) {}\nname.starts_with(\"note\")",
        ),
    ];
    assert_eq!(folder_compares(&fine), Vec::<String>::new());
}

const USAGE_RS: &str = "crates/brain/src/usage.rs";
/// The read only client of the person's own Zernio account: GETs to Zernio's hosts alone.
const ZERNIO_RS: &str = "crates/brain/src/zernio/client.rs";

/// No code calls a model: no API host or endpoint, no file that names the `claude` program (by
/// name, by a path ending in it, or as its npm package) and a flag that prints an answer, and no
/// HTTP client but the usage report's and the Zernio feed's. A model stage comes only with the person's yes in a
/// window, so the first one fails here until its own spec moves this rule. It reads text: a name
/// in one file and its flag in another get past it, which `http_clients` does not need to care
/// about, since a crate with no client reaches no host.
fn model_doors(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources {
        for door in ["api.anthropic.com", "/v1/messages"] {
            if s.text.contains(door) {
                out.push(format!("{}: names {door}", s.path));
            }
        }
        if ["\"claude\"", "/claude\"", "/claude-code\""]
            .iter()
            .any(|n| s.text.contains(n))
            && ["\"-p\"", "\"--print\""].iter().any(|f| s.text.contains(f))
        {
            out.push(format!("{}: runs claude to print an answer", s.path));
        }
        if ![USAGE_RS, ZERNIO_RS].contains(&s.path.as_str()) && s.text.contains("reqwest") {
            out.push(format!(
                "{}: an HTTP client outside {USAGE_RS} and {ZERNIO_RS}",
                s.path
            ));
        }
    }
    out
}

/// brain scores pairs with its own reranker, so no source reaches ll-core's, by its path or in a
/// `use` group: that one runs a pair at a time on one session, and calling it would compile the
/// model in a second time.
fn ll_reranks(sources: &[Source]) -> Vec<String> {
    let in_a_group = |text: &str| {
        text.split("ll_core::{")
            .skip(1)
            .any(|rest| rest.split(';').next().is_some_and(|g| g.contains("rerank")))
    };
    sources
        .iter()
        .filter(|s| s.text.contains("ll_core::rerank") || in_a_group(&s.text))
        .map(|s| s.path.clone())
        .collect()
}

#[test]
fn no_source_reaches_ll_cores_reranker() {
    assert_eq!(ll_reranks(&repo_sources()), Vec::<String>::new());
    let planted = |text| [src("brain-index", "crates/brain-index/src/a.rs", text)];
    for reaching in [
        "use ll_core::rerank::rerank;",
        "let r = ll_core::rerank::rerank(q, &docs, 1);",
        "use ll_core::{\n    embed::EmbeddingProvider,\n    rerank::rerank,\n};",
    ] {
        assert_eq!(ll_reranks(&planted(reaching)).len(), 1, "{reaching}");
    }
    let fine = "use ll_core::{embed::EmbeddingProvider, scoring};\nuse crate::rerank;";
    assert_eq!(ll_reranks(&planted(fine)), Vec::<String>::new());
}

/// brain never downloads ONNX Runtime, so no source reaches ll-core's `dylib` module or the
/// bge-small `load` that calls it. Its reranker, the other way in, is held out by `ll_reranks`.
fn ll_runtime_fetches(sources: &[Source]) -> Vec<String> {
    let in_a_group = |text: &str, path: &str, name: &str| {
        text.split(path)
            .skip(1)
            .any(|rest| rest.split(';').next().is_some_and(|g| names(g, name)))
    };
    sources
        .iter()
        .filter(|s| {
            s.text.contains("ll_core::dylib")
                || s.text.contains("bge_small::load")
                || in_a_group(&s.text, "ll_core::{", "dylib")
                || in_a_group(&s.text, "bge_small::{", "load")
        })
        .map(|s| s.path.clone())
        .collect()
}

#[test]
fn no_source_reaches_ll_cores_runtime_download() {
    assert_eq!(ll_runtime_fetches(&repo_sources()), Vec::<String>::new());
    let planted = |text| [src("brain-index", "crates/brain-index/src/a.rs", text)];
    for reaching in [
        "ll_core::dylib::ensure_dylib()?;",
        "use ll_core::{\n    embed::EmbeddingProvider,\n    dylib,\n};",
        "let p = ll_core::models::bge_small::load()?;",
        "use ll_core::models::bge_small::{ensure_model, load};",
    ] {
        assert_eq!(
            ll_runtime_fetches(&planted(reaching)).len(),
            1,
            "{reaching}"
        );
    }
    let fine = "use ll_core::models::bge_small::{BgeSmallProvider, ensure_model};";
    assert_eq!(ll_runtime_fetches(&planted(fine)), Vec::<String>::new());
}

/// A test that loads one of ll-core's own models asks brain for the runtime first, as the product
/// does: the first session makes ONNX Runtime's environment, and ort's own leaves telemetry on.
fn unasked_models(files: &[(String, String)]) -> Vec<String> {
    let unasked_in = |text: &str| {
        let code: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .map(|line| format!("{line}\n"))
            .collect();
        let imported = code.contains("use ll_core::rerank::rerank")
            || code.split("use ll_core::{").skip(1).any(|group| {
                group
                    .split(';')
                    .next()
                    .is_some_and(|g| g.contains("rerank::rerank"))
            });
        code.split("#[test]").any(|test| {
            let first = |calls: &[&str]| calls.iter().filter_map(|c| test.find(c)).min();
            let model = first(&[
                "rerank::rerank(",
                "rerank::rerank_with_report(",
                "BgeSmallProvider::from_files",
                "bge_small::load(",
                if imported {
                    " rerank("
                } else {
                    "rerank::rerank("
                },
            ]);
            let asked = first(&["embed::runtime(", "rerank::local("]);
            model.is_some_and(|model| asked.is_none_or(|asked| asked > model))
        })
    };
    files
        .iter()
        .filter(|(_, text)| unasked_in(text))
        .map(|(path, _)| path.clone())
        .collect()
}

/// The test code of the crate at `dir`: all of `tests/`, and each file of `src/` from where its
/// tests begin.
fn test_code(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for folder in ["tests", "src"] {
        let mut files = Vec::new();
        rs_files(&dir.join(folder), &mut files);
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            let from = match folder {
                "tests" => Some(0),
                _ => ["#[cfg(test)]", "#[test]"]
                    .iter()
                    .filter_map(|mark| text.find(mark))
                    .min(),
            };
            if let Some(from) = from {
                out.push((file, text[from..].to_string()));
            }
        }
    }
    out
}

#[test]
fn a_test_module_under_src_is_test_code() {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in [
        ("tests/a.rs", "fn helper() {}"),
        ("src/plain.rs", "fn product() {}"),
        ("src/x.rs", "fn product() {}\n#[cfg(test)]\nmod tests {}"),
        ("src/x/tests.rs", "use a::b;\n#[test]\nfn t() {}"),
    ] {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let mut read: Vec<String> = test_code(dir.path()).into_iter().map(|f| f.1).collect();
    read.sort();
    assert_eq!(
        read,
        [
            "#[cfg(test)]\nmod tests {}",
            "#[test]\nfn t() {}",
            "fn helper() {}"
        ]
    );
}

#[test]
fn a_test_asks_for_the_runtime_before_ll_cores_models() {
    let root = root();
    let tests: Vec<(String, String)> = crate_dirs()
        .into_iter()
        // This file plants the calls it looks for.
        .filter(|(name, _)| name != "brain-repo-rules")
        .flat_map(|(_, dir)| test_code(&dir))
        .map(|(file, text)| {
            let path = file.strip_prefix(&root).unwrap().display().to_string();
            (path, text)
        })
        .collect();
    assert!(!tests.is_empty(), "no test sources found");
    assert_eq!(unasked_models(&tests), Vec::<String>::new());
    let planted = |text: &str| [("t.rs".to_string(), text.to_string())];
    let rerank = "ll_core::rerank::rerank(q, &docs, 1);";
    let from_files = "BgeSmallProvider::from_files(m, t);";
    for unasked in [
        format!("#[test]\nfn a() {{ {rerank} }}"),
        format!("#[test]\nfn a() {{ {from_files} }}"),
        format!("#[test]\nfn a() {{ {rerank} embed::runtime().unwrap(); }}"),
        "use ll_core::rerank::rerank;\n#[test]\nfn a() { rerank(q, &d, 1); }".to_string(),
        format!("#[test]\nfn a() {{\n    // embed::runtime()\n    {rerank}\n}}"),
        "#[test]\nfn a() { bge_small::load(); }".to_string(),
        "#[test]\nfn a() { ll_core::rerank::rerank_with_report(q, &d, 1); }".to_string(),
        "use ll_core::rerank;\n#[test]\nfn a() { rerank::rerank(q, &d, 1); }".to_string(),
        "use ll_core::{rerank::rerank};\n#[test]\nfn a() { rerank(q, &d, 1); }".to_string(),
        // Another test's ask is in another process.
        format!("#[test]\nfn a() {{ rerank::local(); }}\n#[test]\nfn b() {{ {rerank} }}"),
    ] {
        assert_eq!(unasked_models(&planted(&unasked)).len(), 1, "{unasked}");
    }
    for asked in [
        format!("#[test]\nfn a() {{ embed::runtime().unwrap(); {rerank} }}"),
        format!("#[test]\nfn a() {{ rerank::local().unwrap(); {from_files} }}"),
    ] {
        assert_eq!(
            unasked_models(&planted(&asked)),
            Vec::<String>::new(),
            "{asked}"
        );
    }
}

const EMBED_RS: &str = "crates/brain-index/src/embed.rs";
const RERANK_RS: &str = "crates/brain-index/src/rerank.rs";
const DAEMON_RS: &str = "crates/brain/src/daemon.rs";
const CLI_RS: &str = "crates/brain/src/cli.rs";

/// Whether `text` names `token` as a whole path, not as the tail of another name (`report::` is
/// not `ort::`).
fn names(text: &str, token: &str) -> bool {
    text.match_indices(token).any(|(at, _)| {
        !text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// A model is loaded by one of two homes. The runtime (`ort`, `libloading`) is named only in
/// `embed.rs` and `rerank.rs`, and the embedder's type only in `embed.rs`. In `brain` the models
/// are built only by the daemon, which serves them, and by `brain index`, which runs with no
/// daemon; every other caller asks the daemon through `InferClient`, which loads nothing while a
/// daemon answers. A caller that builds its own would be the copy of the model this is here to
/// stop.
fn model_homes(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources {
        if ![EMBED_RS, RERANK_RS].contains(&s.path.as_str())
            && ["ort::", "libloading::"].iter().any(|t| names(&s.text, t))
        {
            out.push(format!("{}: names the ONNX runtime", s.path));
        }
        if s.path != EMBED_RS && names(&s.text, "BgeSmallProvider") {
            out.push(format!("{}: names BgeSmallProvider", s.path));
        }
        if s.path.starts_with("crates/brain/src/")
            && ![DAEMON_RS, CLI_RS].contains(&s.path.as_str())
        {
            for call in [
                "embed::load(",
                "embed::runtime(",
                "rerank::local(",
                "LocalReranker::load(",
            ] {
                if names(&s.text, call) {
                    out.push(format!("{}: loads a model with {call}", s.path));
                }
            }
        }
    }
    out
}

#[test]
fn models_load_in_their_two_homes() {
    assert_eq!(model_homes(&repo_sources()), Vec::<String>::new());
    let planted = |krate: &str, path: &str, text: &str| [src(krate, path, text)];
    for (krate, path, text) in [
        (
            "brain",
            "crates/brain/src/mcp.rs",
            "let r = ort::session::Session::builder();",
        ),
        (
            "brain-serve",
            "crates/brain-serve/src/a.rs",
            "use libloading::Library;",
        ),
        (
            "brain-index",
            "crates/brain-index/src/search.rs",
            "let p = BgeSmallProvider::from_files(a, b);",
        ),
        ("brain", "crates/brain/src/mcp.rs", "let p = embed::load();"),
        (
            "brain",
            "crates/brain/src/usage.rs",
            "if embed::runtime().is_err() {}",
        ),
        (
            "brain",
            "crates/brain/src/gaps.rs",
            "let r = rerank::local()?;",
        ),
        (
            "brain",
            "crates/brain/src/hook.rs",
            "let r = LocalReranker::load(4);",
        ),
        (
            "brain",
            "crates/brain/src/new_command.rs",
            "let p = brain_index::embed::load();",
        ),
    ] {
        assert_eq!(
            model_homes(&planted(krate, path, text)).len(),
            1,
            "{path}: {text}"
        );
    }
    for (krate, path, text) in [
        (
            "brain",
            "crates/brain/src/daemon.rs",
            "let p = embed::load(); LocalReranker::load(8);",
        ),
        (
            "brain",
            "crates/brain/src/cli.rs",
            "let p = embed::load(); rerank::local();",
        ),
        (
            "brain-index",
            "crates/brain-index/src/rerank.rs",
            "use ort::session::Session;",
        ),
        (
            "brain-index",
            "crates/brain-index/src/embed.rs",
            "BgeSmallProvider::new(); libloading::Library::new(p);",
        ),
        (
            "brain",
            "crates/brain/src/usage.rs",
            "use brain_report::Event; report::send(); embed::runtime_loaded();",
        ),
    ] {
        assert_eq!(
            model_homes(&planted(krate, path, text)),
            Vec::<String>::new(),
            "{path}: {text}"
        );
    }
}

/// Crates that speak HTTP as a client.
const HTTP_CLIENTS: [&str; 9] = [
    "reqwest",
    "ureq",
    "hyper",
    "hyper-util",
    "isahc",
    "attohttpc",
    "minreq",
    "surf",
    "curl",
];

/// Only `brain` lists an HTTP client, and only the one its usage report is held to, by its name
/// or renamed, in its own manifest or the workspace's table. A client another dependency brings
/// along (self_update's, in `brain`) is not read here. `hyper` or `hyper-util` with its defaults
/// off and no client feature, asked for where it is listed, in the workspace's table or by a
/// feature of the crate's own, is a server only (`brain remote`'s), so it is not a client. Under
/// another name it is one: `hyper_clients` would not read what it reaches.
fn http_clients(workspace: &toml::Table, manifests: &[(String, toml::Table)]) -> Vec<String> {
    /// Whether the feature `asked` of hyper or hyper-util can turn a client on: `full` does, and
    /// `default` may come to.
    fn client(asked: &str) -> bool {
        asked.contains("client") || asked == "full" || asked == "default"
    }
    fn listed(
        workspace: &toml::Table,
        table: &toml::Table,
        own: &[&str],
        out: &mut Vec<(String, bool)>,
    ) {
        for (key, value) in table {
            let Some(inner) = value.as_table() else {
                continue;
            };
            if key.ends_with("dependencies") {
                // A dependency renamed is the crate its `package` names, where it is declared.
                out.extend(inner.iter().map(|(dep, spec)| {
                    let inherited = spec.get("workspace").and_then(toml::Value::as_bool);
                    let declared = match inherited {
                        Some(true) => workspace.get(dep).unwrap_or(spec),
                        _ => spec,
                    };
                    let package = declared.get("package").and_then(toml::Value::as_str);
                    let package = package.unwrap_or(dep);
                    let defaults =
                        |s: &toml::Value| s.get("default-features").and_then(toml::Value::as_bool);
                    let asked = [declared, spec].into_iter().flat_map(|s| {
                        let features = s.get("features").and_then(toml::Value::as_array);
                        features.into_iter().flatten().filter_map(|f| f.as_str())
                    });
                    let forwarded = own.iter().filter_map(|f| {
                        let (of, feature) = f.split_once('/')?;
                        (of.trim_end_matches('?') == dep).then_some(feature)
                    });
                    // Not renamed: the scan of the sources reads these two names alone.
                    let server_only = ["hyper", "hyper-util"].contains(&package)
                        && package == dep
                        && defaults(declared) == Some(false)
                        && defaults(spec) != Some(true)
                        && !asked.chain(forwarded).any(client);
                    (package.to_string(), server_only)
                }));
            } else {
                listed(workspace, inner, own, out);
            }
        }
    }
    let mut out = Vec::new();
    for (name, m) in manifests {
        let mut deps = Vec::new();
        let own = m.get("features").and_then(toml::Value::as_table);
        let own: Vec<&str> = (own.into_iter().flat_map(|t| t.values()))
            .filter_map(toml::Value::as_array)
            .flatten()
            .filter_map(toml::Value::as_str)
            .collect();
        listed(workspace, m, &own, &mut deps);
        for (dep, server_only) in deps {
            let listed = HTTP_CLIENTS.contains(&dep.as_str());
            if listed && (name != "brain" || !(dep == "reqwest" || server_only)) {
                out.push(format!("{name}: lists the HTTP client {dep}"));
            }
        }
    }
    out
}

#[test]
fn only_brain_lists_an_http_client() {
    assert_eq!(
        http_clients(&workspace_dependencies(), &repo_manifests()),
        Vec::<String>::new()
    );
    let workspace: toml::Table = "web = { package = \"reqwest\", version = \"0.13\" }"
        .parse()
        .unwrap();
    let planted = [
        manifest("brain-hours", "[dependencies]\nureq = \"3\""),
        manifest(
            "brain-index",
            "[dev-dependencies]\nreqwest.workspace = true",
        ),
        manifest(
            "brain-platform",
            "[target.'cfg(unix)'.dependencies]\nhyper = \"1\"",
        ),
        manifest("brain", "[dependencies]\nisahc = \"1\""),
        manifest(
            "brain-hours",
            "[dependencies]\nweb = { package = \"reqwest\", version = \"0.13\" }",
        ),
        manifest("brain-index", "[dependencies]\nweb.workspace = true"),
    ];
    assert_eq!(http_clients(&workspace, &planted).len(), 6);
    // Listed as brain lists them: a server, with the workspace's table giving the features.
    let workspace: toml::Table = "reqwest = \"0.13\"\nhyper = { version = \"1\", default-features = false, features = [\"server\"] }\nhyper-util = { version = \"0.1\", default-features = false, features = [\"tokio\"] }"
        .parse()
        .unwrap();
    let servers = "[dependencies]\nreqwest.workspace = true\nserde = \"1\"\nhyper.workspace = true\nhyper-util.workspace = true";
    let kept = [manifest("brain", servers)];
    assert_eq!(http_clients(&workspace, &kept), Vec::<String>::new());
    // No other crate lists even a server.
    let elsewhere = [manifest("brain-hours", servers)];
    assert_eq!(http_clients(&workspace, &elsewhere).len(), 3);
    for package in ["hyper", "hyper-util"] {
        // A default feature is whatever a later release puts in it.
        let by_default = format!(
            "[dependencies]\n{package} = {{ version = \"1\", default-features = false, features = [\"default\"] }}"
        );
        assert_eq!(
            http_clients(&workspace, &[manifest("brain", &by_default)]),
            [format!("brain: lists the HTTP client {package}")],
        );
        // Under another name its client side would pass the scan of the sources.
        let renamed = format!(
            "[dependencies]\nweb = {{ package = \"{package}\", version = \"1\", default-features = false, features = [\"server\"] }}"
        );
        assert_eq!(
            http_clients(&workspace, &[manifest("brain", &renamed)]),
            [format!("brain: lists the HTTP client {package}")],
            "{renamed}"
        );
        for asked in [
            "{ version = \"1\", features = [\"server\"] }",
            "{ version = \"1\", default-features = false, features = [\"server\", \"client\"] }",
            "{ version = \"1\", default-features = false, features = [\"client-legacy\"] }",
            "{ version = \"1\", default-features = false, features = [\"full\"] }",
            "{ workspace = true, features = [\"client-proxy\"] }",
            "{ workspace = true, default-features = true }",
            "{ workspace = true }\n[features]\nout = [\"DEP?/client\"]",
        ] {
            let text = format!("[dependencies]\n{package} = {asked}").replace("DEP", package);
            assert_eq!(
                http_clients(&workspace, &[manifest("brain", &text)]),
                [format!("brain: lists the HTTP client {package}")],
                "{text}"
            );
        }
    }
}

/// `text` with each comment, line or block (nested too), as one space. What a string or a
/// character literal holds is kept, so a `//` in an address cuts nothing.
fn without_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let in_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut i = 0;
    while let Some(c) = at(i) {
        let from = i;
        match c {
            '/' if at(i + 1) == Some('/') => {
                while at(i).is_some_and(|c| c != '\n') {
                    i += 1;
                }
                out.push(' ');
                continue;
            }
            '/' if at(i + 1) == Some('*') => {
                let mut depth = 1;
                i += 2;
                while depth > 0 && at(i).is_some() {
                    match (at(i), at(i + 1)) {
                        (Some('/'), Some('*')) => (depth, i) = (depth + 1, i + 2),
                        (Some('*'), Some('/')) => (depth, i) = (depth - 1, i + 2),
                        _ => i += 1,
                    }
                }
                out.push(' ');
                continue;
            }
            // A raw string, `br` and `cr` among them: it ends at a quote and as many `#`.
            'r' if i == 0 || !in_name(chars[i - 1]) || "bc".contains(chars[i - 1]) => {
                let hashes = (i + 1..).take_while(|&j| at(j) == Some('#')).count();
                i += 1;
                if at(i + hashes) == Some('"') {
                    i += hashes + 1;
                    while at(i).is_some()
                        && !(at(i) == Some('"') && (1..=hashes).all(|n| at(i + n) == Some('#')))
                    {
                        i += 1;
                    }
                    i += hashes + 1;
                }
            }
            '"' => {
                i += 1;
                while at(i).is_some_and(|c| c != '"') {
                    i += if at(i) == Some('\\') { 2 } else { 1 };
                }
                i += 1;
            }
            // A character, not a lifetime: escaped, or one long.
            '\'' if at(i + 1) == Some('\\') => {
                i += 3;
                while at(i).is_some_and(|c| c != '\'') {
                    i += 1;
                }
                i += 1;
            }
            '\'' if at(i + 2) == Some('\'') => i += 3,
            _ => i += 1,
        }
        out.extend(&chars[from..i.min(chars.len())]);
    }
    out
}

/// No source reaches the client side of hyper or hyper-util. The manifests alone cannot say so:
/// `reqwest` turns the client features on for the whole build. A glob or another name for either
/// crate would hide the reach, so those are refused too.
fn hyper_clients(sources: &[Source]) -> Vec<String> {
    let reaches = |text: &str, krate: &str| {
        let grouped = text.match_indices(&format!("{krate}::{{")).any(|(at, _)| {
            // `foo_hyper::{` is another crate's.
            if text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                return false;
            }
            let group = text[at..].split(';').next().unwrap_or_default();
            ["client", "self as", "*"].iter().any(|n| names(group, n))
        });
        grouped
            || ["::client", "::*", " as "]
                .iter()
                .any(|n| names(text, &format!("{krate}{n}")))
    };
    sources
        .iter()
        .filter(|s| {
            // However it is spaced or broken into lines, comments aside.
            let code = without_comments(&s.text);
            let mut text = code.split_whitespace().collect::<Vec<_>>().join(" ");
            for (spaced, tight) in [(" ::", "::"), (":: ", "::")] {
                text = text.replace(spaced, tight);
            }
            // A raw identifier names the same module.
            text = text.replace("r#", "");
            reaches(&text, "hyper") || reaches(&text, "hyper_util")
        })
        .map(|s| format!("{}: reaches a hyper client", s.path))
        .collect()
}

#[test]
fn no_source_reaches_a_hyper_client() {
    assert_eq!(hyper_clients(&repo_sources()), Vec::<String>::new());
    let planted = |text| [src("brain", "crates/brain/src/a.rs", text)];
    for reaching in [
        "let c = hyper::client::conn::http1::handshake(io).await?;",
        "use hyper_util::client::legacy::Client;",
        "use hyper_util::r#client::legacy::Client;",
        "use r#hyper::{client};",
        "use ::hyper ::\n    client::conn;",
        "use hyper::{\n    Method,\n    client::conn::http1,\n};",
        "use hyper_util::{rt::{TokioIo, TokioTimer}, client::legacy::Client};",
        "use hyper::*;",
        "use hyper as web;",
        "use hyper_util::{self as util, rt::TokioIo};",
        "use hyper::{\n    // The server's; and\n    client::conn::http1,\n};",
        "use hyper::{\n    Method, // the server's; only\n    client::conn::http1,\n};",
        "use hyper::{Method, /* a; /* nested; */ b; */ client::conn::http1};",
        "use hyper::/* between */client::conn;",
        "let u = \"http://a.example\"; use hyper::client::conn;",
        "let q = '\"'; let l: &'a str = r#\"/*\"#; use hyper::client::conn;",
    ] {
        assert_eq!(hyper_clients(&planted(reaching)).len(), 1, "{reaching}");
    }
    let fine = "use hyper::{Method, body::Bytes};\nuse hyper_util::rt::{TokioIo, TokioTimer};\nhyper::server::conn::http1::Builder::new();\nlet client = other::client::new();\nuse foo_hyper::{client};";
    assert_eq!(hyper_clients(&planted(fine)), Vec::<String>::new());
    let said =
        "/// Built on hyper as a server only.\n    //! Never hyper::client.\n// Nor hyper_util::*.";
    assert_eq!(hyper_clients(&planted(said)), Vec::<String>::new());
    for said in [
        "let a = 1; // Never hyper::client.",
        "use hyper::{\n    Method, // not client\n    body::Bytes,\n};",
        "/* hyper::*\n   hyper as web */ let b = 2;",
        "use hyper::{Method /* no client, /* nor */ self as */};",
        "let q = '\"'; // hyper::client",
        "let e = \"\\\"\"; /* hyper::client */",
    ] {
        assert_eq!(
            hyper_clients(&planted(said)),
            Vec::<String>::new(),
            "{said}"
        );
    }
}

#[test]
fn no_model_endpoint_in_sources() {
    assert_eq!(model_doors(&repo_sources()), Vec::<String>::new());
    let planted = [
        src(
            "brain",
            "crates/brain/src/a.rs",
            "\"https://api.anthropic.com\"",
        ),
        src(
            "brain",
            "crates/brain/src/b.rs",
            "url.push_str(\"/v1/messages\")",
        ),
        src(
            "brain",
            "crates/brain/src/c.rs",
            "Command::new(\"claude\").args([\"-p\", q])",
        ),
        src(
            "brain",
            "crates/brain/src/d.rs",
            "Command::new(\"claude\").arg(\"--print\")",
        ),
        src(
            "brain-hours",
            "crates/brain-hours/src/e.rs",
            "reqwest::blocking::Client::new()",
        ),
        // The program's name held apart from the call that runs it.
        src(
            "brain",
            "crates/brain/src/f.rs",
            "const CLAUDE: &str = \"claude\";\nCommand::new(CLAUDE).arg(flag(\"-p\"))",
        ),
        // By the path it is installed at, as the daemon must, and through npx.
        src(
            "brain",
            "crates/brain/src/g.rs",
            "Command::new(home.join(\".local/bin/claude\")).args([\"-p\", q])",
        ),
        src(
            "brain",
            "crates/brain/src/h.rs",
            "Command::new(\"npx\").args([\"@anthropic-ai/claude-code\", \"--print\", q])",
        ),
    ];
    assert_eq!(model_doors(&planted).len(), 8);
    let kept = [
        src(
            "brain",
            "crates/brain/src/connect.rs",
            "Command::new(\"claude\").args([\"mcp\", \"add\"])",
        ),
        src("brain", USAGE_RS, "reqwest::blocking::Client::builder()"),
    ];
    assert_eq!(model_doors(&kept), Vec::<String>::new());
}

/// The version `RELEASED` was taken at, which must be the workspace's: the pull request that sets
/// a new version adds every step the release ships.
const RELEASED_IN: &str = "0.9.0";

/// The steps of each namespace as brain `RELEASED_IN` ships them. A file from before names is
/// given the first of these by its count, and a named file holds them, so each stays among the
/// first steps of its namespace, in this order, under this id. A namespace no release has shipped
/// yet has no steps here, so it is still declared once.
const RELEASED: &[(&str, &[&str])] = &[
    ("index", &["0001_index", "0002_drop_unscoped_view"]),
    ("store", &["0001_store", "0002_shown", "0003_people"]),
    ("sessions", &[]),
    ("activity", &[]),
    ("hours", &[]),
    ("money", &[]),
    ("work", &[]),
    ("sessions_cache", &[]),
    ("verdicts", &[]),
];

/// The steps of the files an earlier brain kept apart, which `LEGACY_*` constants keep to bring such a
/// file up to date before it is folded: exactly these, never more.
const LEGACY_RELEASED: &[(&str, &[&str])] = &[
    (
        "activity",
        &[
            "0001_activity",
            "0002_sends",
            "0003_misses",
            "0004_one_gap_a_question",
            "0005_slips",
        ],
    ),
    ("sessions", &["0001_sessions", "0002_typed"]),
    ("hours", &["0001_hours"]),
    ("verdicts", &["0001_verdicts"]),
    (
        "work",
        &[
            "0001_meta",
            "0002_batches",
            "0003_work",
            "0004_wakes",
            "0005_late",
            "0006_waits",
        ],
    ),
];

/// A `Migrations { namespace: "..", steps }` written out in a source.
struct Declared {
    /// Held by a `LEGACY_` constant: the steps of a file brain kept apart before.
    legacy: bool,
    namespace: String,
    /// `(id, file the step includes)`.
    steps: Vec<(String, String)>,
}

/// Every `Migrations { namespace: "..", steps }` written out in `text`.
fn declared_migrations(text: &str) -> Vec<Declared> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("Migrations {") {
        let legacy = rest[..at]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.contains("const LEGACY_"));
        rest = &rest[at + "Migrations {".len()..];
        let Some(named) = rest.trim_start().strip_prefix("namespace: \"") else {
            continue;
        };
        let namespace = named[..named.find('"').unwrap()].to_string();
        let block = &named[..named.find("};").unwrap_or(named.len())];
        let pieces: Vec<&str> = block.split("include_str!(\"").collect();
        let steps = pieces
            .windows(2)
            .map(|w| {
                let before = w[0].trim_end().trim_end_matches(',');
                let id = before[..before.len() - 1].rsplit('"').next().unwrap();
                (id.to_string(), w[1][..w[1].find('"').unwrap()].to_string())
            })
            .collect();
        out.push(Declared {
            legacy,
            namespace,
            steps,
        });
    }
    out
}

/// A step whose id is not its file's name or is listed twice, and a namespace whose released
/// steps are no longer its first (a legacy one's, no longer all of it), or that is declared
/// other than once.
fn released_migrations(sources: &[Source]) -> Vec<String> {
    let mut bad = Vec::new();
    let mut found: Vec<(bool, String, Vec<String>)> = Vec::new();
    for s in sources {
        for Declared {
            legacy,
            namespace,
            steps,
        } in declared_migrations(&s.text)
        {
            for (n, (id, file)) in steps.iter().enumerate() {
                let stem = file.rsplit('/').next().unwrap().trim_end_matches(".sql");
                if stem != id {
                    bad.push(format!("{}: step {id} includes {file}", s.path));
                }
                if steps[..n].iter().any(|(earlier, _)| earlier == id) {
                    bad.push(format!("{}: step {id} is listed twice", s.path));
                }
            }
            found.push((
                legacy,
                namespace,
                steps.into_iter().map(|(id, _)| id).collect(),
            ));
        }
    }
    let pins = RELEASED.iter().map(|pin| (false, pin));
    let pins = pins.chain(LEGACY_RELEASED.iter().map(|pin| (true, pin)));
    for (legacy, (namespace, released)) in pins {
        let label = if legacy {
            format!("legacy {namespace}")
        } else {
            namespace.to_string()
        };
        let ids: Vec<&Vec<String>> = found
            .iter()
            .filter(|(l, n, _)| *l == legacy && n == namespace)
            .map(|(_, _, ids)| ids)
            .collect();
        match ids[..] {
            [ids]
                if ids.len() >= released.len()
                    && ids[..released.len()] == **released
                    && (!legacy || ids.len() == released.len()) => {}
            [ids] => bad.push(format!("{label}: {ids:?} does not keep {released:?}")),
            _ => bad.push(format!("{label}: declared {} times", ids.len())),
        }
    }
    bad
}

#[test]
fn released_migrations_keep_their_names_and_places() {
    assert_eq!(released_migrations(&repo_sources()), Vec::<String>::new());
}

#[test]
fn released_migrations_are_this_versions() {
    let text = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    let manifest: toml::Table = text.parse().unwrap();
    assert_eq!(
        manifest["workspace"]["package"]["version"].as_str(),
        Some(RELEASED_IN),
        "a new version sets RELEASED_IN and adds every step it ships to RELEASED"
    );
}

/// Each migration file that is not the include of exactly one declared step, each declaration
/// whose step ids do not ascend or whose steps span directories, and each directory holding
/// steps of more than one namespace: any of these, and the files of a directory in name order
/// would not be the steps a database runs. `files` are paths from the repo root with `/`.
fn undeclared_migrations(sources: &[Source], files: &[String]) -> Vec<String> {
    let mut bad = Vec::new();
    let mut included: Vec<String> = Vec::new();
    let mut homes: Vec<(String, String)> = Vec::new();
    for s in sources {
        for Declared {
            legacy,
            namespace,
            steps,
        } in declared_migrations(&s.text)
        {
            if steps.windows(2).any(|w| w[0].0 >= w[1].0) {
                bad.push(format!("{}: {namespace} steps do not ascend", s.path));
            }
            let home = if legacy {
                format!("legacy {namespace} ({})", s.path)
            } else {
                format!("{namespace} ({})", s.path)
            };
            let mut dirs: Vec<String> = Vec::new();
            for (_, file) in steps {
                let mut path: Vec<&str> = s.path.split('/').collect();
                path.pop();
                for part in file.split('/') {
                    match part {
                        "." => {}
                        ".." => drop(path.pop()),
                        part => path.push(part),
                    }
                }
                let file = path.join("/");
                let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
                included.push(file);
            }
            if dirs.len() > 1 {
                bad.push(format!("{}: {namespace} steps span directories", s.path));
            }
            for dir in dirs {
                homes.push((dir, home.clone()));
            }
        }
    }
    for file in files {
        let n = included.iter().filter(|i| *i == file).count();
        if n != 1 {
            bad.push(format!("{file} is the step of {n} declarations"));
        }
    }
    homes.sort();
    for shared in homes.chunk_by(|a, b| a.0 == b.0).filter(|c| c.len() > 1) {
        let names: Vec<&str> = shared.iter().map(|(_, n)| n.as_str()).collect();
        bad.push(format!(
            "{} holds steps of {}",
            shared[0].0,
            names.join(", ")
        ));
    }
    bad
}

/// The directories, from the repo root with a closing `/`, whose migrations wrangler applies to
/// a Worker's D1 databases, as the crate `name`'s `wrangler.toml` names them.
fn d1_migrations(name: &str, wrangler: &str) -> Vec<String> {
    let wrangler: toml::Table = wrangler.parse().unwrap();
    let dbs = wrangler.get("d1_databases").and_then(|d| d.as_array());
    dbs.into_iter()
        .flatten()
        .map(|db| {
            // wrangler's own default when a database names no directory.
            let dir = db.get("migrations_dir").and_then(|d| d.as_str());
            let dir = dir.unwrap_or("migrations");
            let dir = dir.trim_start_matches("./").trim_end_matches('/');
            format!("crates/{name}/{dir}/")
        })
        .collect()
}

fn migration_files(dir: &Path, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            migration_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "sql") {
            let rel = p.strip_prefix(root()).unwrap();
            let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            out.push(rel.join("/"));
        }
    }
}

#[test]
fn every_migration_file_is_a_declared_step() {
    let mut files = Vec::new();
    let mut d1 = Vec::new();
    for (name, dir) in crate_dirs() {
        if dir.join("migrations").is_dir() {
            migration_files(&dir.join("migrations"), &mut files);
        }
        // A Worker's D1 migrations are applied by wrangler, not declared as steps.
        let Ok(text) = fs::read_to_string(dir.join("wrangler.toml")) else {
            continue;
        };
        d1.extend(d1_migrations(&name, &text));
    }
    assert_eq!(
        d1,
        ["crates/brain-usage/migrations/"],
        "a Worker's D1 migrations moved; this list is all the rule leaves out"
    );
    assert_eq!(
        d1_migrations(
            "w",
            "[[d1_databases]]\nmigrations_dir = \"./d1/\"\n[[d1_databases]]\nbinding = \"B\""
        ),
        ["crates/w/d1/", "crates/w/migrations/"]
    );
    assert_eq!(d1_migrations("w", "name = \"w\""), Vec::<String>::new());
    files.retain(|f| !d1.iter().any(|d| f.starts_with(d)));
    assert!(!files.is_empty(), "no migration files found");
    let sources = repo_sources();
    assert_eq!(
        undeclared_migrations(&sources, &files),
        Vec::<String>::new()
    );

    let stray = "crates/brain-hours/migrations/brain_hours/0002_stray.sql".to_string();
    let mut planted = files.clone();
    planted.push(stray.clone());
    assert_eq!(
        undeclared_migrations(&sources, &planted),
        [format!("{stray} is the step of 0 declarations")]
    );

    let declared = |path: &str, steps: &str| {
        src(
            "brain-x",
            path,
            &format!(
                "const M: &db::Migrations = &db::Migrations {{ namespace: \"x\", steps: &[{steps}] }};"
            ),
        )
    };
    let dotted = declared(
        "crates/brain-x/src/a.rs",
        "(\"0001_a\", include_str!(\"./../migrations/x/0001_a.sql\"))",
    );
    assert_eq!(
        undeclared_migrations(
            &[dotted],
            &["crates/brain-x/migrations/x/0001_a.sql".into()]
        ),
        Vec::<String>::new()
    );

    let mut more = repo_sources();
    more.push(declared(
        "crates/brain-hours/src/twice.rs",
        "(\"0001_hours_truth\", include_str!(\"../migrations/brain_hours/0001_hours_truth.sql\"))",
    ));
    more.push(declared(
        "crates/brain-x/src/backwards.rs",
        "(\"0002_b\", include_str!(\"../migrations/back/0002_b.sql\")), \
         (\"0001_a\", include_str!(\"../migrations/back/0001_a.sql\"))",
    ));
    more.push(declared(
        "crates/brain-x/src/split.rs",
        "(\"0001_a\", include_str!(\"../migrations/one/0001_a.sql\")), \
         (\"0002_b\", include_str!(\"../migrations/two/0002_b.sql\"))",
    ));
    more.push(declared(
        "crates/brain-x/src/again.rs",
        "(\"0003_c\", include_str!(\"../migrations/one/0003_c.sql\"))",
    ));
    more.push(src(
        "brain-hours",
        "crates/brain-hours/src/old.rs",
        "pub const LEGACY_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations { namespace: \"hours\", \
         steps: &[(\"0000_old\", include_str!(\"../migrations/brain_hours/0000_old.sql\"))] };",
    ));
    assert_eq!(
        undeclared_migrations(&more, &files),
        [
            "crates/brain-x/src/backwards.rs: x steps do not ascend",
            "crates/brain-x/src/split.rs: x steps span directories",
            "crates/brain-hours/migrations/brain_hours/0001_hours_truth.sql is the step of 2 \
             declarations",
            "crates/brain-hours/migrations/brain_hours holds steps of hours \
             (crates/brain-hours/src/store.rs), legacy hours (crates/brain-hours/src/old.rs), \
             x (crates/brain-hours/src/twice.rs)",
            "crates/brain-x/migrations/one holds steps of x (crates/brain-x/src/again.rs), \
             x (crates/brain-x/src/split.rs)",
        ]
    );
}

/// Every declared step `RELEASED`, or `LEGACY_RELEASED` for a `LEGACY_` constant, does not
/// hold: at a tag, a step that ships unpinned.
fn unreleased_steps(sources: &[Source]) -> Vec<String> {
    let mut bad = Vec::new();
    for s in sources {
        for Declared {
            legacy,
            namespace,
            steps,
        } in declared_migrations(&s.text)
        {
            let (list, pins) = if legacy {
                ("LEGACY_RELEASED", LEGACY_RELEASED)
            } else {
                ("RELEASED", RELEASED)
            };
            let released = pins
                .iter()
                .find(|(n, _)| *n == namespace)
                .map_or(&[][..], |(_, ids)| *ids);
            for (id, _) in steps {
                if !released.contains(&id.as_str()) {
                    bad.push(format!("{namespace}: {id} ships and is not in {list}"));
                }
            }
        }
    }
    bad
}

/// Run by the release workflow on its tag, where every step ships; between releases a merged
/// step waits for the next version's `RELEASED`. `the_release_checks_every_shipped_step` keeps
/// the workflow running it by this name.
#[test]
#[ignore = "run by the release workflow on its tag"]
fn every_shipped_step_is_released() {
    assert_eq!(unreleased_steps(&repo_sources()), Vec::<String>::new());
}

#[test]
fn the_shipped_scan_catches_a_step_not_released() {
    let text = "const LEGACY_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {\n \
                namespace: \"hours\", steps: &[\
                (\"0001_hours\", include_str!(\"../migrations/0001_hours.sql\")), \
                (\"0002_more\", include_str!(\"../migrations/0002_more.sql\"))] };\n\
                Migrations {\n namespace: \"hours\", steps: &[\
                (\"0001_hours_truth\", include_str!(\"../migrations/0001_hours_truth.sql\"))] };\n\
                Migrations {\n namespace: \"new\", steps: &[\
                (\"0001_new\", include_str!(\"../migrations/0001_new.sql\"))] };";
    let found = unreleased_steps(&[src("a", "crates/a/src/a.rs", text)]);
    assert_eq!(
        found,
        [
            "hours: 0002_more ships and is not in LEGACY_RELEASED",
            "hours: 0001_hours_truth ships and is not in RELEASED",
            "new: 0001_new ships and is not in RELEASED"
        ]
    );
}

#[test]
fn the_migration_scan_catches_a_renamed_moved_or_mismatched_step() {
    let hours = |legacy: &str, active: &str| {
        let text = format!(
            "pub const LEGACY_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {{\n    \
             namespace: \"hours\",\n    steps: &[{legacy}],\n}};\n\n\
             pub const BRAIN_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {{\n    \
             namespace: \"hours\",\n    steps: &[{active}],\n}};"
        );
        let mut all: Vec<Source> = repo_sources()
            .into_iter()
            .filter(|s| !s.text.contains("namespace: \"hours\""))
            .collect();
        all.push(src("brain-hours", "crates/brain-hours/src/store.rs", &text));
        released_migrations(&all)
    };
    let released = "(\n \"0001_hours\",\n include_str!(\"../migrations/0001_hours.sql\"),\n )";
    let truth =
        "(\"0001_hours_truth\", include_str!(\"../migrations/brain_hours/0001_hours_truth.sql\"))";
    let grown = format!(
        "{truth}, (\"0002_more\", include_str!(\"../migrations/brain_hours/0002_more.sql\"))"
    );
    assert_eq!(hours(released, &grown), Vec::<String>::new());
    assert_eq!(hours(released, truth), Vec::<String>::new());
    let kept = |steps: &str| format!("legacy hours: {steps} does not keep [\"0001_hours\"]");
    for (wrong, errors) in [
        (
            "(\"0001_clients\", include_str!(\"../migrations/0001_clients.sql\"))",
            vec![kept("[\"0001_clients\"]")],
        ),
        (
            "(\"0001_hours\", include_str!(\"../migrations/0001_other.sql\"))",
            vec![
                "crates/brain-hours/src/store.rs: step 0001_hours includes ../migrations/0001_other.sql"
                    .to_string(),
            ],
        ),
        (
            "(\"0000_first\", include_str!(\"../migrations/0000_first.sql\")), \
             (\"0001_hours\", include_str!(\"../migrations/0001_hours.sql\"))",
            vec![kept("[\"0000_first\", \"0001_hours\"]")],
        ),
        (
            "(\"0001_hours\", include_str!(\"../migrations/0001_hours.sql\")), \
             (\"0001_hours\", include_str!(\"../migrations/0001_hours.sql\"))",
            vec![
                "crates/brain-hours/src/store.rs: step 0001_hours is listed twice".to_string(),
                kept("[\"0001_hours\", \"0001_hours\"]"),
            ],
        ),
        (
            "(\"0001_hours\", include_str!(\"../migrations/0001_hours.sql\")), \
             (\"0002_more\", include_str!(\"../migrations/0002_more.sql\"))",
            vec![kept("[\"0001_hours\", \"0002_more\"]")],
        ),
    ] {
        assert_eq!(hours(wrong, truth), errors, "{wrong}");
    }
    let moved =
        "(\"0001_hours_truth\", include_str!(\"../migrations/brain_hours/0001_other.sql\"))";
    assert_eq!(hours(released, moved).len(), 1);

    // A frozen copy and the namespace it became are declared side by side, and each is held to
    // its own release.
    let mut all = repo_sources();
    assert_eq!(released_migrations(&all), Vec::<String>::new());
    let sessions = all
        .iter_mut()
        .find(|s| s.path == "crates/brain-index/src/sessions.rs")
        .unwrap();
    sessions.text = sessions.text.replace("0002_typed", "0002_kind");
    assert_eq!(
        released_migrations(&all),
        [
            "legacy sessions: [\"0001_sessions\", \"0002_kind\"] does not keep [\"0001_sessions\", \"0002_typed\"]"
        ]
    );
    // Only its name sets a frozen copy apart: under another, its namespace is declared twice and
    // the frozen one not at all.
    for (path, name, namespace) in [
        ("crates/brain-index/src/activity.rs", "ACTIVITY", "activity"),
        ("crates/brain-index/src/sessions.rs", "SESSIONS", "sessions"),
        ("crates/brain-hours/src/store.rs", "HOURS", "hours"),
        ("crates/brain-reflex/src/store.rs", "VERDICTS", "verdicts"),
        ("crates/brain-work/src/store.rs", "WORK", "work"),
    ] {
        let mut all = repo_sources();
        let file = all.iter_mut().find(|s| s.path == path).unwrap();
        file.text = file
            .text
            .replace(&format!("const LEGACY_{name}_"), &format!("const {name}_"));
        assert_eq!(
            released_migrations(&all),
            [
                format!("{namespace}: declared 2 times"),
                format!("legacy {namespace}: declared 0 times")
            ]
        );
    }
    let twice = [
        src(
            "a",
            "crates/a/src/a.rs",
            "Migrations {\n namespace: \"sessions_cache\", steps: &[] };",
        ),
        src(
            "b",
            "crates/b/src/b.rs",
            "Migrations {\n namespace: \"sessions_cache\", steps: &[] };",
        ),
    ];
    assert!(
        released_migrations(&twice)
            .iter()
            .any(|f| f == "sessions_cache: declared 2 times")
    );
}

/// How a listener is opened: `bind` on a standard socket type, written out whole.
const BINDS: &[&str] = &["TcpListener::bind", "UdpSocket::bind"];

/// Ways to open a socket that the bind scan could not follow, refused in production code: an
/// import of a socket type under another name, a socket built in pieces, and the crates that do
/// it by hand. A type alias of one is refused beside them.
const OTHER_SOCKETS: &[&str] = &[
    "TcpListener as",
    "UdpSocket as",
    "TcpSocket",
    "socket2::",
    "rustix::net::bind",
    "AddressFamily::INET",
];

/// Every listener binds loopback by name, so no view brain serves is reachable from another
/// computer: the text right after `bind(` must be `(Ipv4Addr::LOCALHOST,`, that inside
/// `SocketAddr::from(`, or `"127.0.0.1:`.
/// Returns each bind or socket that is not, and how many binds were read.
fn listeners_off_loopback(sources: &[Source]) -> (Vec<String>, usize) {
    let mut off = Vec::new();
    let mut seen = 0;
    for s in sources {
        let first_line = |at: usize| s.text[at..].lines().next().unwrap_or_default().to_string();
        for bind in BINDS {
            for (at, _) in s.text.match_indices(bind) {
                seen += 1;
                let after: String = s.text[at + bind.len()..]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .take(48)
                    .collect();
                let to_loopback = [
                    "((Ipv4Addr::LOCALHOST,",
                    "(SocketAddr::from((Ipv4Addr::LOCALHOST,",
                    "(\"127.0.0.1:",
                ]
                .iter()
                .any(|good| after.starts_with(good));
                if !to_loopback {
                    off.push(format!("{}: {}", s.path, first_line(at)));
                }
            }
        }
        for other in OTHER_SOCKETS {
            for (at, _) in s.text.match_indices(other) {
                off.push(format!("{}: {}", s.path, first_line(at)));
            }
        }
        for (at, _) in s.text.match_indices("type ") {
            let named = s.text[at..].split(';').next().unwrap_or_default();
            let named = named.split_once('=').map_or("", |(_, to)| to.trim());
            if named.ends_with("TcpListener") || named.ends_with("UdpSocket") {
                off.push(format!("{}: {}", s.path, first_line(at)));
            }
        }
    }
    (off, seen)
}

#[test]
fn no_listener_binds_anything_but_loopback() {
    let (off, seen) = listeners_off_loopback(&repo_sources());
    assert_eq!(off, Vec::<String>::new());
    assert!(
        seen > 0,
        "no listener was read, so the scan reads the wrong files"
    );
}

#[test]
fn the_listener_scan_catches_a_bind_off_loopback() {
    let path = "crates/brain/src/a.rs";
    for planted in [
        "TcpListener::bind(\"0.0.0.0:0\")",
        "TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))",
        "TcpListener::bind((Ipv6Addr::UNSPECIFIED, 0))",
        "TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))",
        "TcpListener::bind(SocketAddr::from(address))",
        "TcpListener::bind(address)",
        "UdpSocket::bind(\"[::]:0\")",
        // The address a later statement names is not this call's.
        "fn a(x: &str) -> io::Result<TcpListener> { TcpListener::bind(x) }\nlet l = (Ipv4Addr::LOCALHOST, 0);",
        "TcpListener::bind(if open { \"0.0.0.0:0\" } else { \"127.0.0.1:0\" })",
        "addresses.map(TcpListener::bind)",
        "use std::net::TcpListener as L;",
        "use std::net::UdpSocket as U;",
        "type L = std::net::TcpListener;",
        "pub type U =\n    UdpSocket;",
        "let s = tokio::net::TcpSocket::new_v4()?;",
        "let s = socket2::Socket::new(d, t, None)?;",
        "rustix::net::bind(&fd, &address)?;",
        "let fd = socket(AddressFamily::INET, SocketType::STREAM, None)?;",
        "let fd = socket(AddressFamily::INET6, SocketType::STREAM, None)?;",
    ] {
        let (off, _) = listeners_off_loopback(&[src("brain", path, planted)]);
        assert_eq!(off.len(), 1, "{planted} passed the listener scan: {off:?}");
    }
    let fine = [src(
        "brain-platform",
        "crates/brain-platform/src/web.rs",
        "use std::net::TcpListener;\ntype Read = Box<dyn Fn()>;\n\
         TcpListener::bind((Ipv4Addr::LOCALHOST, 0)); TcpListener::bind( \"127.0.0.1:0\" );\n\
         TcpListener::bind(SocketAddr::from((\n    Ipv4Addr::LOCALHOST,\n    port,\n)));\n\
         let fd = socket(AddressFamily::UNIX, SocketType::STREAM, None)?;",
    )];
    assert_eq!(listeners_off_loopback(&fine), (Vec::new(), 3));
}

/// Variables that replace what brain runs or how it waits, for tests. An installed brain never
/// reads them: each is read through `brain_platform::debug::var` alone.
const DEBUG_ONLY: &[&str] = &[
    "BRAIN_BROWSER",
    "BRAIN_OPEN_WAIT_MS",
    "BRAIN_TEST_NO_LISTEN",
];
const DEBUG_RS: &str = "crates/brain-platform/src/debug.rs";

/// Each `DEBUG_ONLY` name in production code stands only as the argument of `debug::var`, and
/// that function's body holds the `cfg!`. Returns each name that stands anywhere else, and how
/// many files name one. A scan that did not read `DEBUG_RS` fails, as it held nothing of `var`.
fn bare_debug_reads(sources: &[Source]) -> (Vec<String>, usize) {
    let mut bare = Vec::new();
    let mut files = 0;
    if !sources.iter().any(|s| s.path == DEBUG_RS) {
        bare.push(format!("{DEBUG_RS} was not among the files read"));
    }
    for s in sources {
        if s.path == DEBUG_RS {
            let body = s.text.split("pub fn var(").nth(1).unwrap_or_default();
            let body = body.split("\n}\n").next().unwrap_or_default();
            if !body.contains("if cfg!(debug_assertions) {") {
                bare.push(format!("{DEBUG_RS}: var does not hold the cfg!"));
            }
        }
        let mut named = false;
        for name in DEBUG_ONLY {
            for (at, _) in s.text.match_indices(&format!("\"{name}\"")) {
                named = true;
                if !s.text[..at].ends_with("debug::var(") {
                    bare.push(format!("{}: {name} read outside debug::var", s.path));
                }
            }
        }
        files += usize::from(named);
    }
    (bare, files)
}

#[test]
fn brain_browser_is_read_in_debug_builds_only() {
    let (bare, files) = bare_debug_reads(&repo_sources());
    assert_eq!(bare, Vec::<String>::new());
    assert!(
        files > 0,
        "no file names BRAIN_BROWSER, so the scan reads the wrong files"
    );
}

#[test]
fn the_debug_scan_catches_a_bare_read() {
    let path = "crates/brain/src/a.rs";
    let guarded = src(
        "brain-platform",
        DEBUG_RS,
        "pub fn var(name: &str) -> Option<OsString> {\n    if cfg!(debug_assertions) {\n        \
         std::env::var_os(name)\n    } else {\n        None\n    }\n}\n",
    );
    for planted in [
        "let b = std::env::var_os(\"BRAIN_BROWSER\");",
        "let w = std::env::var(\"BRAIN_OPEN_WAIT_MS\").ok();",
        "if std::env::var_os(\"BRAIN_TEST_NO_LISTEN\").is_some() {}",
        "const NAME: &str = \"BRAIN_BROWSER\";",
        // The review's four: each holds the cfg! text beside a read that runs in a release build.
        "if !cfg!(debug_assertions) {\n    std::env::var_os(\"BRAIN_BROWSER\")",
        "let on = cfg!(debug_assertions);\nlet b = std::env::var_os(\"BRAIN_BROWSER\");",
        "cfg!(debug_assertions) || std::env::var_os(\"BRAIN_BROWSER\").is_some()",
        "std::env::var_os(\"BRAIN_BROWSER\") // cfg!(debug_assertions)",
    ] {
        let (bare, files) = bare_debug_reads(&[src("brain", path, planted), guarded.clone()]);
        assert_eq!(
            (bare.len(), files),
            (1, 1),
            "{planted} passed the debug scan"
        );
    }
    let fine = [
        src(
            "brain",
            path,
            "let b = brain_platform::debug::var(\"BRAIN_BROWSER\");",
        ),
        guarded,
    ];
    assert_eq!(bare_debug_reads(&fine), (Vec::new(), 1));
    // A scan that did not read the function holds nothing of it.
    let unread = [src(
        "brain",
        path,
        "let b = brain_platform::debug::var(\"BRAIN_BROWSER\");",
    )];
    assert_eq!(bare_debug_reads(&unread).0.len(), 1);
    // The function itself, without its cfg!, is caught.
    let unguarded = [src(
        "brain-platform",
        DEBUG_RS,
        "pub fn var(name: &str) -> Option<OsString> {\n    std::env::var_os(name)\n}\n",
    )];
    assert_eq!(bare_debug_reads(&unguarded).0.len(), 1);
}

/// A view's pages, scripts and styles: every file under `crates/brain/web/`, walked as the dash
/// scan in `rules.rs` walks it.
fn view_files() -> Vec<Source> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let root = root();
    let mut paths = Vec::new();
    walk(&root.join("crates/brain/web"), &mut paths);
    paths.sort();
    paths
        .iter()
        .map(|p| {
            let rel: Vec<_> = p
                .strip_prefix(&root)
                .unwrap()
                .iter()
                .map(|c| c.to_string_lossy())
                .collect();
            src("brain", &rel.join("/"), &fs::read_to_string(p).unwrap())
        })
        .collect()
}

/// Each way a page turns text into markup. A view sets `textContent` alone.
const MARKUP_WRITES: &[&str] = &[
    "innerHTML",
    "outerHTML",
    "insertAdjacentHTML",
    "document.write",
    "createContextualFragment",
    "DOMParser",
    "srcdoc",
    "setHTML",
    "parseHTMLUnsafe",
];

fn markup_writes(views: &[Source]) -> Vec<String> {
    let mut found = Vec::new();
    for s in views {
        // Without case on both sides: HTML reads `SRCDOC` as `srcdoc`.
        let text = s.text.to_ascii_lowercase();
        for write in MARKUP_WRITES {
            if text.contains(&write.to_ascii_lowercase()) {
                found.push(format!("{}: {write}", s.path));
            }
        }
    }
    found
}

/// Each way a page names something off the computer: a scheme, or `//` with none.
const OFF_COMPUTER: &[&str] = &[
    "http:", "https:", "ws:", "wss:", "ftp:", "\"//", "'//", "(//", "=//", "`//",
];

fn off_computer_loads(views: &[Source]) -> Vec<String> {
    let mut found = Vec::new();
    for s in views {
        let text = s.text.to_ascii_lowercase();
        for name in OFF_COMPUTER {
            if text.contains(name) {
                found.push(format!("{}: {name}", s.path));
            }
        }
    }
    found
}

#[test]
fn views_write_no_html_from_data() {
    let views = view_files();
    assert!(
        !views.is_empty(),
        "no view files, so the scan reads the wrong folder"
    );
    assert_eq!(markup_writes(&views), Vec::<String>::new());
}

#[test]
fn the_markup_scan_catches_a_write_of_html() {
    let path = "crates/brain/web/a.js";
    for planted in [
        "row.innerHTML = note.title;",
        "row.outerHTML = `<b>${name}</b>`;",
        "list.insertAdjacentHTML(\"beforeend\", text);",
        "document.write(text);",
        "range.createContextualFragment(text);",
        "new DOMParser().parseFromString(text, \"text/html\");",
        "frame.srcdoc = text;",
        "<iframe SRCDOC=\"x\"></iframe>",
        "row.INNERHTML = text;",
        "row.setHTML(text);",
        "row.setHTMLUnsafe(text);",
        "Document.parseHTMLUnsafe(text);",
    ] {
        assert_eq!(
            markup_writes(&[src("brain", path, planted)]).len(),
            1,
            "{planted}"
        );
    }
    assert_eq!(
        markup_writes(&[src("brain", path, "row.textContent = note.title;")]),
        Vec::<String>::new()
    );
}

#[test]
fn views_load_nothing_from_off_the_computer() {
    let views = view_files();
    assert!(
        !views.is_empty(),
        "no view files, so the scan reads the wrong folder"
    );
    assert_eq!(off_computer_loads(&views), Vec::<String>::new());
}

#[test]
fn the_load_scan_catches_a_page_off_the_computer() {
    let path = "crates/brain/web/a.html";
    for planted in [
        "<script src=\"https://cdn.example.com/a.js\"></script>",
        "<link rel=\"stylesheet\" href=\"HTTP://example.com/a.css\">",
        "<img src=\"//example.com/a.png\">",
        "body { background: url(//example.com/a.png); }",
        "fetch('//example.com/a');",
        "new WebSocket(\"wss://example.com\");",
        "new WebSocket(\"ws://example.com\");",
        "<a href=\"ftp://example.com/a\">a</a>",
        "<script src=//example.com/a.js></script>",
        "fetch(`//example.com/a`);",
    ] {
        assert_eq!(
            off_computer_loads(&[src("brain", path, planted)]).len(),
            1,
            "{planted}"
        );
    }
    let fine = "<script src=\"/session.js\"></script><a href=\"/status\">status</a>";
    assert_eq!(
        off_computer_loads(&[src("brain", path, fine)]),
        Vec::<String>::new()
    );
}

/// The top module of a file of the brain crate; none for a crate root, whose own tests have no module.
fn top_module(path: &str) -> Option<&str> {
    let inside = path
        .strip_prefix("crates/brain/src/")
        .or_else(|| path.strip_prefix("crates/brain/tests/it/"))?;
    let top = inside.split('/').next()?;
    let top = top.strip_suffix(".rs").unwrap_or(top);
    (!matches!(top, "main" | "lib")).then_some(top)
}

/// Every line of code outside the `sync` modules that asks for the `team-sync` feature, a test or not,
/// but for the one shape a `sync` module is declared by in src/main.rs and tests/it/main.rs. ci.yml
/// runs `test(#sync*)` alone on a pull request's macOS and Windows, so a test the feature adds anywhere
/// else would first run there in the queue. Production code is refused on purpose: work that gates the
/// daemon, the hooks or the MCP server must look at that filter again. This catches the plain gate only.
/// Deliberate ways around it are not covered: the queue runs every test, so one this misses still runs
/// there.
fn unfiltered_sync_tests(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (path, text) in files {
        if top_module(path).is_some_and(|m| m.starts_with("sync")) {
            continue;
        }
        let lines: Vec<_> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let root = ["crates/brain/src/main.rs", "crates/brain/tests/it/main.rs"];
            let declares = root.contains(&path.as_str())
                && *line == "#[cfg(feature = \"team-sync\")]"
                && declares_sync_module(&lines[at + 1..]);
            let comment = line.trim_start().starts_with("//");
            if line.contains("feature = \"team-sync\"") && !comment && !declares {
                out.push(format!("{path}:{}: {}", at + 1, line.trim()));
            }
        }
    }
    out
}

/// Whether `lines` open with `mod sync...;`, below one `#[allow(dead_code)]` at most.
fn declares_sync_module(lines: &[&str]) -> bool {
    let allow = lines
        .first()
        .and_then(|l| l.strip_prefix("#[allow(dead_code)]"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(" //"));
    lines
        .get(usize::from(allow))
        .and_then(|l| l.strip_prefix("mod sync")?.strip_suffix(';'))
        .is_some_and(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Whether src/main.rs declares a `sync` module, and has a gate for each. `unfiltered_sync_tests` lets a
/// gate stand there only on such a module.
fn gates_every_sync_module(main: &str) -> bool {
    let modules = main.lines().filter(|l| l.starts_with("mod sync")).count();
    let gates = main
        .lines()
        .filter(|l| *l == "#[cfg(feature = \"team-sync\")]");
    modules > 0 && gates.count() == modules
}

/// Targets only the `team-sync` feature builds. The filter reads a test's name, not its target's, so
/// each is refused whatever it is called.
fn sync_only_targets(manifest: &toml::Table) -> Vec<String> {
    let mut out = Vec::new();
    for kind in ["bin", "test", "example", "bench"] {
        let targets = manifest.get(kind).and_then(|t| t.as_array());
        for target in targets.into_iter().flatten() {
            let needs = target.get("required-features").and_then(|f| f.as_array());
            if needs.is_some_and(|f| f.iter().any(|f| f.as_str() == Some("team-sync"))) {
                let name = target.get("name").and_then(|n| n.as_str());
                out.push(format!("{kind} {}", name.unwrap_or("")));
            }
        }
    }
    out
}

#[test]
fn every_team_sync_test_is_named_sync() {
    let root = root();
    let mut found = Vec::new();
    rs_files(&root.join("crates/brain"), &mut found);
    let files: Vec<_> = found
        .iter()
        .map(|f| {
            let rel: Vec<_> = f.strip_prefix(&root).unwrap().iter().collect();
            let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            (rel.join("/"), fs::read_to_string(f).unwrap())
        })
        .collect();
    let main = files.iter().find(|(p, _)| p == "crates/brain/src/main.rs");
    assert!(gates_every_sync_module(&main.unwrap().1));
    assert_eq!(unfiltered_sync_tests(&files), Vec::<String>::new());
    let manifest = fs::read_to_string(root.join("crates/brain/Cargo.toml")).unwrap();
    assert_eq!(
        sync_only_targets(&manifest.parse().unwrap()),
        Vec::<String>::new()
    );
}

#[test]
fn a_team_sync_test_by_another_name_is_refused() {
    let gate = "#[cfg(feature = \"team-sync\")]\n";
    let found = |path: &str, text: &str| {
        unfiltered_sync_tests(&[(format!("crates/brain/{path}"), text.to_string())])
    };
    for (path, text) in [
        ("src/main.rs", format!("{gate}mod team;")),
        ("src/main.rs", format!("{gate}pub(super) mod team;")),
        ("src/main.rs", format!("{gate}pub mod sync_run;")),
        ("src/main.rs", format!("{gate}mod sync_run {{}}")),
        ("src/main.rs", format!("{gate}mod sync_a; mod team;")),
        ("src/main.rs", format!("{gate}\nmod sync_run;")),
        ("src/main.rs", format!("{gate}#[test]\nmod sync_run;")),
        (
            "src/main.rs",
            format!("{gate}#[allow(dead_code)] fn a() {{}}\nmod sync_run;"),
        ),
        ("src/main.rs", gate.into()),
        (
            "src/main.rs",
            "mod tests {\n    #[cfg(feature = \"team-sync\")]\n    mod sync_cases;\n}".into(),
        ),
        ("src/main.rs", format!("\u{e9}{gate}mod sync_run;")),
        (
            "src/main.rs",
            "\u{e9}[cfg(feature = \"team-sync\")]\nmod sync_run;".into(),
        ),
        ("src/lib.rs", format!("{gate}mod sync_run;")),
        ("tests/it/main.rs", format!("{gate}pub mod sync_run;")),
        (
            "tests/it/main.rs",
            format!("{gate}// why\n#[allow(dead_code)]\npub(crate) mod team;"),
        ),
        ("src/mcp.rs", format!("{gate}mod sync_tests {{}}")),
        (
            "src/mcp.rs",
            "#[cfg(all(test, feature = \"team-sync\"))]\nmod tests {}".into(),
        ),
        ("src/daemon.rs", format!("{gate}let mut sync = run();")),
        (
            "tests/it/team.rs",
            "#![cfg(feature = \"team-sync\")]".into(),
        ),
    ] {
        assert_eq!(found(path, &text).len(), 1, "{path}: {text}");
    }
    for text in [
        format!("{gate}#[test]\nfn a() {{}}"),
        format!("#[test]\n{gate}fn a() {{}}"),
        format!("{gate}#[tokio::test(flavor = \"multi_thread\")]\nasync fn a() {{}}"),
        format!("#[test]\n#[ignore]\n{gate}fn a() {{}}"),
        format!("#[test]\n// why\n{gate}fn a() {{}}"),
        format!("#[test] // why\n\n{gate}fn a() {{}}"),
        format!("#[tokio::test(\n    flavor = \"multi_thread\"\n)]\n{gate}async fn a() {{}}"),
        "#[cfg_attr(not(feature = \"team-sync\"), ignore)]\n#[test]\nfn a() {}".into(),
        "#[cfg(not(feature = \"team-sync\"))]\n#[test]\nfn a() {}".into(),
        "#[test]\nfn a() {\n    if cfg!(feature = \"team-sync\") {}\n}".into(),
        "#[test]\nfn a() {\n    #[cfg(feature = \"team-sync\")]\n    {\n        b();\n    }\n}"
            .into(),
        "#[test]\nfn a() {\n    #[cfg(feature = \"team-sync\")]\n    fn b() {}\n    b();\n}".into(),
    ] {
        assert_eq!(found("tests/it/mcp.rs", &text).len(), 1, "{text}");
    }
    assert_eq!(
        found(
            "src/mcp.rs",
            "mod a;\n\n    if cfg!(feature = \"team-sync\") {}"
        ),
        ["crates/brain/src/mcp.rs:3: if cfg!(feature = \"team-sync\") {}"]
    );

    for (path, text) in [
        (
            "src/main.rs",
            format!("#![allow(dead_code)]\n{gate}mod sync;"),
        ),
        (
            "src/main.rs",
            format!("{gate}#[allow(dead_code)]\nmod sync_run;\n{gate}mod sync_http;"),
        ),
        (
            "src/main.rs",
            format!("{gate}#[allow(dead_code)] // until it is called\nmod sync_run;"),
        ),
        ("tests/it/main.rs", format!("{gate}mod sync_run;")),
        (
            "src/mcp.rs",
            "/// Off without `feature = \"team-sync\"`.\n// feature = \"team-sync\"".into(),
        ),
        ("tests/it/mcp.rs", "const A: &str = \"team-sync\";".into()),
        (
            "tests/it/sync/actions.rs",
            format!("{gate}#[test]\nfn a() {{}}"),
        ),
        (
            "tests/it/sync/actions.rs",
            "#[test]\nfn a() {\n    if cfg!(feature = \"team-sync\") {}\n}".into(),
        ),
    ] {
        assert_eq!(found(path, &text), Vec::<String>::new(), "{path}: {text}");
    }
}

#[test]
fn a_sync_module_with_no_gate_is_refused() {
    let gate = "#[cfg(feature = \"team-sync\")]\n";
    assert!(gates_every_sync_module(&format!(
        "{gate}mod sync;\nmod team;\n{gate}mod sync_run;"
    )));
    for text in [
        "mod sync;".into(),
        format!("{gate}mod sync;\nmod sync_run;"),
        "mod team;".into(),
    ] {
        assert!(!gates_every_sync_module(&text), "{text}");
    }
}

#[test]
fn a_target_only_team_sync_builds_is_refused() {
    let targets = |text: &str| sync_only_targets(&text.parse().unwrap());
    assert_eq!(
        targets("[[test]]\nname = \"sync\"\nrequired-features = [\"team-sync\"]"),
        ["test sync"]
    );
    assert_eq!(
        targets("[[bin]]\nname = \"b\"\nrequired-features = [\"x\", \"team-sync\"]"),
        ["bin b"]
    );
    assert!(targets("[[test]]\nname = \"it\"\nrequired-features = [\"x\"]").is_empty());
}
