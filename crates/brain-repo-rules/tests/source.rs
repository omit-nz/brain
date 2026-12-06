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
    "brain-release",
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
/// or per-target, points to a crate below it.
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

/// Why a shipped source file is not a capture source, or the call a capture source must make.
enum Kind {
    /// A source of what other people say or write: its text must hold this call, as code.
    Call(&'static str),
    Not(&'static str),
}
use Kind::{Call, Not};

const OWN_WORDS: &str =
    "what it reads is the user's own notes, sessions or memory, which brain never gates";
const BRAIN_INTERNAL: &str =
    "brain's own store, index, notes or platform: it reads no one else's words";
const NO_PEOPLE: &str = "a command, tool or service that reads no one else's words";
const GATED_BY_CALLER: &str =
    "it handles audio or text only after record or watch asked brain about the guests";

/// Every source file brain ships, as a capture source with the call it must make, or as not one.
/// A new file is red until it is listed here.
const SOURCES: &[(&str, Kind)] = &[
    ("crates/brain-index/src/activity.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/db.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/embed.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/files.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/identity.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/links.rs", Not(BRAIN_INTERNAL)),
    (
        "crates/brain-index/src/people/consent.rs",
        Not(BRAIN_INTERNAL),
    ),
    ("crates/brain-index/src/people/lift.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/people/mod.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/people/name.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/recent.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/reindex.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/search.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/sessions.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/sharing.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/store.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/upgrade.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-index/src/vaults.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/dates.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/disclosure.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/frontmatter.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/gate.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/guard.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/links.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/mark.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/memory_trim.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/no_ai.rs", Not(OWN_WORDS)),
    ("crates/brain-note/src/note.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/prose.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/sharing.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-note/src/vault.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/account.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/clock.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/codesign.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/dialog.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/dirs.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/editor.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/fs.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/process.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-platform/src/service.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-reflex/src/cx.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-reflex/src/fire.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-reflex/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-reflex/src/store.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-release/src/lib.rs", Not(OWN_WORDS)),
    ("crates/brain-release/src/passage.rs", Not(OWN_WORDS)),
    ("crates/brain-release/src/release.rs", Not(OWN_WORDS)),
    ("crates/brain-repo-rules/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-report/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-usage/src/lib.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain-usage/src/shell.rs", Not(BRAIN_INTERNAL)),
    ("crates/brain/src/brief.rs", Not(OWN_WORDS)),
    ("crates/brain/src/calls.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/capture.rs", Not(OWN_WORDS)),
    ("crates/brain/src/cli.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/config.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/connect.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/daemon.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/extension.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/fence.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/gaps.rs", Not(OWN_WORDS)),
    ("crates/brain/src/hook.rs", Not(OWN_WORDS)),
    ("crates/brain/src/import/archived.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/blocklist.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/follow.rs", Not(OWN_WORDS)),
    ("crates/brain/src/import/hashes.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/memory.rs", Not(OWN_WORDS)),
    ("crates/brain/src/import/mod.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/report.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/review.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/import/vault.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/inbox.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/lib.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/main.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/lift.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/mcp.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/meetings.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/memory_trim.rs", Not(OWN_WORDS)),
    ("crates/brain/src/offer.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/open.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/out.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/people.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/plugin.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/post_write.rs", Not(OWN_WORDS)),
    ("crates/brain/src/room.rs", Not(OWN_WORDS)),
    ("crates/brain/src/runtime.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/sessions/mod.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/sessions/parse.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/setup.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/share.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/tutorial.rs", Not(OWN_WORDS)),
    ("crates/brain/src/update.rs", Not(NO_PEOPLE)),
    ("crates/brain/src/usage.rs", Not(NO_PEOPLE)),
    ("plugins/meet/Sources/MeetCore/Check.swift", Not(NO_PEOPLE)),
    (
        "plugins/meet/Sources/MeetCore/Consent.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Finish.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Label.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Level.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Note.swift",
        Not(GATED_BY_CALLER),
    ),
    ("plugins/meet/Sources/MeetCore/People.swift", Not(NO_PEOPLE)),
    (
        "plugins/meet/Sources/MeetCore/Record.swift",
        Call("people.mayRecord("),
    ),
    (
        "plugins/meet/Sources/MeetCore/Revival.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Session.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/TrackWriter.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Trim.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/MeetCore/Watch.swift",
        Call("people.mayRecord("),
    ),
    (
        "plugins/meet/Sources/brain-meet/CoreAudio.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/brain-meet/Engines.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/brain-meet/MacCapture.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/brain-meet/PeopleProcess.swift",
        Not(NO_PEOPLE),
    ),
    (
        "plugins/meet/Sources/brain-meet/SystemAudio.swift",
        Not(GATED_BY_CALLER),
    ),
    (
        "plugins/meet/Sources/brain-meet/Terminal.swift",
        Not(NO_PEOPLE),
    ),
    (
        "plugins/meet/Sources/brain-meet/URLSessionTransport.swift",
        Not(GATED_BY_CALLER),
    ),
    ("plugins/meet/Sources/brain-meet/main.swift", Not(NO_PEOPLE)),
];

/// Every `.rs` under a crate's `src` and every `.swift` under a plugin's `Sources`, from the repo
/// root with `/`, with its text.
fn shipped_files() -> Vec<(String, String)> {
    let root = root();
    let mut out: Vec<(String, String)> = repo_sources()
        .into_iter()
        .map(|s| (s.path, s.text))
        .collect();
    for plugin in fs::read_dir(root.join("plugins")).unwrap() {
        let sources = plugin.unwrap().path().join("Sources");
        if sources.is_dir() {
            swift_files(&sources, &root, &mut out);
        }
    }
    out
}

fn swift_files(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            swift_files(&path, root, out);
        } else if path.extension().is_some_and(|e| e == "swift") {
            let rel = path.strip_prefix(root).unwrap();
            let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            out.push((rel.join("/"), fs::read_to_string(&path).unwrap()));
        }
    }
}

