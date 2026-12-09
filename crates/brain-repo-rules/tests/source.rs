//! Scans of the repo's own source: platform code, file writes, the clock and child starts each live
//! in one place, and crates depend only downward. Each scan is a function over files read in, so a
//! fixture can show it fails on a violation.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The crates in layer order; each may depend only on crates before it.
const LAYERS: &[&str] = &[
    "brain-report",
    "brain-platform",
    "brain-note",
    "brain-index",
    "brain-hours",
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
const PROCESS_RS: &str = "crates/brain-platform/src/process.rs";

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

/// The names a file binds to a `Command`: a `let` that holds `Command::new(` before its `;`,
/// and `c: Command` or `c: &mut Command` with any path before the type, as a parameter or a
/// field.
fn command_names(text: &str) -> Vec<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut names = Vec::new();
    for (at, _) in text.match_indices("let ") {
        let statement = text[at..].split(';').next().unwrap_or_default();
        if !text[..at].ends_with(word) && statement.contains("Command::new(") {
            let name = text[at + "let ".len()..].trim_start_matches("mut ");
            names.push(&name[..name.len() - name.trim_start_matches(word).len()]);
        }
    }
    for line in text.lines() {
        for (at, _) in line.match_indices("Command") {
            let mut before = &line[..at];
            while let Some(path) = before.strip_suffix("::") {
                before = path.trim_end_matches(word);
            }
            let before = before.trim_end_matches("mut ").trim_end_matches('&');
            if let Some(head) = before.strip_suffix(": ") {
                names.push(&head[head.trim_end_matches(word).len()..]);
            }
        }
    }
    names
}

/// Where each `.spawn(`, `.output(` or `.status(` stands on the chain of calls that starts at
/// `at`, and any link the scan cannot read to its close, so no run hides past it. A comment
/// between two links is passed over.
fn runs_on(text: &str, mut at: usize, runs: &mut BTreeSet<usize>) {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    loop {
        let mut rest = text[at..].trim_start();
        while let Some(comment) = rest.strip_prefix("//") {
            rest = comment
                .split_once('\n')
                .map_or("", |(_, next)| next)
                .trim_start();
        }
        let Some(link) = rest.strip_prefix('.').or_else(|| rest.strip_prefix("::")) else {
            return;
        };
        let args = link.trim_start_matches(word);
        if !args.starts_with('(') {
            return;
        }
        let end = text.len() - args.len() + argument(args).len() + 1;
        if end > text.len()
            || ["spawn", "output", "status"].contains(&&link[..link.len() - args.len()])
        {
            runs.insert(text.len() - rest.len());
        }
        at = end.min(text.len());
    }
}

/// Children started outside `spawn_alone`, which starts each one alone so none holds another's
/// pipes open: a `.spawn()`, `.output()` or `.status()` on a chain of calls that starts at
/// `Command::new(..)` or at a name the file binds to a `Command`. Another type's `status()` is on
/// no such chain, so it passes. It reads text, so these get past it: a `Command` one function
/// returns and its caller runs; a name bound again (`let c = &mut command;` or
/// `let c = command.arg(x);`, then `c.status()`); a run in path form
/// (`Command::output(&mut c)`); and a raw string holding a `"` and a `)`, which can end an
/// argument early.
fn unguarded_spawns(sources: &[Source]) -> Vec<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for s in sources {
        let text = &s.text;
        let mut runs = BTreeSet::new();
        for (at, _) in text.match_indices("Command::new(") {
            runs_on(text, at + "Command".len(), &mut runs);
        }
        for name in command_names(text) {
            for (at, _) in text.match_indices(name) {
                if !text[..at].ends_with(word) {
                    runs_on(text, at + name.len(), &mut runs);
                }
            }
        }
        let alone = text
            .find("fn spawn_alone(")
            .filter(|_| s.path == PROCESS_RS)
            .and_then(|start| Some(start..start + text[start..].find("\n}")?));
        for at in runs {
            if !alone.as_ref().is_some_and(|body| body.contains(&at)) {
                let line = text[..at].matches('\n').count() + 1;
                out.push(format!(
                    "{}:{line}: a child started outside spawn_alone in {PROCESS_RS}",
                    s.path
                ));
            }
        }
    }
    out
}

#[test]
fn every_child_starts_through_spawn_alone() {
    assert_eq!(unguarded_spawns(&repo_sources()), Vec::<String>::new());
}

