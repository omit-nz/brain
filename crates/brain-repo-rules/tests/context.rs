//! Each crate is an owned folder: its rules are in its `CONTEXT.md`, which its one-line
//! `CLAUDE.md` imports so a session working in the crate loads them, and `ARCHITECTURE.md` is
//! the router every session loads through the root `CLAUDE.md`. Each check is a function over a
//! repository root, run on this repository and on a fixture with one fault planted.

use std::fs;
use std::path::{Path, PathBuf};

const HEADINGS: [&str; 4] = ["## Inputs", "## Process", "## Outputs", "## Check"];
const ROUTER_MAX: usize = 7_000;
const CONTRACT_MAX: usize = 40_000;

/// What every crate's session needs from outside its crate: which crate decides what a note may
/// disclose, and how CI runs and a Unix-only test is written (the whole Platforms paragraph).
const KEPT: [&str; 2] = [
    "- `brain-note`: one note. Frontmatter that round-trips byte for byte, the one function that decides what a note may disclose, who the person's choice lets read it (`Sharing`), the vault's own id file `.brain` (`Mark`), ids, wikilinks, the vault walk and the promote gate.",
    "CI builds and tests on macOS, Linux and Windows, on GitHub-hosted runners only. A draft pull request runs Linux alone; marking it ready, a push to a ready one, the merge queue and a push to main run all three. A test that means something only on Unix (file modes) asserts the Unix fact under `cfg(unix)` and the Windows fact under `cfg(windows)` inside `brain-platform`'s tests; neither is skipped. `.gitattributes` fixes LF line ends everywhere, so byte-compared files mean the same on every platform. The Linux test job also runs the screen tests on a desktop bus under Xvfb and under a headless GNOME Wayland session. Every job stages ONNX Runtime from NuGet with `scripts/fetch-ort.sh` and sets `ORT_DYLIB_PATH`, because GitHub's copy has been gone since November 2026.",
];

/// The processes more than one crate enforces, by opening, with the crates whose code enforces
/// each (grepped 9 Dec: `may_record` and `people.rs`; `RETRY`, `files.rs` and `holds_secret`;
/// `memory_trim` in both; `take_file`, `sessions/mod.rs` and `classify.rs`; `db::open` in
/// `daemon.rs`, `brain-hours`' store and `brain-sync`'s state, 20 Dec; `brain-reflex`'s store and the hours
/// bridge in `brain`, 22 Dec; `scrub::in_every_target` in `brain-index`, `brain-hours`
/// and `brain-reflex`, 22 Dec; `upgrade::ready` and `Index::open` in `brain-serve`, 22 Dec; the
/// secret rules a session's turn is left out by, in `brain-note`, 23 Dec; `is_room_copy` in
/// `brain-note`, the `room_shown` and `slips` tables in `brain-index`, 23 Dec; `Sharing` and `vaults`
/// in `brain-index`, `Sharing` and `Mark` in `brain-note`, the share requests and the moved-folder
/// follow in `brain`, 24 Dec). A session in any of
/// those crates must load the process.
const SPANNING: [(&str, &[&str]); 10] = [
    (
        "The record, in `brain.db`, holds an id per note",
        &[
            "brain-index",
            "brain",
            "brain-hours",
            "brain-sync",
            "brain-reflex",
            "brain-serve",
        ],
    ),
    (
        "What a person takes back",
        &["brain-index", "brain", "brain-hours", "brain-reflex"],
    ),
    (
        "`brain-hours` holds the client directory",
        &["brain", "brain-hours"],
    ),
    (
        "People are in the record (`brain_index::people`)",
        &["brain-index", "brain"],
    ),
    (
        "One process writes the record and the index",
        &["brain-index", "brain", "brain-note"],
    ),
    (
        "`brain memory trim` is the one thing brain writes",
        &["brain", "brain-note"],
    ),
    (
        "Past sessions of Claude Code, Codex CLI and Antigravity CLI are read by the daemon",
        &["brain-index", "brain", "brain-hours", "brain-note"],
    ),
    (
        "Rooms are folders of posts in the vault",
        &["brain-index", "brain", "brain-note"],
    ),
    (
        "Nothing is shared until a folder is chosen",
        &["brain-index", "brain", "brain-note"],
    ),
    (
        "A vault is recognised by its folder's identity first",
        &["brain-index", "brain", "brain-note"],
    ),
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

/// The columns that the start of a line takes up: a tab goes on to the next multiple of four.
fn columns(start: &str) -> usize {
    start
        .chars()
        .fold(0, |at, c| if c == '\t' { at / 4 * 4 + 4 } else { at + 1 })
}

/// The text of a list item that `line` opens: what follows its `-`, `+`, `*`, `1.` or `1)` and
/// the blanks after it.
fn list_item(line: &str) -> Option<&str> {
    let after = match line.trim_start_matches(|c: char| c.is_ascii_digit()) {
        rest if rest.len() < line.len() => rest.strip_prefix(['.', ')']),
        rest => rest.strip_prefix(['-', '+', '*']),
    }?;
    let text = after.trim_start();
    (text.len() < after.len()).then_some(text)
}

/// The lines of `text` outside fenced code blocks, where Markdown reads a heading and Claude Code
/// reads an import. This is no Markdown parser, and some shapes can still hide a line it would
/// read, among them: an indented fence holding a deeper run of its own mark, which closes it here and is
/// content to CommonMark at top level; a code span across two lines, which `outside_code` pairs
/// one line at a time; a number other than 1 that ends no paragraph, which starts a list item
/// here and is prose to CommonMark, as is a fence on its line; an unclosed fence on a
/// continuation line of an item not seen here, one whose marker line holds no text, one that a
/// lazy line, indented less than its text, seemed to end, or one whose marker has five or more
/// spaces after it; and a run of backticks inside an HTML comment, which opens a fence here.
fn prose(text: &str) -> impl Iterator<Item = &str> {
    // The run of an open fence, its column, and the column of the list item it opened in, or 0.
    let mut open: Option<(&str, usize, usize)> = None;
    // The column of the outermost open list item's text, or 0. No fence opens in a deeper item
    // but on its marker line, since that takes four columns or more.
    let mut column = 0;
    text.lines().filter(move |line| {
        let unindented = line.trim_start();
        let indent = columns(&line[..line.len() - unindented.len()]);
        // A fence in a list item ends with its item, at a line indented less.
        if open.is_some_and(|(.., item)| indent < item && !unindented.is_empty()) {
            open = None;
        }
        let item = list_item(unindented).filter(|_| open.is_none());
        let marked = item.unwrap_or(unindented);
        let at = columns(&line[..line.len() - marked.len()]);
        if indent < column && !unindented.is_empty() {
            column = 0;
        }
        // Marks and blanks alone are a thematic break or an empty item, and start none here.
        let bare = |c: char| c.is_whitespace() || c == '-' || c == '*';
        if column == 0 && item.is_some_and(|text| !text.trim_start_matches(bare).is_empty()) {
            column = at;
        }
        let mark = marked.chars().next().unwrap_or_default();
        let (run, rest) = marked.split_at(marked.len() - marked.trim_start_matches(mark).len());
        let fence = matches!(mark, '`' | '~') && run.len() >= 3;
        match open {
            Some((opened, from, _)) => {
                // A closer stands at most three columns past its opener, as in a list item.
                if fence && at <= from + 3 && run.starts_with(opened) && rest.trim().is_empty() {
                    open = None;
                }
                false
            }
            None => {
                // A backtick in what follows backticks makes the line a code span, not a fence.
                // Four columns of indent make an indented code block and no fence.
                let opens = fence && indent <= 3 && !(mark == '`' && rest.contains('`'));
                open = opens.then_some((run, at, item.map_or(column, |_| at)));
                open.is_none()
            }
        }
    })
}

/// The parts of `line` outside its code spans: a run of backticks opens one and the next run as
/// long closes it. A run that nothing closes is text.
fn outside_code(line: &str) -> Vec<&str> {
    let run = |s: &str| s.len() - s.trim_start_matches('`').len();
    let mut outside = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        let (before, from) = rest.split_at(at);
        outside.push(before);
        let (opening, after) = from.split_at(run(from));
        let closed = after
            .match_indices('`')
            .find(|&(i, _)| !after[..i].ends_with('`') && run(&after[i..]) == opening.len());
        rest = closed.map_or(after, |(i, _)| &after[i + opening.len()..]);
    }
    outside.push(rest);
    outside
}

