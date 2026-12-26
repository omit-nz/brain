//! Scans of the repo's own source: platform code, file writes and the clock each live in one place,
//! and crates depend only downward. Each scan is a function over files read in, so a fixture can
//! show it fails on a violation.

use std::fs;
use std::path::{Path, PathBuf};

/// The crates in layer order; each may depend only on crates before it.
const LAYERS: &[&str] = &[
    "brain-report",
    "brain-platform",
    "brain-note",
    "brain-index",
    "brain-hours",
    "brain-work",
    "brain-release",
    "brain-serve",
    "brain-reflex",
    "brain",
    "brain-usage",
];
const DB_RS: &str = "crates/brain-index/src/db.rs";
const VAULT_RS: &str = "crates/brain-note/src/vault.rs";

const PLATFORM: &str = "brain-platform";
const FS_RS: &str = "crates/brain-platform/src/fs.rs";
const CLOCK_RS: &str = "crates/brain-platform/src/clock.rs";

/// One production source file: its crate, its path from the repo root with `/`, and its text.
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

/// Every crate is in `LAYERS` (or is this rules crate), and every dependency of any kind, renamed
/// or per-target, points to a crate below it. A crate's own dev-dependency is no edge.
fn layers(manifests: &[(String, toml::Table)]) -> Vec<String> {
    const KINDS: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];
    let mut out = Vec::new();
    for (name, m) in manifests {
        let Some(rank) = LAYERS.iter().position(|l| l == name) else {
            if name != "brain-repo-rules" {
                out.push(format!("{name} is not in LAYERS"));
            }
            continue;
        };
        let targets = m.get("target").and_then(|t| t.as_table());
        let tables = std::iter::once(m).chain(
            targets
                .into_iter()
                .flat_map(|t| t.values().filter_map(|v| v.as_table())),
        );
        for table in tables {
            for kind in KINDS {
                let deps = table.get(*kind).and_then(|d| d.as_table());
                for (key, spec) in deps.into_iter().flatten() {
                    let dep = spec.get("package").and_then(|p| p.as_str()).unwrap_or(key);
                    if LAYERS
                        .iter()
                        .position(|l| *l == dep)
                        .is_some_and(|d| d >= rank)
                        && (*kind, dep) != ("dev-dependencies", name.as_str())
                    {
                        out.push(format!("{name} depends on {dep}, which is not below it"));
                    }
                }
            }
        }
    }
    out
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
            "brain-platform",
            "[dependencies]\nbrain-platform = { path = \".\" }\n",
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
            "brain-platform",
            "[dev-dependencies]\nbrain-platform = { path = \".\", features = [\"secret\"] }\n",
        ),
    ];
    assert_eq!(layers(&fine), Vec::<String>::new());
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
const HTTP_CLIENTS: [&str; 8] = [
    "reqwest",
    "ureq",
    "hyper",
    "isahc",
    "attohttpc",
    "minreq",
    "surf",
    "curl",
];

/// Only `brain` lists an HTTP client, and only the one its usage report is held to, by its name
/// or renamed, in its own manifest or the workspace's table. A client another dependency brings
/// along (self_update's, in `brain`) is not read here.
fn http_clients(workspace: &toml::Table, manifests: &[(String, toml::Table)]) -> Vec<String> {
    fn listed(workspace: &toml::Table, table: &toml::Table, out: &mut Vec<String>) {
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
                    package.unwrap_or(dep).to_string()
                }));
            } else {
                listed(workspace, inner, out);
            }
        }
    }
    let mut out = Vec::new();
    for (name, m) in manifests {
        let mut deps = Vec::new();
        listed(workspace, m, &mut deps);
        for dep in deps.iter().filter(|d| HTTP_CLIENTS.contains(&d.as_str())) {
            if name != "brain" || dep != "reqwest" {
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
    let kept = [manifest(
        "brain",
        "[dependencies]\nreqwest.workspace = true\nserde = \"1\"",
    )];
    assert_eq!(http_clients(&workspace, &kept), Vec::<String>::new());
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