#[test]
fn the_spawn_scan_catches_every_run_and_no_other_status() {
    let alone = "pub fn spawn_alone(command: &mut Command) -> io::Result<Child> {\n    \
                 command.spawn()\n}\n";
    let elsewhere = format!("{alone}fn other(c: &mut Command) {{ c.spawn() }}");
    let runs = [
        (
            "crates/brain/src/a.rs",
            "Command::new(\"x\").arg(y).output()",
        ),
        (
            "crates/brain/src/a.rs",
            "std::process::Command::new(p)\n    .args(a)\n    // why\n    .status()",
        ),
        (
            "crates/brain/src/a.rs",
            "let mut run = Command::new(p);\nrun.stdin(Stdio::null());\nrun.spawn()",
        ),
        (
            "crates/brain/src/a.rs",
            "let mut run =\n    Command::new(p);\nrun.spawn()",
        ),
        (
            "crates/brain/src/a.rs",
            "fn go() { let mut c = Command::new(p); c.spawn() }",
        ),
        (
            "crates/brain/src/a.rs",
            "fn claude(command: &mut Command) {\n    command.status();\n}",
        ),
        (
            "crates/brain/src/a.rs",
            "fn go(c: &mut std::process::Command) { c.output() }",
        ),
        (
            "crates/brain/src/a.rs",
            "struct S { cmd: Command }\nself.cmd.spawn()",
        ),
        // A raw string is not read, so the call holding it counts as a run.
        (
            "crates/brain/src/a.rs",
            "Command::new(p).arg(r#\"say \"(\"#).output()",
        ),
        // spawn_alone's own start is let through only in process.rs, and only inside it.
        ("crates/brain/src/a.rs", alone),
        (PROCESS_RS, &elsewhere),
    ];
    for (path, code) in runs {
        let fixture = [src("brain", path, code)];
        assert_eq!(unguarded_spawns(&fixture).len(), 1, "{code}");
    }
    let fine = [
        src("brain-platform", PROCESS_RS, alone),
        src(
            "brain",
            "crates/brain/src/a.rs",
            "let out = spawn_alone(Command::new(p).stdin(Stdio::null()))?.wait_with_output()?;\n\
             if out.status.success() {}",
        ),
        src(
            "brain",
            "crates/brain/src/b.rs",
            "let mut run = Command::new(p);\n\
             let run = spawn_alone(&mut run)?.wait_with_output()?;\nif run.status.success() {}",
        ),
        src(
            "brain",
            "crates/brain/src/c.rs",
            "fn start(command: &mut Command) -> io::Result<Child> { spawn_alone(command) }\n\
             let response = agent.get(url).call()?;\nlet code = response.status();\n\
             subcommand.status();\nRefused::TooLarge.status();",
        ),
        // `let ` ending a word binds nothing.
        src(
            "brain",
            "crates/brain/src/e.rs",
            "let wallet = Command::new(p);\nspawn_alone(&mut wallet)?;\n\
             let code = reply(x).status();",
        ),
        // A parenthesis in a literal is text, not the end of an argument.
        src(
            "brain",
            "crates/brain/src/d.rs",
            "let mut say = Command::new(\"osascript\");\nsay.args([\"-e\", \"say (\\\"hi\"]);\n\
             spawn_alone(&mut say)?;\nlet mut run = Command::new(p);\n\
             run.args(line.split('('));\nspawn_alone(&mut run)?;",
        ),
    ];
    assert_eq!(unguarded_spawns(&fine), Vec::<String>::new());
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

/// What stands inside the parenthesis that opens at the start of `rest`; a parenthesis in a string
/// or a character literal is text.
fn argument(rest: &str) -> &str {
    let mut depth = 0;
    let mut chars = rest.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &rest[..i];
                }
            }
            '"' => {
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '\'' if rest[i + 1..].chars().nth(1) == Some('\'') => {
                chars.nth(1);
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

/// No code calls a model: no API host or endpoint, no file that names the `claude` program (by
/// name, by a path ending in it, or as its npm package) and a flag that prints an answer, and no
/// HTTP client but the usage report's. A model stage comes only with the person's yes in a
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
        if s.path != USAGE_RS && s.text.contains("reqwest") {
            out.push(format!("{}: an HTTP client outside {USAGE_RS}", s.path));
        }
    }
    out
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