/// What Claude Code may import from a line of prose: the rest of a word after an `@` outside
/// code that no letter or digit comes before, as one does in an address. Claude Code imports an
/// `@` that starts a word, or that Markdown sets apart from what is before it, as in `**@x**`.
/// Rather than parse Markdown, this reads more than Claude Code imports.
fn line_imports(line: &str) -> impl Iterator<Item = &str> {
    outside_code(line)
        .into_iter()
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            let (at, _) = word.match_indices('@').find(|&(at, _)| {
                !word[..at].ends_with(char::is_alphanumeric)
                    && word[at + 1..]
                        .starts_with(|c: char| c.is_alphanumeric() || "./~_-".contains(c))
            })?;
            Some(&word[at + 1..])
        })
}

fn imports(text: &str) -> impl Iterator<Item = &str> {
    prose(text).flat_map(line_imports)
}

/// Whether `name`, under `processes/`, is a page: a `.md` file in the folder itself.
fn is_page(name: &str) -> bool {
    name.ends_with(".md") && !name.contains('/')
}

/// The lines under `heading` in `text`, up to the next `## ` heading.
fn section<'a>(text: &'a str, heading: &str) -> Vec<&'a str> {
    prose(text)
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
        let found: Vec<&str> = prose(&text).filter(|l| l.starts_with("## ")).collect();
        if found != HEADINGS {
            faults.push(format!("{name}: CONTEXT.md headings are {found:?}"));
        }
    }
    faults
}