/// The files that are not in `table` once, and the listed ones that are not shipped.
fn unlisted(files: &[(String, String)], table: &[(&str, Kind)]) -> Vec<String> {
    let mut found: Vec<String> = files
        .iter()
        .filter(|(path, _)| table.iter().filter(|(listed, _)| listed == path).count() != 1)
        .map(|(path, _)| format!("{path}: not listed once"))
        .collect();
    found.extend(
        table
            .iter()
            .filter(|(listed, _)| !files.iter().any(|(path, _)| path == listed))
            .map(|(listed, _)| format!("{listed}: listed but not shipped")),
    );
    found.extend(
        table
            .iter()
            .filter(|(_, kind)| matches!(kind, Not(reason) if reason.trim().is_empty()))
            .map(|(listed, _)| format!("{listed}: no reason")),
    );
    found
}

/// The capture sources whose code does not make their call. A comment is not a call.
fn without_its_call(files: &[(String, String)], table: &[(&str, Kind)]) -> Vec<String> {
    table
        .iter()
        .filter_map(|(listed, kind)| match kind {
            Call(token) => {
                let text = &files.iter().find(|(path, _)| path == listed)?.1;
                let code = text
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .any(|line| line.contains(token));
                (!code).then(|| format!("{listed}: no call to {token}"))
            }
            Not(_) => None,
        })
        .collect()
}

#[test]
fn every_shipped_source_file_is_listed_once() {
    let files = shipped_files();
    assert!(files.len() > 100, "{}", files.len());
    assert_eq!(unlisted(&files, SOURCES), Vec::<String>::new());
}

#[test]
fn a_new_source_file_goes_red_until_listed() {
    let new = [("crates/brain/src/whatsapp.rs".to_string(), String::new())];
    assert_eq!(
        unlisted(&new, &[]),
        ["crates/brain/src/whatsapp.rs: not listed once"]
    );
    let gone = [("a.rs", Not(NO_PEOPLE))];
    assert_eq!(unlisted(&[], &gone), ["a.rs: listed but not shipped"]);
    let blank = [("a.rs", Not(" "))];
    let files = [("a.rs".to_string(), String::new())];
    assert_eq!(unlisted(&files, &blank), ["a.rs: no reason"]);
}

#[test]
fn every_capture_source_makes_its_call() {
    assert_eq!(
        without_its_call(&shipped_files(), SOURCES),
        Vec::<String>::new()
    );
    assert!(SOURCES.iter().any(|(_, kind)| matches!(kind, Call(_))));
}