/// The brain packages in the `kinds` of dependency table, for any target, renamed or not.
fn brain_deps(manifest: &toml::Table, kinds: &[&str]) -> Vec<String> {
    let targets = manifest.get("target").and_then(|t| t.as_table());
    let mut out: Vec<String> = std::iter::once(manifest)
        .chain(
            targets
                .into_iter()
                .flat_map(|t| t.values().filter_map(|v| v.as_table())),
        )
        .flat_map(|table| kinds.iter().filter_map(|k| table.get(*k)?.as_table()))
        .flatten()
        .map(|(key, spec)| spec.get("package").and_then(|p| p.as_str()).unwrap_or(key))
        .filter(|name| *name == "brain" || name.starts_with("brain-"))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The brain crates a contract's Inputs names against those its `[dependencies]` names. A crate
/// is named by any `brain-` word, and `brain` itself in backticks. A sentence that says
/// dev-dependency names dev-dependencies instead; it ends at `.`, `?`, `!`, a bullet or a blank
/// line. Such sentences name every other crate that only `[dev-dependencies]` names.
fn input_faults(root: &Path) -> Vec<String> {
    let mut faults = Vec::new();
    for (name, dir) in crates(root) {
        let Some(text) = read(&dir.join("CONTEXT.md")) else {
            continue;
        };
        let (mut named, mut named_dev) = (Vec::new(), Vec::new());
        let inputs = section(&text, "## Inputs")
            .join("\n")
            .replace("\n\n", ". ")
            .replace("\n- ", ". ")
            .replace("\n* ", ". ")
            .replace(['?', '!'], ".")
            .replace(".\n", ". ");
        for sentence in inputs.split(". ") {
            let into = if sentence.to_ascii_lowercase().contains("dev-dependenc") {
                &mut named_dev
            } else {
                &mut named
            };
            into.extend(
                sentence
                    .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                    .map(|w| w.trim_end_matches('-'))
                    .filter(|w| w.starts_with("brain-"))
                    .map(str::to_string),
            );
            if sentence.contains("`brain`") {
                into.push("brain".to_string());
            }
        }
        named.sort();
        named.dedup();
        let manifest: toml::Table = read(&dir.join("Cargo.toml")).unwrap().parse().unwrap();
        let deps = brain_deps(&manifest, &["dependencies", "build-dependencies"]);
        let dev = brain_deps(&manifest, &["dev-dependencies"]);
        for krate in &named_dev {
            if !dev.contains(krate) {
                faults.push(format!("{name}: {krate} is no dev-dependency"));
            }
        }
        for krate in &dev {
            if *krate != name && !deps.contains(krate) && !named_dev.contains(krate) {
                faults.push(format!(
                    "{name}: Inputs do not name the dev-dependency {krate}"
                ));
            }
        }
        if named != deps {
            faults.push(format!(
                "{name}: Inputs name {named:?}, Cargo.toml {deps:?}"
            ));
        }
    }
    faults
}

/// The crates a process's router line lists after its page, sorted; none where the line is not
/// `, loaded with `, whole names in backticks and a full stop.
fn crate_list(line: &str) -> Option<Vec<&str>> {
    let list = line.strip_prefix(", loaded with ")?;
    let mut names: Vec<&str> = list
        .strip_suffix('.')?
        .split(", ")
        .map(|name| name.strip_prefix('`')?.strip_suffix('`'))
        .collect::<Option<_>>()?;
    names.sort();
    Some(names)
}

/// Each crate has one router line, with one pointer, at its own contract. Each process is a page in
/// `processes/` itself, imported by some contract, and its one router line names exactly the crates
/// whose contracts import it. A router line is prose, and reads the same with a bullet or
/// without.
fn router_faults(root: &Path) -> Vec<String> {
    let router = read(&root.join("ARCHITECTURE.md")).unwrap_or_default();
    let bare: Vec<&str> = prose(&router)
        .map(|l| l.strip_prefix("- ").unwrap_or(l))
        .collect();
    let mut faults = Vec::new();
    let mut contracts = Vec::new();
    for (name, dir) in crates(root) {
        let start = format!("`{name}`");
        let own = format!("`crates/{name}/CONTEXT.md`.");
        let lines: Vec<&&str> = bare.iter().filter(|l| l.starts_with(&start)).collect();
        let pointers: Vec<&str> = lines
            .iter()
            .flat_map(|l| l.split("Contract: ").skip(1))
            .collect();
        if lines.len() != 1 || pointers != [own.as_str()] {
            faults.push(format!(
                "{name}: it wants one router line with Contract: {own}"
            ));
        }
        contracts.push((name, read(&dir.join("CONTEXT.md")).unwrap_or_default()));
    }
    for line in &bare {
        let process = line.strip_prefix("`processes/").map(|l| ("processes/", l));
        let pointers = line.split("Contract: `").skip(1).map(|l| ("", l));
        for (folder, rest) in process.into_iter().chain(pointers) {
            let named = format!("{folder}{}", rest.split('`').next().unwrap_or_default());
            let page = folder.is_empty() || named.strip_prefix(folder).is_some_and(is_page);
            if !page || !root.join(&named).is_file() {
                faults.push(format!("the router names {named}, no file or no page"));
            }
        }
    }
    let pages = fs::read_dir(root.join("processes"))
        .map_err(|e| faults.push(format!("processes/ cannot be read: {e}")));
    for entry in pages.into_iter().flatten() {
        let entry = entry.unwrap();
        let file = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            faults.push(format!("processes/{file} is a folder: no page goes in one"));
            continue;
        }
        if !file.ends_with(".md") {
            continue;
        }
        let import = format!("@../../processes/{file}");
        let importers: Vec<&str> = contracts
            .iter()
            .filter(|(_, text)| prose(text).any(|l| l == import))
            .map(|(name, _)| name.as_str())
            .collect();
        if importers.is_empty() {
            faults.push(format!("processes/{file}: no contract imports it"));
        }
        let opening = format!("`processes/{file}`");
        let lines: Vec<&str> = bare
            .iter()
            .filter_map(|l| l.strip_prefix(&opening))
            .collect();
        let listed = match lines[..] {
            [line] => crate_list(line),
            _ => None,
        };
        if listed.as_ref() != Some(&importers) {
            faults.push(format!(
                "processes/{file}: router lines say {lines:?}, imported by {importers:?}"
            ));
        }
    }
    faults
}

/// What a session in each crate loads beyond the root: the router, the crate's contract and every
/// page the contract imports. Claude Code follows an import from any file it loads, so only a
/// contract imports, on a line of its own, once, and only a page of `processes/`: what a session
/// loads is then what the contract lists. An import that names no file is a fault, since it loads
/// nothing.
fn loaded_faults(root: &Path, spanning: &[(&str, &[&str])]) -> Vec<String> {
    let router = read(&root.join("ARCHITECTURE.md")).unwrap_or_default();
    let mut faults: Vec<String> = imports(&router)
        .map(|import| format!("ARCHITECTURE.md imports @{import}"))
        .collect();
    let mut loaded = std::collections::HashMap::new();
    for (name, dir) in crates(root) {
        let contract = read(&dir.join("CONTEXT.md")).unwrap_or_default();
        let mut text = format!("{router}\n{contract}");
        let mut seen = std::collections::HashSet::new();
        for line in prose(&contract) {
            for import in line_imports(line) {
                let page = import.strip_prefix("../../processes/").is_some_and(is_page);
                if !page || line.strip_prefix('@') != Some(import) {
                    faults.push(format!("{name}: @{import} is no line importing a process"));
                }
                if !seen.insert(import) {
                    faults.push(format!("{name}: @{import} is imported twice"));
                }
                match read(&dir.join(import)) {
                    Some(imported) => {
                        faults.extend(
                            imports(&imported)
                                .map(|inner| format!("{name}: @{import} imports @{inner}")),
                        );
                        text.push_str(&format!("\n{imported}"));
                    }
                    None => faults.push(format!("{name}: @{import} names no file")),
                }
            }
        }
        loaded.insert(name, text);
    }
    for (opening, crates) in spanning {
        for krate in *crates {
            let text = loaded.get(*krate).map(String::as_str).unwrap_or_default();
            if !text.lines().any(|l| l.starts_with(opening)) {
                faults.push(format!("{krate}: does not load {opening}"));
            }
        }
    }
    faults
}

fn size_faults(root: &Path) -> Vec<String> {
    let len = |p: &Path| fs::metadata(p).map(|m| m.len() as usize).unwrap_or(0);
    let mut faults = Vec::new();
    let router = len(&root.join("ARCHITECTURE.md"));
    if router > ROUTER_MAX {
        faults.push(format!("ARCHITECTURE.md is {router} bytes"));
    }
    for (name, dir) in crates(root) {
        let text = read(&dir.join("CONTEXT.md")).unwrap_or_default();
        let contract =
            len(&dir.join("CONTEXT.md")) + imports(&text).map(|i| len(&dir.join(i))).sum::<usize>();
        if contract > CONTRACT_MAX {
            faults.push(format!(
                "{name}: CONTEXT.md and its imports are {contract} bytes"
            ));
        }
    }
    faults
}

/// The router keeps what every crate needs, and the root `CLAUDE.md`, which every session loads,
/// imports it and nothing else. A kept text may run over the lines of its paragraph, so each
/// paragraph's lines are joined first.
fn kept_faults(root: &Path) -> Vec<String> {
    let router = read(&root.join("ARCHITECTURE.md")).unwrap_or_default();
    let paragraphs: Vec<String> = router
        .split("\n\n")
        .map(|p| p.lines().collect::<Vec<_>>().join(" "))
        .collect();
    let mut faults: Vec<String> = KEPT
        .iter()
        .filter(|kept| !paragraphs.iter().any(|p| p.contains(*kept)))
        .map(|kept| format!("router lost: {}", &kept[..40]))
        .collect();
    let claude = read(&root.join("CLAUDE.md")).unwrap_or_default();
    let importing: Vec<&str> = prose(&claude)
        .filter(|l| line_imports(l).next().is_some())
        .collect();
    if importing != ["@ARCHITECTURE.md"] {
        faults.push(format!(
            "CLAUDE.md's one import is the line @ARCHITECTURE.md, not {importing:?}"
        ));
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
        (
            "brain-a",
            "brain-b = { path = \"../brain-b\" }\n",
            "`brain-b`.",
        ),
        ("brain-b", "", "No brain crate."),
    ] {
        put(
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{deps}"),
        );
        put(&format!("crates/{name}/CLAUDE.md"), "@CONTEXT.md\n");
        put(
            &format!("crates/{name}/CONTEXT.md"),
            &format!(
                "# {name}\n\n## Inputs\n\n{inputs}\n\n## Process\n\n@../../processes/shared.md\n\n## Outputs\n\nx\n\n## Check\n\nx\n"
            ),
        );
    }
    put(
        "ARCHITECTURE.md",
        &format!(
            "# Architecture\n\n{}\n\n{}\n\n- `brain-a`: a. Contract: `crates/brain-a/CONTEXT.md`.\n- `brain-b`: b. Contract: `crates/brain-b/CONTEXT.md`.\n\n`processes/shared.md`, loaded with `brain-a`, `brain-b`.\n",
            KEPT[0], KEPT[1]
        ),
    );
    put("processes/shared.md", "Shared rule x.\n");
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
        let text = read(&p).unwrap().replace(
            "[dependencies]\n",
            "[dependencies]\nbrain-d = { path = \"../brain-d\" }\n",
        );
        fs::write(p, text).unwrap()
    });
    holds(input_faults, |root| {
        let p = root.join("crates/brain-b/Cargo.toml");
        let text = read(&p).unwrap()
            + "\n[target.'cfg(unix)'.dependencies]\nbrain-d = { path = \"../brain-d\" }\n";
        fs::write(p, text).unwrap()
    });
    holds(input_faults, |root| {
        let p = root.join("crates/brain-b/Cargo.toml");
        let text =
            read(&p).unwrap() + "\n[build-dependencies]\nbrain-d = { path = \"../brain-d\" }\n";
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
    holds(router_faults, |root| {
        fs::write(root.join("processes/other.md"), "Other rule.\n").unwrap()
    });
}

fn edit(path: PathBuf, from: &str, to: &str) {
    let text = read(&path).unwrap();
    assert!(text.contains(from), "{from}");
    fs::write(path, text.replace(from, to)).unwrap();
}

#[test]
fn a_process_no_contract_imports_is_a_fault() {
    holds(router_faults, |root| {
        fs::write(root.join("processes/other.md"), "Other rule.\n").unwrap();
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p).unwrap() + "\n`processes/other.md`, loaded with .\n";
        fs::write(p, text).unwrap()
    });
}