#[test]
fn a_capture_source_without_its_call_is_caught() {
    let table = [("A.swift", Call("people.mayRecord("))];
    let comment = [(
        "A.swift".to_string(),
        "// people.mayRecord(x)\n".to_string(),
    )];
    assert_eq!(
        without_its_call(&comment, &table),
        ["A.swift: no call to people.mayRecord("]
    );
    let real = [(
        "A.swift".to_string(),
        "await people.mayRecord(g)\n".to_string(),
    )];
    assert_eq!(without_its_call(&real, &table), Vec::<String>::new());
}

#[test]
fn main_passes_people_to_the_recorder() {
    let main =
        fs::read_to_string(root().join("plugins/meet/Sources/brain-meet/main.swift")).unwrap();
    let call = main
        .split("await record(")
        .nth(1)
        .expect("main calls record");
    let call = call.lines().next().unwrap();
    assert!(call.contains("people: BrainPeople("), "{call}");
}

/// `text` as code, lowercased with its whitespace collapsed: comment lines are not code.
fn code(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    lines
        .join(" ")
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `code` calls or renames something named `lift`, on any path or receiver. Its own
/// definition is not a call.
fn calls_lift(code: &str) -> bool {
    code.contains("lift as ")
        || code.match_indices("lift(").any(|(at, _)| {
            let before = &code[..at];
            let word = before
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            !word && !before.ends_with("fn ")
        })
}

/// The production files that write a grant fact or call the lift outside the files that may: only
/// the daemon lifts a no, and nothing writes a grant in a guest's name.
fn lifting(sources: &[Source]) -> Vec<String> {
    const DAEMON: &str = "crates/brain/src/daemon.rs";
    const LIFT_RS: &str = "crates/brain-index/src/people/lift.rs";
    const CONSENT_RS: &str = "crates/brain-index/src/people/consent.rs";
    sources
        .iter()
        .filter(|s| {
            let text = code(&s.text);
            let calls = calls_lift(&text);
            // Whatever a statement that adds a fact (insert, insert or ignore, replace) goes on
            // to say, up to its end.
            let inserts: Vec<&str> = [
                "into person_facts",
                "update person_facts",
                "delete from person_facts",
            ]
            .iter()
            .flat_map(|verb| text.match_indices(verb))
            .map(|(at, _)| text[at..].split(';').next().unwrap_or_default())
            .collect();
            let writes = inserts
                .iter()
                .any(|i| i.contains("granted") || i.contains("'told'"));
            let adds = !inserts.is_empty() && s.path != LIFT_RS && s.path != CONSENT_RS;
            (calls && s.path != DAEMON && s.path != LIFT_RS)
                || (writes && s.path != LIFT_RS)
                || adds
        })
        .map(|s| s.path.clone())
        .collect()
}

#[test]
fn only_the_daemon_lifts_a_no() {
    assert_eq!(lifting(&repo_sources()), Vec::<String>::new());
    let planted = [
        src(
            "brain",
            "crates/brain/src/mcp.rs",
            "brain_index::people::lift(&store, p);",
        ),
        src(
            "brain",
            "crates/brain/src/cli.rs",
            "INSERT INTO person_facts VALUES ('x', 'told', 'granted')",
        ),
        src(
            "brain",
            "crates/brain/src/daemon.rs",
            "people::lift(&store, p);",
        ),
        src(
            "brain",
            "crates/brain/src/share.rs",
            "use brain_index::people::lift; fn f() { lift(&s, p, c, n, t); }",
        ),
        src(
            "brain",
            "crates/brain/src/room.rs",
            "conn.execute(\"INSERT INTO person_facts(person, source, state) VALUES (?1, ?2, ?3)\", params![p, \"told\", \"granted\"]);",
        ),
        src(
            "brain",
            "crates/brain/src/a.rs",
            "conn.execute(\"INSERT OR IGNORE INTO person_facts(person) VALUES (?1)\", p);",
        ),
        src(
            "brain",
            "crates/brain/src/b.rs",
            "conn.execute(\"replace into person_facts(person) VALUES (?1)\", p);",
        ),
        src(
            "brain",
            "crates/brain/src/c.rs",
            "use brain_index::people::lift as grant; fn f() { grant(&s); }",
        ),
        src(
            "brain",
            "crates/brain/src/d.rs",
            "conn.execute(\"UPDATE person_facts SET state = 'granted'\", []);",
        ),
        src(
            "brain",
            "crates/brain/src/e.rs",
            "conn.execute(\"DELETE FROM person_facts\", []);",
        ),
        src("brain", "crates/brain/src/ok.rs", "fn lift(x: u8) {}"),
        src(
            "brain",
            "crates/brain/src/note.rs",
            "// then people::lift(&store, p) runs in the daemon\nfn f() {}",
        ),
    ];
    assert_eq!(
        lifting(&planted),
        [
            "crates/brain/src/mcp.rs",
            "crates/brain/src/cli.rs",
            "crates/brain/src/share.rs",
            "crates/brain/src/room.rs",
            "crates/brain/src/a.rs",
            "crates/brain/src/b.rs",
            "crates/brain/src/c.rs",
            "crates/brain/src/d.rs",
            "crates/brain/src/e.rs"
        ]
    );
}

#[test]
fn nothing_writes_a_meet_grant() {
    let swift = shipped_files()
        .into_iter()
        .filter(|(path, _)| path.ends_with(".swift"))
        .filter(|(_, text)| text.contains("granted"))
        .map(|(path, _)| path)
        .collect::<Vec<_>>();
    assert_eq!(swift, Vec::<String>::new());
    // A grant is written by the lift alone, which writes the `told` source; the scan above is for
    // the recorder, and `only_the_daemon_lifts_a_no` holds every Rust file that adds a fact.
    assert!(
        repo_sources()
            .iter()
            .filter(|s| s.path != "crates/brain-index/src/people/lift.rs")
            .all(|s| !s.text.contains("'meet', 'granted'")
                && !s.text.contains("Source::Meet, \"granted\"")),
    );
}

/// Code in a language the scan does not read, which a crate's `src` may not hold.
const FOREIGN: &[&str] = &[
    "ts",
    "tsx",
    "mts",
    "cts",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "py",
    "sh",
    "bash",
    "zsh",
    "fish",
    "go",
    "kt",
    "kts",
    "java",
    "rb",
    "c",
    "cc",
    "cpp",
    "h",
    "hpp",
    "m",
    "mm",
    "cs",
    "php",
    "lua",
    "ps1",
    "bat",
    "applescript",
    "scpt",
];

/// What a plugin may hold outside its `Tests` and the build folder: Swift, and the files that
/// describe a Swift package. Anything else is code, or a file to list.
const PLUGIN_FILES: &[&str] = &["swift", "plist", "resolved"];

fn foreign_files(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, foreign: &dyn Fn(&Path) -> bool, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "Tests" && name != ".build" {
                    walk(&path, root, foreign, out);
                }
            } else if name != ".gitignore" && foreign(&path) {
                let rel = path.strip_prefix(root).unwrap();
                let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
                out.push(rel.join("/"));
            }
        }
    }
    let ext = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let mut out = Vec::new();
    for member in fs::read_dir(root.join("plugins"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let not_swift = |p: &Path| !PLUGIN_FILES.contains(&ext(p).as_str());
        walk(&member.path(), root, &not_swift, &mut out);
    }
    for member in fs::read_dir(root.join("crates"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let code = |p: &Path| FOREIGN.contains(&ext(p).as_str());
        walk(&member.path().join("src"), root, &code, &mut out);
    }
    out.sort();
    out
}

#[test]
fn no_shipped_source_is_in_a_language_the_scan_does_not_read() {
    assert_eq!(foreign_files(&root()), Vec::<String>::new());
}

#[test]
fn a_plugin_in_another_language_is_caught() {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str| {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    };
    for rel in [
        "plugins/whatsapp/src/index.ts",
        "plugins/whatsapp/index.py",
        "plugins/x/Sources/a.mts",
        "plugins/x/Sources/run",
        "plugins/x/Sources/.run.sh",
        "plugins/x/Tests/ok.js",
        "plugins/x/.build/ok.js",
        "plugins/x/Sources/ok.swift",
        "plugins/x/.gitignore",
        "crates/x/src/helper.PY",
        "crates/x/src/lib.rs",
        "crates/x/src/keys/release.pub",
    ] {
        put(rel);
    }
    assert_eq!(
        foreign_files(dir.path()),
        [
            "crates/x/src/helper.PY",
            "plugins/whatsapp/index.py",
            "plugins/whatsapp/src/index.ts",
            "plugins/x/Sources/.run.sh",
            "plugins/x/Sources/a.mts",
            "plugins/x/Sources/run"
        ]
    );
}