#[test]
fn the_router_says_which_crates_load_each_process() {
    holds(router_faults, |root| {
        edit(
            root.join("ARCHITECTURE.md"),
            "loaded with `brain-a`, `brain-b`.",
            "loaded with `brain-a`.",
        )
    });
    holds(router_faults, |root| {
        edit(
            root.join("crates/brain-b/CONTEXT.md"),
            "@../../processes/shared.md\n",
            "",
        )
    });
}

#[test]
fn each_crates_router_line_points_at_its_own_contract() {
    holds(router_faults, |root| {
        let p = root.join("ARCHITECTURE.md");
        edit(p.clone(), "`crates/brain-a/", "`crates/brain-x/");
        edit(p.clone(), "`crates/brain-b/", "`crates/brain-a/");
        edit(p, "`crates/brain-x/", "`crates/brain-b/");
    });
}

#[test]
fn a_router_line_that_names_no_file_is_a_fault() {
    for line in [
        "`processes/gone.md`, loaded with `brain-a`.",
        "- `brain-gone`: gone. Contract: `crates/brain-gone/CONTEXT.md`.",
        "- `processes/gone.md`, loaded with `brain-a`.",
    ] {
        holds(router_faults, |root| {
            let p = root.join("ARCHITECTURE.md");
            let router = fs::read_to_string(&p).unwrap();
            fs::write(p, format!("{router}\n{line}\n")).unwrap();
        });
    }
}

#[test]
fn an_input_named_without_backticks_counts() {
    holds(input_faults, |root| {
        edit(
            root.join("crates/brain-b/CONTEXT.md"),
            "No brain crate.",
            "No brain crate. It also uses brain-d.",
        )
    });
    holds(input_faults, |root| {
        edit(
            root.join("crates/brain-b/CONTEXT.md"),
            "No brain crate.",
            "No brain crate. Its tests use brain-d, a dev-dependency.",
        )
    });
}

#[test]
fn each_crate_loads_the_processes_it_enforces() {
    assert_eq!(loaded_faults(&repo(), &SPANNING), Vec::<String>::new());
    let shared: [(&str, &[&str]); 1] = [("Shared rule", &["brain-a", "brain-b"])];
    for plant in [
        |p: &str| p.replace("@../../processes/shared.md\n", ""),
        |p: &str| format!("{p}\n@../../processes/gone.md\n"),
    ] {
        let dir = fixture();
        assert_eq!(loaded_faults(dir.path(), &shared), Vec::<String>::new());
        let c = dir.path().join("crates/brain-b/CONTEXT.md");
        fs::write(&c, plant(&read(&c).unwrap())).unwrap();
        assert_ne!(loaded_faults(dir.path(), &shared), Vec::<String>::new());
    }
}

#[test]
fn the_architecture_router_and_each_contract_stay_small() {
    holds(size_faults, |root| {
        fs::write(
            root.join("crates/brain-a/CONTEXT.md"),
            "x".repeat(CONTRACT_MAX + 1),
        )
        .unwrap()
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
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p)
            .unwrap()
            .replace(" GitHub's copy has been gone since November 2026.", "");
        fs::write(p, text).unwrap()
    });
    holds(kept_faults, |root| {
        fs::write(
            root.join("CLAUDE.md"),
            "How the code fits together: `ARCHITECTURE.md`.\n",
        )
        .unwrap()
    });
}

#[test]
fn a_kept_paragraph_may_be_one_sentence_per_line_and_no_more() {
    for (between, kept) in [("\n", true), ("\n\n", false)] {
        let dir = fixture();
        edit(
            dir.path().join("ARCHITECTURE.md"),
            KEPT[1],
            &KEPT[1].replace(". ", &format!(".{between}")),
        );
        assert_eq!(kept_faults(dir.path()).is_empty(), kept, "{between:?}");
    }
}

#[test]
fn a_second_router_line_for_a_process_is_checked_too() {
    holds(router_faults, |root| {
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p).unwrap() + "\n`processes/shared.md`, loaded with `brain-a`.\n";
        fs::write(p, text).unwrap()
    });
    holds(router_faults, |root| {
        edit(
            root.join("ARCHITECTURE.md"),
            "loaded with `brain-a`, `brain-b`.",
            "loaded with `brain-a`.\n\n`processes/shared.md`, loaded with `brain-b`.",
        )
    });
    holds(router_faults, |root| {
        let p = root.join("ARCHITECTURE.md");
        let text = read(&p).unwrap() + "\n- `processes/shared.md`, loaded with `brain-a`.\n";
        fs::write(p, text).unwrap()
    });
}

#[test]
fn a_file_that_is_no_page_in_processes_is_left_alone() {
    let dir = fixture();
    fs::write(dir.path().join("processes/.DS_Store"), "x").unwrap();
    assert_eq!(router_faults(dir.path()), Vec::<String>::new());
}

#[test]
fn a_folder_in_processes_is_a_fault() {
    holds(router_faults, |root| {
        fs::create_dir(root.join("processes/sub")).unwrap();
        fs::write(root.join("processes/sub/other.md"), "Other rule.\n").unwrap();
    });
}

#[test]
fn what_a_contract_imports_counts_toward_its_size() {
    holds(size_faults, |root| {
        fs::write(root.join("processes/shared.md"), "x".repeat(CONTRACT_MAX)).unwrap()
    });
}

#[test]
fn inputs_are_read_from_every_manifest_table_and_paragraph() {
    let dep = "{ path = \"../brain-d\" }";
    let unix = "[target.'cfg(unix)'";
    for (manifest, inputs) in [
        (
            format!("[dependencies]\nbrain-d = {dep}\n\n[build-dependencies]\nbrain-d = {dep}\n"),
            "It builds on brain-d.",
        ),
        (
            format!("[dependencies]\nbrain-d = {dep}\n\n[dev-dependencies]\nbrain-c = {dep}\n"),
            "It builds on brain-d.\n\nIts tests use brain-c, a dev-dependency.",
        ),
        (
            format!("{unix}.dev-dependencies]\nbrain-c = {dep}\n"),
            "No brain crate. Its tests use brain-c, a dev-dependency.",
        ),
        (
            "[dependencies]\nd = { package = \"brain-d\", path = \"../brain-d\" }\n".to_string(),
            "It builds on brain-d.",
        ),
        (
            "[dependencies]\nbrain = { path = \"../brain\" }\n".to_string(),
            "It builds on `brain`.",
        ),
        (
            format!("[dependencies]\nbrain-d2 = {dep}\n"),
            "It builds on brain-d2.",
        ),
        (
            format!("[dev-dependencies]\nbrain-c = {dep}\n"),
            "No brain crate. Dev-dependencies: brain-c.",
        ),
        (
            "[dependencies]\nbrainfuck = \"1\"\n".to_string(),
            "No brain crate.",
        ),
        (
            "[dev-dependencies]\nbrain-b = { path = \".\" }\n".to_string(),
            "No brain crate.",
        ),
        (
            format!("[dependencies]\nbrain-d = {dep}\n\n[dev-dependencies]\nbrain-d = {dep}\n"),
            "It builds on brain-d.",
        ),
    ] {
        let dir = fixture();
        let krate = dir.path().join("crates/brain-b");
        fs::write(
            krate.join("Cargo.toml"),
            format!("[package]\nname = \"brain-b\"\n\n{manifest}"),
        )
        .unwrap();
        edit(krate.join("CONTEXT.md"), "No brain crate.", inputs);
        assert_eq!(input_faults(dir.path()), Vec::<String>::new(), "{manifest}");
    }
}

#[test]
fn a_fenced_example_is_no_heading_and_no_import() {
    for (fence, inside) in [
        ("```", "~~~"),
        ("```", "```rust"),
        ("~~~", "```"),
        ("````", "```"),
        ("```", "    ```"),
    ] {
        let dir = fixture();
        edit(
            dir.path().join("crates/brain-b/CONTEXT.md"),
            "## Outputs\n\nx\n",
            &format!(
                "## Outputs\n\n---\n\n{fence} @gone.md\n{inside}\n## Not a heading\n@gone.md\n{fence}\n\nx\n"
            ),
        );
        let shared: [(&str, &[&str]); 1] = [("Shared rule", &["brain-a", "brain-b"])];
        assert_eq!(contract_faults(dir.path()), Vec::<String>::new(), "{fence}");
        assert_eq!(
            loaded_faults(dir.path(), &shared),
            Vec::<String>::new(),
            "{fence}"
        );
    }
    holds(router_faults, |root| {
        edit(
            root.join("crates/brain-b/CONTEXT.md"),
            "@../../processes/shared.md",
            "```\n@../../processes/shared.md\n```",
        )
    });
    for text in ["```x``` is the flag", "~~~ `md`\n## Not a heading\n~~~"] {
        let dir = fixture();
        edit(
            dir.path().join("crates/brain-b/CONTEXT.md"),
            "## Outputs\n\nx\n",
            &format!("## Outputs\n\n{text}\n\nx\n"),
        );
        assert_eq!(contract_faults(dir.path()), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn only_a_contract_imports_and_only_a_page_of_processes() {
    let shared: [(&str, &[&str]); 1] = [("Shared rule", &["brain-a", "brain-b"])];
    let planted = |file: &str, line: &str| {
        let dir = fixture();
        fs::write(dir.path().join("README.md"), "x\n").unwrap();
        fs::write(dir.path().join("processes/more.txt"), "x\n").unwrap();
        fs::write(dir.path().join("processes/more.md"), "x\n").unwrap();
        fs::write(dir.path().join("crates/brain-b/more.md"), "x\n").unwrap();
        let p = dir.path().join(file);
        fs::write(&p, format!("{}\n{line}\n", read(&p).unwrap())).unwrap();
        loaded_faults(dir.path(), &shared)
    };
    let refused = [
        ("processes/shared.md", "@../README.md"),
        ("processes/shared.md", "See @../README.md for more."),
        ("ARCHITECTURE.md", "@README.md"),
        ("crates/brain-b/CONTEXT.md", "@../../README.md"),
        ("crates/brain-b/CONTEXT.md", "@more.md"),
        (
            "crates/brain-b/CONTEXT.md",
            "See @../../processes/more.md for more.",
        ),
        ("crates/brain-b/CONTEXT.md", "@../../processes/../README.md"),
        ("crates/brain-b/CONTEXT.md", "@../../processes/more.txt"),
        (
            "crates/brain-b/CONTEXT.md",
            "See @../../README.md for more.",
        ),
        ("processes/shared.md", "A lone ` and then @../README.md"),
        ("processes/shared.md", "**@../README.md**"),
        ("processes/shared.md", "*@../README.md*"),
        ("processes/shared.md", "_@../README.md_"),
        ("processes/shared.md", "[@../README.md](x.md)"),
        ("processes/shared.md", "<b>@../README.md</b>"),
        ("processes/shared.md", "**a**@../README.md"),
        ("processes/shared.md", "(@../README.md)"),
        ("processes/shared.md", "\"@\"**@../README.md**"),
        ("processes/shared.md", "    ```\n@../README.md"),
        ("processes/shared.md", "\t```\n@../README.md"),
        ("processes/shared.md", "  ```\n  x\n     ```\n@../README.md"),
        ("processes/shared.md", "  ```\n  x\n\t```\n@../README.md"),
        ("processes/shared.md", "  ```\n  x\n  \t ```\n@../README.md"),
        ("processes/shared.md", "- ```\n  x\n  ```\n@../README.md"),
        ("processes/shared.md", "1. ~~~\n   x\n   ~~~\n@../README.md"),
        ("processes/shared.md", "- ```\n  x\n@../README.md"),
        ("processes/shared.md", "- ```\n\n  x\n  ```\n@../README.md"),
        ("processes/shared.md", "* ```\n  x\n  ```\n@../README.md"),
        ("processes/shared.md", "+ ```\n  x\n  ```\n@../README.md"),
        ("processes/shared.md", "1) ```\n   x\n   ```\n@../README.md"),
        ("processes/shared.md", "```\n- ```\n```\n@../README.md"),
        ("processes/shared.md", "- a\n\n  ```\n  x\n@../README.md"),
        (
            "processes/shared.md",
            "- a\n  - b\n\n  ```\n  x\n@../README.md",
        ),
        (
            "processes/shared.md",
            "- a\n  - ```\n    x\n  @../README.md",
        ),
        (
            "processes/shared.md",
            "- a\n\nb\n\n  ```\nx\n  ```\n  @../README.md",
        ),
        (
            "processes/shared.md",
            "- \n\n  ```\nx\n  ```\n  @../README.md",
        ),
        (
            "processes/shared.md",
            "* * *\n\n  ```\nx\n  ```\n  @../README.md",
        ),
        (
            "processes/shared.md",
            "- - -\n\n  ```\nx\n  ```\n  @../README.md",
        ),
        ("ARCHITECTURE.md", "**@README.md**"),
        ("crates/brain-b/CONTEXT.md", "@../../processes/shared.md"),
        (
            "crates/brain-b/CONTEXT.md",
            "See @../../processes/shared.md for more.",
        ),
    ];
    let let_by: Vec<_> = refused
        .iter()
        .filter(|(file, line)| planted(file, line).is_empty())
        .collect();
    assert_eq!(let_by, Vec::<&(&str, &str)>::new());
    let mut faults = Vec::new();
    for file in ["processes/shared.md", "crates/brain-b/CONTEXT.md"] {
        for line in [
            "Run `npm i @scope/name`, and mail goes to a@b.example.",
            "Write ``@name`` for one.",
            "Or ``a ` @name`` for two.",
            "Or ``a ``` @name`` for three.",
            "Meet @ noon.",
            "The \"@\" sign (@).",
            "  ```\n@../README.md\n  ```",
            "-```\n ```\n@../README.md\n ```",
            "- a\n\n  ```\n\n  @../README.md\n  ```",
        ] {
            faults.extend(planted(file, line));
        }
    }
    assert_eq!(faults, Vec::<String>::new());
}

#[test]
fn a_processes_folder_that_cannot_be_read_is_a_fault() {
    holds(router_faults, |root| {
        fs::remove_dir_all(root.join("processes")).unwrap();
        edit(
            root.join("ARCHITECTURE.md"),
            "`processes/shared.md`, loaded with `brain-a`, `brain-b`.\n",
            "",
        );
    });
}

fn append(path: PathBuf, line: &str) {
    let text = read(&path).unwrap();
    fs::write(path, format!("{text}\n{line}\n")).unwrap();
}

#[test]
fn a_crate_has_one_router_line() {
    for line in [
        "- `brain-a`: again. Contract: `crates/brain-a/CONTEXT.md`.",
        "- `brain-a`: again.",
    ] {
        holds(router_faults, |root| {
            append(root.join("ARCHITECTURE.md"), line)
        });
    }
}

#[test]
fn every_contract_pointer_on_a_line_is_checked() {
    for second in ["crates/brain-b", "crates/brain-gone"] {
        holds(router_faults, |root| {
            edit(
                root.join("ARCHITECTURE.md"),
                "`crates/brain-a/CONTEXT.md`.",
                &format!("`crates/brain-a/CONTEXT.md`. Contract: `{second}/CONTEXT.md`."),
            )
        });
    }
    holds(router_faults, |root| {
        append(
            root.join("ARCHITECTURE.md"),
            "More. Contract: `CLAUDE.md`, Contract: `crates/brain-gone/CONTEXT.md`.",
        )
    });
}

#[test]
fn a_second_process_line_that_is_malformed_is_a_fault() {
    for line in [
        "`processes/shared.md` loaded with `brain-a`.",
        "- `processes/shared.md`, read by `brain-a`.",
    ] {
        holds(router_faults, |root| {
            append(root.join("ARCHITECTURE.md"), line)
        });
    }
}

#[test]
fn a_process_line_lists_whole_crate_names_only() {
    for list in [
        "loaded with `brain-a`, `brain-b.",
        "loaded with `brain-a` `brain-b`.",
        "loaded with `brain-a`, `brain-b`",
        "read by `brain-a`, `brain-b`.",
    ] {
        holds(router_faults, |root| {
            edit(
                root.join("ARCHITECTURE.md"),
                "loaded with `brain-a`, `brain-b`.",
                list,
            )
        });
    }
}

#[test]
fn a_sentence_of_inputs_ends_at_a_mark_a_bullet_or_a_blank_line() {
    let both = "[dependencies]\nbrain-d = { path = \"../brain-d\" }\n\n[dev-dependencies]\nbrain-c = { path = \"../brain-c\" }\n";
    let one = "[dependencies]\nbrain-d = { path = \"../brain-d\" }\n";
    let tests = "Its tests use brain-c, a dev-dependency.";
    let mut faults = Vec::new();
    for (manifest, inputs) in [
        (both, format!("- It builds on brain-d\n- {tests}")),
        (both, format!("* It builds on brain-d\n* {tests}")),
        (both, format!("It builds on brain-d\n\n{tests}")),
        (both, format!("Does it build on brain-d? {tests}")),
        (both, format!("It builds on brain-d!\n{tests}")),
        (one, "It builds on brain-d- and no other.".to_string()),
        (
            "",
            "No brain crate, and none as `brain-<name>`.".to_string(),
        ),
    ] {
        let dir = fixture();
        let krate = dir.path().join("crates/brain-b");
        fs::write(
            krate.join("Cargo.toml"),
            format!("[package]\nname = \"brain-b\"\n\n{manifest}"),
        )
        .unwrap();
        edit(krate.join("CONTEXT.md"), "No brain crate.", &inputs);
        faults.extend(
            input_faults(dir.path())
                .into_iter()
                .map(|f| format!("{inputs:?}: {f}")),
        );
    }
    assert_eq!(faults, Vec::<String>::new());
}

#[test]
fn the_root_claude_md_imports_the_router_and_nothing_else() {
    let line = "@ARCHITECTURE.md\n";
    let let_by: Vec<String> = [
        format!("{line}\n@processes/shared.md\n"),
        format!("{line}\n@gone.md\n"),
        format!("{line}\nSee @processes/shared.md.\n"),
        format!("{line}{line}"),
        format!("```\n{line}```\n"),
    ]
    .into_iter()
    .filter(|claude| {
        let dir = fixture();
        fs::write(dir.path().join("CLAUDE.md"), claude).unwrap();
        kept_faults(dir.path()).is_empty()
    })
    .collect();
    assert_eq!(let_by, Vec::<String>::new());
}

#[test]
fn a_router_line_is_prose_ends_at_its_pointer_and_names_a_page() {
    let own = "`crates/brain-a/CONTEXT.md`.";
    let line = format!("- `brain-a`: a. Contract: {own}");
    let glued = [
        "`crates/brain-a/CONTEXT.md`extra.",
        "`crates/brain-a/CONTEXT.md`.extra",
        "`crates/brain-a/CONTEXT.md`",
    ];
    let mut plants = vec![(line.as_str(), format!("```\n{line}\n```"))];
    plants.extend(glued.map(|to| (own, to.to_string())));
    for page in ["processes/notes.txt", "processes/../CLAUDE.md"] {
        plants.push((
            "# Architecture\n",
            format!("# Architecture\n\n`{page}`, loaded with `brain-a`.\n"),
        ));
    }
    let let_by: Vec<String> = plants
        .into_iter()
        .filter(|(from, to)| {
            let dir = fixture();
            fs::write(dir.path().join("processes/notes.txt"), "x\n").unwrap();
            assert_eq!(router_faults(dir.path()), Vec::<String>::new());
            edit(dir.path().join("ARCHITECTURE.md"), from, to);
            router_faults(dir.path()).is_empty()
        })
        .map(|(_, to)| to)
        .collect();
    assert_eq!(let_by, Vec::<String>::new());
}

#[test]
fn a_dev_dependency_of_a_brain_crate_is_named() {
    holds(input_faults, |root| {
        let p = root.join("crates/brain-b/Cargo.toml");
        let text =
            read(&p).unwrap() + "\n[dev-dependencies]\nbrain-c = { path = \"../brain-c\" }\n";
        fs::write(p, text).unwrap()
    });
}
