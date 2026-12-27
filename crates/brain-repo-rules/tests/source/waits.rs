//! No arbitrary waits in test code. Every pause, timed receive, time limit and poll loop in the
//! tests of every language here is found and compared with `waits.toml`, which may only shrink. The
//! waits of the pull requests that were open when the check came are listed apart, by number, and
//! come in with that pull request alone.
//! The plants below spell a wait with `@` in its name, so this file holds none itself.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use regex::Regex;

use super::root;

const LIST: &str = "crates/brain-repo-rules/waits.toml";

const WHAT_TO_DO: &str = "Do not wait a fixed time in a test.
  - A test about time uses a clock it controls: brain_platform::clock::FixedClock or another passed-in clock, tokio's start_paused and advance, node:test's mock.timers.
  - A test that waits for something waits for the event itself: a channel's recv, a join, a child's exit, a line it prints. The runner ends a test that hangs.
  - How fast something is belongs in a benchmark.
crates/brain-repo-rules/waits.toml lists the waits that are left. It may only shrink, and what it lists under a pull request's number comes in with that one alone.";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Lang {
    Rust,
    Node,
    Shell,
    Swift,
    Python,
    PowerShell,
}

/// How a wait spends its time.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// All of its time, every run.
    Pause,
    /// Up to its time, less when the event comes.
    Limit,
    /// As many rounds as it takes, with nothing that wakes it.
    Poll,
}

struct Detector {
    name: &'static str,
    lang: Lang,
    kind: Kind,
    /// Its first group is the wait.
    pattern: &'static str,
}

const fn detector(name: &'static str, lang: Lang, kind: Kind, pattern: &'static str) -> Detector {
    Detector {
        name,
        lang,
        kind,
        pattern,
    }
}

/// Read against code whose comments and strings are blanked. Shell and PowerShell keep their
/// strings, which are often commands.
const DETECTORS: &[Detector] = &[
    detector(
        "rust sleep",
        Lang::Rust,
        Kind::Pause,
        r"(?:^|[^\w.:])((?:\w+::)*sleep(?:_ms|_until)?)\b",
    ),
    detector(
        "rust park",
        Lang::Rust,
        Kind::Pause,
        r"\b(park_timeout(?:_ms)?)\s*\(",
    ),
    detector(
        "rust timed receive",
        Lang::Rust,
        Kind::Limit,
        r"\.(recv_timeout|recv_deadline|wait_timeout(?:_ms|_while)?)\s*\(",
    ),
    detector(
        "rust time limit",
        Lang::Rust,
        Kind::Limit,
        r"[.:]((?:busy_|connect_|method_|set_read_|set_write_)?timeout)\s*\(",
    ),
    detector(
        "rust tokio timer",
        Lang::Rust,
        Kind::Limit,
        r"\b(time::(?:timeout_at|interval|interval_at))\s*\(",
    ),
    detector(
        "rust yield",
        Lang::Rust,
        Kind::Poll,
        r"\b(yield_now|spin_loop)\s*\(",
    ),
    detector(
        "node timer",
        Lang::Node,
        Kind::Pause,
        r"\b(setTimeout|setInterval)\s*[()]",
    ),
    detector(
        "node blocking wait",
        Lang::Node,
        Kind::Pause,
        r"\b(Atomics\.wait(?:Async)?|scheduler\.wait|waitForTimeout)\s*\(",
    ),
    detector(
        "node time limit",
        Lang::Node,
        Kind::Limit,
        r"(?:\b(AbortSignal\.timeout)\s*\(|[{,]\s*(timeout)\s*:)",
    ),
    detector(
        "shell sleep",
        Lang::Shell,
        Kind::Pause,
        r#"(?m)(?:^|[;&|({`'"!]|\b(?:do|then|else|exec|command|nohup|if|elif|while|until|run:)\s)\s*(?:\w+=[^\s;&|]*\s+)*(?:/[\w./]*/)?(u?sleep)\s+["']?[\d.${]"#,
    ),
    detector(
        "shell time limit",
        Lang::Shell,
        Kind::Limit,
        r#"(?m)(?:^|[;&|({`'"]|\b(?:do|then|else|exec|if|while|until|command|run:)\s)\s*(g?timeout\s+(?:-\S+\s+)*["']?[\d.$]|read\s+(?:-\w+\s+)*-\w*t\s*[\d.$])"#,
    ),
    detector(
        "shell empty loop",
        Lang::Shell,
        Kind::Poll,
        r"\b(?:while|until)\b[^\n]*?[;\n]\s*(do\s+(?::|true)\s*;?\s*done)\b",
    ),
    detector(
        "swift sleep",
        Lang::Swift,
        Kind::Pause,
        r"(?:^|[^\w.])((?:Task|Thread|ContinuousClock\(\)|SuspendingClock\(\))\s*\.\s*sleep|u?sleep|nanosleep)\s*\(",
    ),
    detector(
        "swift timer",
        Lang::Swift,
        Kind::Pause,
        r"\b(asyncAfter|Timer\s*\.\s*scheduledTimer|Timer\s*\.\s*publish|Timer|makeTimerSource)\s*\(",
    ),
    detector(
        "swift time limit",
        Lang::Swift,
        Kind::Limit,
        r"(?:[(,]\s*(timeout|timeoutInterval)\s*:\s*[\d.a-z]|\b((?:run|wait)\(until)\s*:)",
    ),
    detector(
        "swift yield",
        Lang::Swift,
        Kind::Poll,
        r"\b(Task\s*\.\s*yield)\s*\(",
    ),
    detector(
        "python sleep",
        Lang::Python,
        Kind::Pause,
        r"\b((?:time|asyncio|trio|anyio|gevent)\.sleep)\b",
    ),
    detector(
        "python time limit",
        Lang::Python,
        Kind::Limit,
        r"(?:[(,]\s*(timeout)\s*=|\.(wait)\(\s*[^)\s]|\.(join|result|settimeout|poll)\(\s*[\d.]|\b(select\.select)\([^()]*,[^()]*,[^()]*,)",
    ),
    detector(
        "python timer",
        Lang::Python,
        Kind::Pause,
        r"\b(threading\.Timer|call_later|call_at|signal\.alarm|signal\.setitimer)\s*\(",
    ),
    detector(
        "powershell sleep",
        Lang::PowerShell,
        Kind::Pause,
        r"(?i)(Start-Sleep\b|\[(?:System\.)?Threading\.Thread\]::Sleep)",
    ),
    detector(
        "powershell time limit",
        Lang::PowerShell,
        Kind::Limit,
        r"(?i)(\s-Timeout(?:Sec|Seconds)?\s+[\d$]|\.Wait(?:ForExit|One)\(\s*[\d$])",
    ),
];

/// The names of the detectors that read a loop, and the one that follows a time handed to a helper.
const RUST_POLL: &str = "rust poll loop";
const NODE_POLL: &str = "node poll loop";
const SWIFT_POLL: &str = "swift poll loop";
const PYTHON_POLL: &str = "python poll loop";
const POWERSHELL_POLL: &str = "powershell poll loop";
const HELPER: &str = "rust time handed to a helper";
/// A `sleep` command started from a list of words, or code of another language in a string.
const ARGUMENT: &str = "sleep as an argument";
const STRUCTURAL: &[&str] = &[
    RUST_POLL,
    NODE_POLL,
    SWIFT_POLL,
    PYTHON_POLL,
    POWERSHELL_POLL,
    HELPER,
    ARGUMENT,
];

#[derive(Clone, Debug)]
struct Wait {
    path: String,
    line: usize,
    /// The function it is in, or the step in a workflow; `top` outside both.
    place: String,
    lang: Lang,
    kind: Kind,
    detector: &'static str,
    /// The time it names, where that can be read.
    seconds: Option<f64>,
    at: usize,
    argument: String,
}

struct Code {
    path: String,
    lang: Lang,
    text: String,
    /// `text` with comments and strings blanked, byte for byte.
    code: String,
    /// Each string and where its content starts.
    strings: Vec<(usize, String)>,
    /// The parts that are test code.
    test: Vec<std::ops::Range<usize>>,
}

/// A function: its name, where it is named, and its whole span.
type Function = (String, usize, std::ops::Range<usize>);

/// `pattern`, built once: the scan asks for the same few at every line.
fn regex(pattern: &str) -> &'static Regex {
    static BUILT: Mutex<BTreeMap<String, &'static Regex>> = Mutex::new(BTreeMap::new());
    let mut built = BUILT.lock().unwrap();
    if let Some(known) = built.get(pattern) {
        return known;
    }
    let new = Box::leak(Box::new(Regex::new(pattern).unwrap()));
    built.insert(pattern.into(), new);
    new
}

fn lang(path: &str, text: &str) -> Option<Lang> {
    let name = path.rsplit('/').next().unwrap();
    match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("rs") => Some(Lang::Rust),
        Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx") => Some(Lang::Node),
        Some("sh" | "bash" | "zsh" | "bats" | "yml" | "yaml") => Some(Lang::Shell),
        Some("swift") => Some(Lang::Swift),
        Some("py") => Some(Lang::Python),
        Some("ps1" | "psm1") => Some(Lang::PowerShell),
        _ => {
            let first = text.lines().next().filter(|l| l.starts_with("#!"))?;
            if first.contains("python") {
                Some(Lang::Python)
            } else if first.contains("node") {
                Some(Lang::Node)
            } else {
                first.contains("sh").then_some(Lang::Shell)
            }
        }
    }
}

/// Files that hold data, whatever folder they are in.
const DATA: &[&str] = &[
    "csv", "json", "jsonl", "lock", "md", "plist", "png", "sql", "toml", "txt", "xml",
];

/// Whether all of the file is test code, by its name: tests, their helpers and fixtures, the
/// proofs run by hand against a real brain, and the workflow that runs the tests. A benchmark is
/// none: how long something takes is what it is for.
fn is_test_path(path: &str) -> bool {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    folders.split('/').any(|f| {
        matches!(f, "tests" | "test" | "__tests__" | "fixtures" | "fuzz") || f.ends_with("Tests")
    }) || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("_test.")
        || name.contains("-e2e.")
        || name.starts_with("test_")
        || name.starts_with("conftest.")
        || matches!(name, "push-wake.py" | "upgrade-check.sh" | "ci.yml")
}

/// `text` with its comments and strings blanked, and the strings.
fn mask(lang: Lang, text: &str) -> (String, Vec<(usize, String)>) {
    let b = text.as_bytes();
    let mut out = b.to_vec();
    let mut strings = Vec::new();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for c in &mut out[from..to.min(b.len())] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    if matches!(lang, Lang::Shell | Lang::PowerShell) {
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let mut quote = None;
            let mut before = b' ';
            for (i, c) in line.bytes().enumerate() {
                match (quote, c) {
                    (None, b'#') if before.is_ascii_whitespace() || before == b';' => {
                        blank(&mut out, at + i, at + line.len());
                        break;
                    }
                    (None, b'"' | b'\'') => quote = Some(c),
                    (Some(q), c) if c == q => quote = None,
                    _ => {}
                }
                before = c;
            }
            at += line.len();
        }
        return (String::from_utf8(out).unwrap(), strings);
    }
    let find = |from: usize, what: &str| {
        text.as_bytes()[from.min(b.len())..]
            .windows(what.len())
            .position(|w| w == what.as_bytes())
            .map_or(b.len(), |p| from + p)
    };
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut i = 0;
    // The last byte of code that is no space, by which a `/` in JavaScript starts a pattern or divides.
    let mut last = b' ';
    while i < b.len() {
        let rest = &b[i..];
        let line_comment = if lang == Lang::Python { "#" } else { "//" };
        if rest.starts_with(line_comment.as_bytes()) {
            let end = find(i, "\n");
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        if lang != Lang::Python && rest.starts_with(b"/*") {
            let mut depth = 1;
            let mut end = i + 2;
            while end < b.len() && depth > 0 {
                if b[end..].starts_with(b"*/") {
                    depth -= 1;
                    end += 2;
                } else if lang != Lang::Node && b[end..].starts_with(b"/*") {
                    depth += 1;
                    end += 2;
                } else {
                    end += 1;
                }
            }
            blank(&mut out, i, end);
            i = end;
            continue;
        }
        // The string that starts here: where its content starts, what ends it, and whether `\` escapes.
        let string = match lang {
            Lang::Rust | Lang::Swift => {
                let raw = lang == Lang::Swift
                    || (i > 0
                        && b[i - 1] == b'r'
                        && (i < 2 || !word(b[i - 2]) || b[i - 2] == b'b'));
                let hashes = rest.iter().take_while(|c| **c == b'#').count();
                if rest[0] == b'"' || (raw && hashes > 0 && rest.get(hashes) == Some(&b'"')) {
                    let quote = if lang == Lang::Swift && rest[hashes..].starts_with(b"\"\"\"") {
                        "\"\"\""
                    } else {
                        "\""
                    };
                    let escapes = hashes == 0 && (lang == Lang::Swift || !raw);
                    Some((
                        i + hashes + quote.len(),
                        format!("{quote}{}", "#".repeat(hashes)),
                        escapes,
                    ))
                } else {
                    None
                }
            }
            Lang::Python => ["\"\"\"", "'''", "\"", "'"]
                .iter()
                .find(|q| rest.starts_with(q.as_bytes()))
                .map(|q| (i + q.len(), q.to_string(), true)),
            _ => match rest[0] {
                c @ (b'"' | b'\'' | b'`') => Some((i + 1, (c as char).to_string(), true)),
                b'/' if !word(last) && !matches!(last, b')' | b']') => {
                    Some((i + 1, "/".into(), true))
                }
                _ => None,
            },
        };
        if let Some((start, close, escapes)) = string {
            let mut end = start;
            while end < b.len() && !b[end..].starts_with(close.as_bytes()) {
                end += if escapes && b[end] == b'\\' { 2 } else { 1 };
            }
            let end = end.min(b.len());
            strings.push((start, text[start..end].to_string()));
            blank(&mut out, start, end);
            i = end + close.len();
            last = b'"';
            continue;
        }
        // A character, not a lifetime.
        if lang == Lang::Rust && rest[0] == b'\'' {
            let end = if rest.get(1) == Some(&b'\\') {
                Some(find(i + 3, "'"))
            } else {
                let width = text[i + 1..].chars().next().map_or(1, char::len_utf8);
                (b.get(i + 1 + width) == Some(&b'\'')).then_some(i + 1 + width)
            };
            if let Some(end) = end {
                blank(&mut out, i, end + 1);
                i = end + 1;
                continue;
            }
        }
        if !rest[0].is_ascii_whitespace() {
            last = rest[0];
        }
        i += 1;
    }
    (String::from_utf8(out).unwrap(), strings)
}

/// The end of the bracket that opens at `open`, one past its close.
fn close(code: &str, open: usize) -> usize {
    let mut depth = 0;
    for (i, c) in code.bytes().enumerate().skip(open) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth <= 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// The first `{` from `from` that no bracket holds, or the `;` or `,` that comes before it. A `,`
/// between the `<` and `>` of a type, as in `Result<Vec<usize>, Unread>`, ends nothing.
fn body(code: &str, from: usize) -> Option<usize> {
    let b = code.as_bytes();
    let mut i = from;
    let mut types = 0;
    while i < b.len() {
        match b[i] {
            b'<' => {
                types += 1;
                i += 1;
            }
            // Not the end of `->` or `=>`.
            b'>' if types > 0 && !matches!(b[i - 1], b'-' | b'=') => {
                types -= 1;
                i += 1;
            }
            b',' if types > 0 => i += 1,
            b'{' | b';' | b',' => return Some(i),
            b'(' | b'[' => i = close(code, i),
            b'}' | b')' | b']' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Whether a `cfg` holds only in a test build.
fn cfg_is_test(attribute: &str) -> bool {
    match regex(r"^#!?\[\s*cfg\s*").find(attribute) {
        Some(cfg) if attribute[cfg.end()..].starts_with('(') => {
            needs_test(arguments(attribute, cfg.end()))
        }
        _ => regex(r"^#\[\s*(?:\w+::)*test\b").is_match(attribute),
    }
}

/// Whether what a `cfg` asks holds in no build but a test one. `any(test, target_os = "linux")`
/// holds in the program too, on Linux.
fn needs_test(asked: &str) -> bool {
    let asked = asked.trim().trim_end_matches(',');
    let parts = |of: &str| {
        let open = asked.strip_prefix(of)?.trim_start();
        // rustfmt ends a list over several lines with a comma, which no part follows.
        open.starts_with('(').then(|| {
            let listed = arguments(open, 0).trim_end();
            split_arguments(listed.strip_suffix(',').unwrap_or(listed))
        })
    };
    if let Some(all) = parts("all") {
        return all.into_iter().any(needs_test);
    }
    if let Some(any) = parts("any") {
        return any.into_iter().all(needs_test);
    }
    asked == "test" || regex(r#"^feature\s*=\s*"(?:testing|count-syncs)"$"#).is_match(asked)
}

/// The test parts of a Rust file, and the files its test parts name with `mod`.
fn rust_tests(file: &Code, whole: bool) -> (Vec<std::ops::Range<usize>>, Vec<String>) {
    let (code, text) = (&file.code, &file.text);
    // The code with its strings, which name a feature, and without its comments.
    let mut told = code.clone();
    for (at, string) in &file.strings {
        told.replace_range(*at..at + string.len(), string);
    }
    let mut parts = Vec::new();
    if whole {
        parts.push(0..code.len());
    } else {
        for m in regex(r"#!?\[").find_iter(code) {
            let mut end = close(code, m.end() - 1);
            if !cfg_is_test(&told[m.start()..end]) {
                continue;
            }
            if m.as_str() == "#![" {
                parts = std::iter::once(0..code.len()).collect();
                break;
            }
            // The item it is on, past the item's other attributes.
            while let Some(next) = regex(r"^\s*#\[").find(&code[end..]) {
                end = close(code, end + next.end() - 1);
            }
            let end = match body(code, end) {
                Some(at) if code.as_bytes()[at] == b'{' => close(code, at),
                Some(at) => at + 1,
                None => end,
            };
            parts.push(m.start()..end);
        }
    }
    let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    let stem = name.trim_end_matches(".rs");
    let home = match stem {
        "mod" | "lib" | "main" => dir.to_string(),
        _ => format!("{dir}/{stem}"),
    };
    let named =
        regex(r#"(?:#\[path = "([^"]+)"\]\s*)?(?:pub(?:\([a-z]+\))?\s+)?\bmod\s+(\w+)\s*;"#);
    let mut files = Vec::new();
    for m in named.captures_iter(text) {
        let at = m.get(0).unwrap().start();
        if parts.iter().any(|p| p.contains(&at)) {
            match m.get(1) {
                Some(path) => files.push(format!("{dir}/{}", path.as_str())),
                None => files.extend([
                    format!("{home}/{}.rs", &m[2]),
                    format!("{home}/{}/mod.rs", &m[2]),
                ]),
            }
        }
    }
    (parts, files)
}

/// The files with test code, each with the parts that are.
fn test_code(files: &[(String, String)]) -> Vec<Code> {
    let mut all: BTreeMap<String, Code> = BTreeMap::new();
    let mut whole = BTreeSet::new();
    for (path, text) in files {
        let Some(lang) = lang(path, text) else {
            continue;
        };
        if is_test_path(path) {
            whole.insert(path.clone());
        } else if lang != Lang::Rust {
            continue;
        }
        let (code, strings) = mask(lang, text);
        all.insert(
            path.clone(),
            Code {
                path: path.clone(),
                lang,
                text: text.clone(),
                test: std::iter::once(0..code.len()).collect(),
                code,
                strings,
            },
        );
    }
    let mut read = BTreeMap::new();
    let mut next: Vec<String> = all.keys().cloned().collect();
    while let Some(path) = next.pop() {
        let Some(file) = all.get(&path).filter(|f| f.lang == Lang::Rust) else {
            continue;
        };
        let (parts, named) = rust_tests(file, whole.contains(&path));
        for name in named {
            if whole.insert(name.clone()) {
                next.push(name);
            }
        }
        read.insert(path, parts);
    }
    for (path, parts) in read {
        all.get_mut(&path).unwrap().test = parts;
    }
    all.into_values().filter(|f| !f.test.is_empty()).collect()
}

fn functions(file: &Code) -> Vec<Function> {
    let code = &file.code;
    let named = regex(match file.lang {
        Lang::Rust => r"\bfn\s+(\w+)",
        Lang::Swift => r"\bfunc\s+(\w+)",
        Lang::Node => r"\bfunction\s+(\w+)|\b(?:const|let)\s+(\w+)\s*=\s*(?:async\s*)?\(",
        Lang::Python => r"(?m)^[ \t]*(?:async\s+)?def\s+(\w+)",
        Lang::Shell if file.path.ends_with(".yml") => r"(?m)^ *- name: *(.+)$",
        Lang::Shell => r"(?m)^\s*(?:function\s+)?(\w+)\s*\(\)\s*\{",
        Lang::PowerShell => r"(?mi)^\s*function\s+([\w-]+)",
    });
    let mut out: Vec<Function> = Vec::new();
    for m in named.captures_iter(code) {
        let (all, name) = (
            m.get(0).unwrap(),
            m.iter().skip(1).flatten().next().unwrap(),
        );
        let end = match file.lang {
            Lang::Python => block(code, all.start()),
            Lang::Shell if file.path.ends_with(".yml") => regex(r"(?m)^ *- |^  \w+:")
                .find_at(code, all.end())
                .map_or(code.len(), |n| n.start()),
            Lang::Shell => regex(r"(?m)^\s*\}|\}\s*$")
                .find_at(code, all.end())
                .map_or(code.len(), |n| n.end()),
            _ => match body(code, name.end()) {
                Some(at) if code.as_bytes()[at] == b'{' => close(code, at),
                Some(at) => at,
                None => all.end(),
            },
        };
        out.push((name.as_str().trim().into(), name.start(), all.start()..end));
    }
    if file.lang == Lang::Node {
        // A test is named by its title, which the masked code has blanked.
        for m in regex(r#"\b(?:test|it|describe)(?:\.\w+)?\s*\(\s*["'`]"#).find_iter(code) {
            let open = m.start() + m.as_str().find('(').unwrap();
            if let Some((_, title)) = file.strings.iter().find(|(at, _)| *at == m.end()) {
                out.push((title.clone(), m.start(), m.start()..close(code, open)));
            }
        }
    }
    out
}

/// The end of the Python block whose first line holds `at`: the next line indented no further.
fn block(code: &str, at: usize) -> usize {
    let start = code[..at].rfind('\n').map_or(0, |n| n + 1);
    let indent = |l: &str| l.len() - l.trim_start().len();
    let first = &code[start..];
    let deep = indent(first.lines().next().unwrap_or(""));
    let mut end = start;
    let mut depth = 0i32;
    for (n, line) in first.split_inclusive('\n').enumerate() {
        if n > 0 && depth <= 0 && !line.trim().is_empty() && indent(line) <= deep {
            break;
        }
        depth += line.matches(['(', '[', '{']).count() as i32;
        depth -= line.matches([')', ']', '}']).count() as i32;
        end += line.len();
    }
    end
}

/// The bracket's content that opens at or just after `at`.
fn arguments(code: &str, at: usize) -> &str {
    match code[at..].find(|c: char| !c.is_whitespace()) {
        Some(skip) if code[at + skip..].starts_with('(') => {
            let open = at + skip;
            // One never closed runs to the end of the file, whose last byte is no bracket.
            let inside = &code[open + 1..close(code, open)];
            inside.strip_suffix([')', ']', '}']).unwrap_or(inside)
        }
        _ => "",
    }
}

/// `text` split at the commas no bracket holds.
fn split_arguments(text: &str) -> Vec<&str> {
    let (mut out, mut from, mut depth) = (Vec::new(), 0, 0);
    for (i, c) in text.bytes().enumerate() {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(&text[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}

/// The seconds an argument names, by a number or a constant.
fn seconds(lang: Lang, argument: &str, constants: &BTreeMap<String, f64>) -> Option<f64> {
    let number = |s: &str| s.replace('_', "").parse::<f64>().ok();
    if argument.contains("Duration::ZERO") {
        return Some(0.0);
    }
    let unit = regex(
        r"(?:from_(secs|millis|micros|nanos|mins)(?:_f(?:32|64))?|\.?(seconds|milliseconds|microseconds|nanoseconds)|(nanoseconds):)\s*\(?\s*([\d._]+)",
    );
    if let Some(m) = unit.captures(argument) {
        let scale = match m.get(1).or(m.get(2)).or(m.get(3)).unwrap().as_str() {
            "secs" | "seconds" => 1.0,
            "millis" | "milliseconds" => 1e-3,
            "micros" | "microseconds" => 1e-6,
            "mins" => 60.0,
            _ => 1e-9,
        };
        return number(&m[4]).map(|n| n * scale);
    }
    if let Some(known) = regex(r"\b[A-Z][A-Z0-9_]+\b")
        .find_iter(argument)
        .find_map(|m| constants.get(m.as_str()))
    {
        return Some(*known);
    }
    let bare = regex(r"^\D*?([\d][\d._]*)").captures(argument)?;
    let n = number(bare[1].trim_end_matches('.'))?;
    match lang {
        Lang::Rust => None,
        Lang::Node => Some(n / 1e3),
        Lang::PowerShell if argument.to_lowercase().contains("milli") => Some(n / 1e3),
        _ => Some(n),
    }
}

/// Whether a clock the test holds runs the timer at `at`: tokio's paused one, or node's mock.
fn controlled(file: &Code, functions: &[Function], at: usize, what: &str) -> bool {
    match file.lang {
        // A paused tokio clock moves tokio's timers and no others.
        Lang::Rust if !what.contains("thread::") => {
            let Some((_, _, span)) = enclosing(functions, at) else {
                return false;
            };
            let head = file.code[..span.start].rfind(['}', ';']).unwrap_or(0);
            (file.code[head..span.start].contains("start_paused = true")
                || regex(r"\btime::pause\s*\(").is_match(&file.code[span.start..at]))
                && (what.contains("time::") || file.text.contains("tokio::time"))
        }
        Lang::Node => {
            let enable = regex(r"\btimers\.enable\s*\(");
            enable.find_iter(&file.code[..at]).any(|m| {
                let mut home = braces(&file.code, m.start());
                if home.is_some_and(|open| {
                    let line = file.code[..open].rfind('\n').map_or(0, |n| n + 1);
                    regex(r"\bbefore(?:Each)?\s*\(").is_match(&file.code[line..open])
                }) {
                    home = home.and_then(|open| braces(&file.code, open));
                }
                let covers = home.is_none_or(|open| close(&file.code, open) > at);
                let args = &file.text[m.start()..close(&file.code, m.end() - 1)];
                let named = !args.contains("apis") || args.contains(what);
                let stopped = regex(r"\btimers\.reset\s*\(").is_match(&file.code[m.end()..at]);
                covers && named && !stopped
            })
        }
        _ => false,
    }
}

/// The `{` of the block that holds `at`.
fn braces(code: &str, at: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in code.as_bytes()[..at].iter().enumerate().rev() {
        match c {
            b'}' => depth += 1,
            b'{' if depth == 0 => return Some(i),
            b'{' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn enclosing(functions: &[Function], at: usize) -> Option<&Function> {
    functions
        .iter()
        .filter(|(_, _, span)| span.contains(&at))
        .min_by_key(|(_, _, span)| span.len())
}

/// The name of the function that holds `at`, or `top`.
fn place(functions: &[Function], at: usize) -> String {
    enclosing(functions, at).map_or("top".into(), |f| f.0.clone())
}

/// The loops of a file: where each starts, its header and its whole span.
fn loops(file: &Code) -> Vec<(std::ops::Range<usize>, String)> {
    let code = &file.code;
    let mut out = Vec::new();
    let starts = match file.lang {
        Lang::Rust => regex(r"\b(?:loop|while|for)\b"),
        Lang::Python => regex(r"(?m)^[ \t]*(?:while|for)\b"),
        Lang::PowerShell => regex(r"(?i)\b(?:while|do|for)\b"),
        _ => regex(r"\b(?:while|repeat|do|for)\b"),
    };
    for m in starts.find_iter(code) {
        if file.lang == Lang::Python {
            let end = block(code, m.end());
            // From its keyword, so that the header is what the loop starts with.
            let start = m.end() - m.as_str().trim_start().len();
            let head = code[start..end].lines().next().unwrap_or("");
            out.push((start..end, head.trim_end().to_string()));
            continue;
        }
        let Some(open) = body(code, m.end()).filter(|at| code.as_bytes()[*at] == b'{') else {
            continue;
        };
        let head = &code[m.start()..open];
        // `impl A for B` and `for<'a>` are no loops.
        if head.starts_with("for") && !regex(r"\bin\b|\(").is_match(head) {
            continue;
        }
        let mut end = close(code, open);
        if head.starts_with("do") || head.starts_with("repeat") {
            end = code[end..].find('\n').map_or(code.len(), |n| end + n);
        }
        out.push((m.start()..end, head.to_string()));
    }
    out
}

/// Loops that ask again and again whether something has happened, and hold no other wait.
fn polls(file: &Code, found: &[usize]) -> Vec<(usize, &'static str)> {
    let (name, clock, ask) = match file.lang {
        Lang::Rust => (
            RUST_POLL,
            r"\bInstant::now\s*\(|\.elapsed\s*\(",
            r"\.(?:try_recv|try_wait)\s*\(",
        ),
        Lang::Node => (NODE_POLL, r"\b(?:Date|performance)\.now\s*\(", r"^$"),
        Lang::Swift => (SWIFT_POLL, r"\bDate\s*\(\)|\bClock\(\)\.now|\.now\b", r"^$"),
        Lang::Python => (
            PYTHON_POLL,
            r"\btime\.(?:monotonic|time|perf_counter)\s*\(",
            r"\.(?:poll|get_nowait)\s*\(\s*\)",
        ),
        Lang::PowerShell => (
            POWERSHELL_POLL,
            r"(?i)Get-Date|\.HasExited|\.Elapsed",
            r"^$",
        ),
        Lang::Shell => return Vec::new(),
    };
    let (clock, ask) = (regex(clock), regex(ask));
    // Read to compare it, not to note when something came.
    let compared = |own: &str| {
        own.lines().any(|l| {
            clock.is_match(l) && l.contains(['<', '>']) || l.contains("-lt") && clock.is_match(l)
        })
    };
    let state = regex(r"\.(?:load|is_finished)\s*\(");
    let loops = loops(file);
    let mut out = Vec::new();
    for (span, head) in &loops {
        if found.iter().any(|at| span.contains(at)) {
            continue;
        }
        // Without the loops inside it, which answer for themselves.
        let mut own = file.code[span.clone()].to_string();
        for (inner, _) in &loops {
            if inner.start > span.start && inner.end <= span.end {
                let (from, to) = (inner.start - span.start, inner.end - span.start);
                own.replace_range(from..to, &" ".repeat(to - from));
            }
        }
        let bounded = !head.starts_with("for") && compared(&own);
        // `while let Ok(x) = rx.try_recv()` takes what is there and ends, and a `for` over things
        // asks each of them once. One over a count asks again.
        let once = head.starts_with("while let")
            || (file.lang == Lang::Rust && head.starts_with("for") && !head.contains(".."));
        let asks = !once && ask.is_match(&own);
        let empty = own.len() > head.len()
            && own[head.len()..]
                .chars()
                .all(|c| c.is_whitespace() || matches!(c, '{' | '}'));
        if bounded || asks || (empty && state.is_match(head)) {
            out.push((span.start, name));
        }
    }
    out
}

/// Commands and code of another language that a string of `host` holds: how each waits, in what
/// language, and the rest of its line.
fn embedded(host: Lang, text: &str) -> Vec<(usize, Kind, Lang, String)> {
    let mut out = Vec::new();
    let shell = DETECTORS.iter().filter(|d| d.lang == Lang::Shell);
    let others = [
        (Kind::Pause, Lang::Python, r"\b(time\.sleep\s*\()"),
        (Kind::Pause, Lang::Node, r"\b(setTimeout\s*\()"),
        (Kind::Pause, Lang::PowerShell, r"(?i)\b(Start-Sleep\s)"),
    ];
    let all = shell.map(|d| (d.kind, d.lang, d.pattern)).chain(others);
    // A script is read whole, by its own detectors first.
    let read = matches!(host, Lang::Shell | Lang::PowerShell);
    for (kind, lang, pattern) in all.filter(|(_, lang, _)| !read || *lang != host) {
        for m in regex(pattern).captures_iter(text) {
            let m = m.get(1).unwrap();
            let line = text[m.start()..].lines().next().unwrap_or("");
            out.push((m.start(), kind, lang, line.to_string()));
        }
    }
    out
}

/// Every constant length of time by name: under each file, its own and then its crate's.
fn constants(files: &[Code]) -> BTreeMap<String, BTreeMap<String, f64>> {
    let mut out: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    let named = regex(r"(?m)\b([A-Z][A-Z0-9_]+)\b(?:\s*:\s*[\w:]*)?\s*=\s*([^;\n]+)");
    for file in files {
        for m in named.captures_iter(&file.code) {
            if let Some(s) = seconds(file.lang, &m[2], &BTreeMap::new()) {
                for of in [home(&file.path), file.path.clone()] {
                    out.entry(of).or_default().insert(m[1].into(), s);
                }
            }
        }
    }
    for file in files {
        let of_crate = out.get(&home(&file.path)).cloned().unwrap_or_default();
        let own = out.entry(file.path.clone()).or_default();
        for (name, s) in of_crate {
            own.entry(name).or_insert(s);
        }
    }
    out
}

/// The crate a file is in, or its folder.
fn home(path: &str) -> String {
    let mut parts = path.split('/');
    match (parts.next(), parts.next()) {
        (Some("crates"), Some(name)) => format!("crates/{name}"),
        _ => path.rsplit_once('/').map_or("", |(dir, _)| dir).into(),
    }
}

/// Every wait in the test code of `files`, left alone by the detector named `without`.
fn waits(files: &[(String, String)], without: &str) -> Vec<Wait> {
    let files = test_code(files);
    let constants = constants(&files);
    let none = BTreeMap::new();
    let detectors: Vec<(&Detector, &Regex)> = DETECTORS
        .iter()
        .filter(|d| d.name != without)
        .map(|d| (d, regex(d.pattern)))
        .collect();
    let mut out = Vec::new();
    for file in &files {
        let known = constants.get(&file.path).unwrap_or(&none);
        let functions = functions(file);
        let tested = |at: usize| file.test.iter().any(|part| part.contains(&at));
        let wait = |at: usize, kind: Kind, detector: &'static str, argument: &str| Wait {
            path: file.path.clone(),
            line: file.text[..at].matches('\n').count() + 1,
            place: place(&functions, at),
            lang: file.lang,
            kind,
            detector,
            seconds: seconds(file.lang, argument, known),
            at,
            argument: argument.trim().to_string(),
        };
        let mut found: Vec<Wait> = Vec::new();
        for (d, pattern) in detectors.iter().filter(|(d, _)| d.lang == file.lang) {
            for m in pattern.captures_iter(&file.code) {
                let m = m.iter().skip(1).flatten().next().unwrap();
                if !tested(m.start()) || !is_wait(file, m.start(), m.as_str(), m.end()) {
                    continue;
                }
                if controlled(file, &functions, m.start(), m.as_str()) {
                    continue;
                }
                let called = arguments(&file.code, m.end());
                // A pattern that ends on a number's first digit took it from the number.
                let digit = usize::from(m.as_str().ends_with(|c: char| c.is_ascii_digit()));
                let rest = &file.code[m.end() - digit..];
                let rest = rest.lines().next().unwrap_or("");
                let argument = if called.is_empty() || d.kind == Kind::Poll {
                    rest
                } else {
                    called
                };
                found.push(wait(m.start(), d.kind, d.name, argument));
            }
        }
        for (alias, kind, name) in aliases(file, without) {
            for m in regex(&format!(r"(?:^|[^\w.])({alias})\s*\(")).captures_iter(&file.code) {
                let m = m.get(1).unwrap();
                if tested(m.start()) && !controlled(file, &functions, m.start(), "setTimeout") {
                    found.push(wait(m.start(), kind, name, arguments(&file.code, m.end())));
                }
            }
        }
        if without != ARGUMENT {
            let words = regex(r#"(?:new\(|spawn\(|spawnSync\(|execFile\(|\[)\s*["'](sleep)["']"#);
            for m in words.captures_iter(&file.text) {
                let m = m.get(1).unwrap();
                if tested(m.start()) {
                    let rest = file.text[m.end()..].lines().next().unwrap_or("");
                    found.push(wait(m.start(), Kind::Pause, ARGUMENT, rest));
                }
            }
            let code = file.code.as_str();
            let strings = match file.lang {
                // A here-document or a quoted program sits in the script's own text.
                Lang::Shell | Lang::PowerShell => vec![(0, code.to_string())],
                _ => file.strings.clone(),
            };
            for (start, text) in strings {
                // Python asks whether a text holds a command: nothing runs it.
                if file.lang == Lang::Python
                    && regex(r#"^["']+\s+(?:not\s+)?in\b"#)
                        .is_match(&file.code[start + text.len()..])
                {
                    continue;
                }
                // `\n` in a string starts a line of the script it holds.
                let text = text.replace("\\n", " \n");
                for (at, kind, lang, argument) in embedded(file.lang, &text) {
                    let at = start + at;
                    if tested(at) && !found.iter().any(|w| w.at.abs_diff(at) < 2) {
                        let mut wait = wait(at, kind, ARGUMENT, "");
                        wait.seconds = seconds(lang, &argument, &none);
                        wait.argument = argument;
                        found.push(wait);
                    }
                }
            }
        }
        out.extend(found);
    }
    if without != HELPER {
        let more = handed_on(&files, &out, &constants);
        out.extend(more);
    }
    for file in &files {
        let functions = functions(file);
        let own: Vec<usize> = out
            .iter()
            .filter(|w| w.path == file.path)
            .map(|w| w.at)
            .collect();
        for (at, name) in polls(file, &own) {
            if name != without && file.test.iter().any(|part| part.contains(&at)) {
                out.push(Wait {
                    path: file.path.clone(),
                    line: file.text[..at].matches('\n').count() + 1,
                    place: place(&functions, at),
                    lang: file.lang,
                    kind: Kind::Poll,
                    detector: name,
                    seconds: None,
                    at,
                    argument: String::new(),
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.path, a.at).cmp(&(&b.path, b.at)));
    out
}

/// Whether what a pattern found waits: a definition, an import and a limit of none do not.
fn is_wait(file: &Code, at: usize, what: &str, end: usize) -> bool {
    let line = &file.code[file.code[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    let after = file.code[end..].trim_start();
    let argument = arguments(&file.code, end).trim();
    match file.lang {
        Lang::Rust => {
            if line.trim_end().ends_with("fn") {
                return false;
            }
            if regex(r"^\s*(?:pub\s+)?use\b").is_match(line) {
                return after.starts_with("as ");
            }
            if what.contains("sleep") {
                // A bare name is a wait when it is called, a path wherever it is named.
                return after.starts_with('(') || what.contains("::");
            }
            !(what.ends_with("timeout")
                && matches!(
                    argument,
                    "" | "None" | "Duration::ZERO" | "std::time::Duration::ZERO"
                ))
        }
        // `time.sleep = fake` puts a fake in its place.
        Lang::Python if what.ends_with("sleep") => {
            !(after.starts_with('=') && !after.starts_with("=="))
        }
        Lang::Python if what == "timeout" => {
            let value = after.trim_start_matches('=').trim_start();
            let open = {
                let mut depth = 0;
                file.code.as_bytes()[..at].iter().rposition(|c| {
                    match c {
                        b')' => depth += 1,
                        b'(' if depth == 0 => return true,
                        b'(' => depth -= 1,
                        _ => {}
                    }
                    false
                })
            };
            let defined =
                open.is_some_and(|open| regex(r"\bdef\s+\w+\s*$").is_match(&file.code[..open]));
            !defined && !value.starts_with("None")
        }
        Lang::Swift if what.ends_with("sleep") => !line.trim_end().ends_with("func"),
        // `while read x; do :; done` blocks on its input: it takes what comes until the end.
        Lang::Shell if what.starts_with("do") => !reads(&file.code[..at]),
        _ => true,
    }
}

/// Whether the shell loop whose `do` follows `before` reads a line each round.
fn reads(before: &str) -> bool {
    regex(r"\b(?:while|until)\b")
        .find_iter(before)
        .last()
        .is_some_and(|m| regex(r"^\s+(?:IFS=\S*\s+)?read\b").is_match(&before[m.end()..]))
}

/// The other names a file gives a sleep.
fn aliases(file: &Code, without: &str) -> Vec<(String, Kind, &'static str)> {
    let mut out = Vec::new();
    let mut take = |pattern: &str, name: &'static str, tail: &str| {
        if name == without {
            return;
        }
        for m in regex(pattern).captures_iter(&file.code) {
            let word = m.iter().skip(1).flatten().last().unwrap().as_str();
            out.push((format!("{word}{tail}"), Kind::Pause, name));
        }
    };
    match file.lang {
        Lang::Python => {
            take(
                r"(?m)^\s*from (?:time|asyncio) import [^\n]*\b(sleep)\b(?: as (\w+))?",
                "python sleep",
                "",
            );
            take(
                r"(?m)^\s*import (?:time|asyncio) as (\w+)",
                "python sleep",
                r"\.sleep",
            );
        }
        Lang::Node => take(r"\bsetTimeout\s*(?:as|:)\s*(\w+)", "node timer", ""),
        _ => {}
    }
    out
}

/// Calls that hand a fixed time to a Rust helper that waits as long as it is told.
fn handed_on(
    files: &[Code],
    found: &[Wait],
    constants: &BTreeMap<String, BTreeMap<String, f64>>,
) -> Vec<Wait> {
    // Each helper: its crate or, when it is private, its file; its name; which argument; the wait.
    let mut helpers: BTreeMap<(String, String, usize), Kind> = BTreeMap::new();
    let rust: Vec<(&Code, Vec<_>)> = files
        .iter()
        .filter(|f| f.lang == Lang::Rust)
        .map(|f| (f, functions(f)))
        .collect();
    let mut waits: Vec<(String, usize, Kind, String)> = found
        .iter()
        .filter(|w| w.lang == Lang::Rust && w.detector != ARGUMENT)
        .map(|w| (w.path.clone(), w.at, w.kind, w.argument.clone()))
        .collect();
    let mut out: BTreeMap<(String, usize), Wait> = BTreeMap::new();
    let none = BTreeMap::new();
    let time = regex(r"Duration|from_(?:secs|millis)|Instant::now|\d|\b[A-Z][A-Z_]{2,}\b");
    let nothing = regex(r"^(?:\w+::)*Duration::ZERO$");
    let timed = regex(r"Duration|Instant|\b(?:[ui](?:8|16|32|64|128)|f32|f64)\b");
    loop {
        let before = helpers.len();
        for (path, at, kind, argument) in std::mem::take(&mut waits) {
            let (file, functions) = rust.iter().find(|(f, _)| f.path == path).unwrap();
            let Some((name, named, _)) = enclosing(functions, at) else {
                continue;
            };
            let head = file.code[..*named].rfind('\n').map_or(0, |n| n + 1);
            let scope = if file.code[head..*named].contains("pub") {
                home(&path)
            } else {
                path.clone()
            };
            let mut after = named + name.len();
            if file.code[after..].starts_with('<') {
                // Past the type parameters, whose own `(` belong to no argument list.
                after += regex(r">\s*\(")
                    .find(&file.code[after..])
                    .map_or(0, |m| m.start() + 1);
            }
            let parameters = arguments(&file.code, after);
            let parameters = split_arguments(parameters);
            let own = parameters.iter().filter(|p| !p.trim().ends_with("self"));
            for (n, p) in own.enumerate() {
                let Some((p, of)) = p.split_once(':') else {
                    continue;
                };
                // A `usize` counts, and a text or a lock is no time either.
                if !timed.is_match(of) {
                    continue;
                }
                let p = regex::escape(p.trim().trim_start_matches("mut "));
                if regex(&format!(r"\b{p}\b")).is_match(&argument) {
                    helpers.insert((scope.clone(), name.clone(), n), kind);
                }
            }
        }
        if helpers.len() == before {
            break;
        }
        for ((scope, name, n), kind) in &helpers {
            let call = regex(&format!(r"\b({name})\s*\("));
            for (file, functions) in &rust {
                if file.path != *scope && home(&file.path) != *scope {
                    continue;
                }
                for m in call.captures_iter(&file.code) {
                    let m = m.get(1).unwrap();
                    let at = m.start();
                    if file.code[..at].trim_end().ends_with("fn")
                        || !file.test.iter().any(|part| part.contains(&at))
                    {
                        continue;
                    }
                    let all = arguments(&file.code, m.end());
                    let Some(argument) = split_arguments(all).get(*n).map(|a| a.trim().to_string())
                    else {
                        continue;
                    };
                    waits.push((file.path.clone(), at, *kind, argument.clone()));
                    if time.is_match(&argument) && !nothing.is_match(&argument) {
                        let known = constants.get(&file.path).unwrap_or(&none);
                        out.insert(
                            (file.path.clone(), at),
                            Wait {
                                path: file.path.clone(),
                                line: file.text[..at].matches('\n').count() + 1,
                                place: place(functions, at),
                                lang: Lang::Rust,
                                kind: *kind,
                                detector: HELPER,
                                seconds: seconds(Lang::Rust, &argument, known),
                                at,
                                argument,
                            },
                        );
                    }
                }
            }
        }
    }
    out.into_values().collect()
}

/// `path` as git takes it: Windows' verbatim forms, `\\?\C:\...` and `\\?\UNC\server\...`, which
/// `canonicalize` gives, in their plain spelling.
fn for_git(path: &str) -> String {
    match (path.strip_prefix(r"\\?\UNC\"), path.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(local)) => local.into(),
        (None, None) => path.into(),
    }
}

/// git in `repo`. Run from inside a hook, it would otherwise answer for what the hook set.
fn git_in(repo: &Path, args: &[&str]) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(for_git(&repo.to_string_lossy()));
    git.args(args);
    for set in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_PREFIX"] {
        git.env_remove(set);
    }
    git
}

/// What git says to `args`, or why it failed.
fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_in(repo, args).output().expect("git runs");
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(format!("git {}: {}", args.join(" "), why.trim()))
}

/// Every file git tracks or would track, with its text.
fn repo_files(repo: &Path) -> Vec<(String, String)> {
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let listed = git(repo, &args).unwrap();
    let paths: BTreeSet<&str> = listed.split('\0').filter(|p| !p.is_empty()).collect();
    paths
        .into_iter()
        // A file taken away and not yet staged is not there.
        .filter_map(|p| Some((p.to_string(), std::fs::read(repo.join(p)).ok()?)))
        .map(|(p, bytes)| (p, String::from_utf8_lossy(&bytes).into_owned()))
        .collect()
}

/// Every file of `commit`, with its text.
fn files_at(repo: &Path, commit: &str) -> Vec<(String, String)> {
    let listed = git(repo, &["ls-tree", "-r", "-z", commit]).unwrap();
    // `<mode> blob <id>\t<path>`. A submodule is a commit, which holds no text here.
    let blobs: Vec<(&str, &str)> = listed
        .split('\0')
        .filter_map(|l| l.split_once('\t'))
        .filter_map(|(about, path)| Some((about.split_once(" blob ")?.1, path)))
        .collect();
    let mut git = git_in(repo, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git runs");
    let mut ask = git.stdin.take().unwrap();
    let ids: String = blobs.iter().map(|(id, _)| format!("{id}\n")).collect();
    let asking = std::thread::spawn(move || ask.write_all(ids.as_bytes()));
    let mut told = BufReader::new(git.stdout.take().unwrap());
    let mut out = Vec::new();
    for (_, path) in blobs {
        // `<id> blob <size>`, the content, and a line's end.
        let mut head = String::new();
        told.read_line(&mut head).unwrap();
        let size = head.trim().rsplit(' ').next().and_then(|n| n.parse().ok());
        let mut text = vec![0; size.unwrap_or_else(|| panic!("{path}: {head}"))];
        told.read_exact(&mut text).unwrap();
        told.read_exact(&mut [0]).unwrap();
        out.push((
            path.to_string(),
            String::from_utf8_lossy(&text).into_owned(),
        ));
    }
    asking.join().unwrap().unwrap();
    assert!(git.wait().unwrap().success());
    out
}

/// Prints every wait, for the report: `cargo test -p brain-repo-rules --test source -- --ignored
/// --exact --nocapture waits::print_the_waits`.
#[test]
#[ignore = "prints, and checks nothing"]
fn print_the_waits() {
    for w in waits(&repo_files(&root()), "") {
        println!(
            "{:?}\t{:?}\t{}\t{}:{}\t{}\t{}\t{}",
            w.lang,
            w.kind,
            w.seconds.map_or("?".into(), |s| s.to_string()),
            w.path,
            w.line,
            w.place,
            w.detector,
            w.argument.split_whitespace().collect::<Vec<_>>().join(" "),
        );
    }
}

/// How many waits each place in each file holds, or may hold.
type Counts = BTreeMap<(String, String), i64>;

/// The waits of a pull request that was open when the check came.
#[derive(Default)]
struct Pull {
    /// The pull request it stands on, whose waits come with it.
    on: Option<i64>,
    holds: Counts,
}

/// What `waits.toml` allows.
#[derive(Default)]
struct List {
    allowed: Counts,
    pulls: BTreeMap<i64, Pull>,
    /// How many of them stay, and how many are still to be fixed.
    stays: i64,
    fix: i64,
}

/// Reads the list, refusing an entry that does not say what the rule asks of it.
fn list(text: &str) -> Result<List, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("{LIST}: {e}"))?;
    let mut out = List::default();
    let mut clocks = BTreeSet::new();
    if let Some(other) = table
        .keys()
        .find(|k| !matches!(k.as_str(), "stays" | "fix" | "pull"))
    {
        return Err(format!(
            "{LIST} holds [[stays]], [[fix]] and [pull], not {other}"
        ));
    }
    out.pulls = pulls(&table)?;
    for part in ["stays", "fix"] {
        let entries = table.get(part).and_then(|p| p.as_array());
        for entry in entries.into_iter().flatten() {
            let entry = entry.as_table().ok_or("an entry is a table")?;
            let word = |key: &str| {
                entry
                    .get(key)
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.trim().is_empty())
            };
            let file = word("file").ok_or("an entry names no file")?;
            let refuse = |why: &str| Err(format!("{file}, under [[{part}]]: {why}"));
            for key in ["event", "reason"] {
                if word(key).is_none() {
                    return refuse(&format!("no {key}"));
                }
            }
            match (part, word("because"), word("clock")) {
                ("stays", Some("program" | "system"), None) | ("fix", None, None) => {}
                ("stays", Some("clock"), Some(clock)) => {
                    if !clocks.insert(clock.to_string()) {
                        return refuse("a clock has one test that it is wired up");
                    }
                }
                ("stays", ..) => {
                    return refuse(
                        "`because` is program or system, or clock with the `clock` it wires up",
                    );
                }
                _ => return refuse("a wait to be fixed has no `because`"),
            }
            let Some(places) = entry.get("in").and_then(|p| p.as_table()) else {
                return refuse("`in` holds how many waits each function has");
            };
            let mut sum = 0;
            for (place, n) in places {
                let Some(n) = n.as_integer().filter(|n| *n > 0) else {
                    return refuse(&format!("{place} has no count"));
                };
                sum += n;
                *out.allowed
                    .entry((file.to_string(), place.clone()))
                    .or_default() += n;
            }
            let count = entry.get("count").and_then(|c| c.as_integer());
            if count != Some(sum) || sum == 0 {
                return refuse(&format!("`count` is {count:?} and `in` adds up to {sum}"));
            }
            if word("because") == Some("clock") && sum != 1 {
                return refuse("a clock has one test that it is wired up");
            }
            match part {
                "stays" => out.stays += sum,
                _ => out.fix += sum,
            }
        }
    }
    Ok(out)
}

/// The part of the list that goes by pull request: `[pull.<number>]`, with the number it stands
/// `on` if it stands on another, and `in`, which holds how many waits each function of each file has.
fn pulls(table: &toml::Table) -> Result<BTreeMap<i64, Pull>, String> {
    let mut out = BTreeMap::new();
    let Some(part) = table.get("pull") else {
        return Ok(out);
    };
    for (number, entry) in part.as_table().ok_or("[pull] holds pull requests")? {
        let refuse = |why: &str| Err(format!("[pull.{number}]: {why}"));
        // One spelling a number: 07 would be a second entry for 7.
        let n = number.parse().ok();
        let n = n.filter(|n: &i64| *n > 0 && n.to_string() == *number);
        let (Some(n), Some(entry)) = (n, entry.as_table()) else {
            return refuse("a pull request goes by its number");
        };
        if let Some(other) = entry.keys().find(|k| !matches!(k.as_str(), "on" | "in")) {
            return refuse(&format!("it holds `on` and `in`, not {other}"));
        }
        let mut pull = Pull::default();
        if let Some(on) = entry.get("on") {
            match on.as_integer() {
                Some(on) if on > 0 && on != n => pull.on = Some(on),
                _ => return refuse("`on` is another pull request's number"),
            }
        }
        let files = match entry.get("in").map(|files| files.as_table()) {
            None => None,
            Some(Some(files)) if !files.is_empty() => Some(files),
            Some(_) => {
                return refuse("`in` holds the files, each with how many waits its functions have");
            }
        };
        for (file, places) in files.into_iter().flatten() {
            let Some(places) = places.as_table().filter(|p| !p.is_empty()) else {
                return refuse(&format!("{file} names no function with its count"));
            };
            for (place, n) in places {
                let Some(n) = n.as_integer().filter(|n| *n > 0) else {
                    return refuse(&format!("{file}, {place} has no count"));
                };
                pull.holds.insert((file.clone(), place.clone()), n);
            }
        }
        if pull.holds.is_empty() && pull.on.is_none() {
            return refuse("it lists no wait and stands on no other");
        }
        out.insert(n, pull);
    }
    Ok(out)
}

impl List {
    /// Every pull request listed.
    fn numbers(&self) -> BTreeSet<i64> {
        self.pulls.keys().copied().collect()
    }

    /// `numbers`, and the pull requests they stand on.
    fn standing(&self, mut numbers: BTreeSet<i64>) -> BTreeSet<i64> {
        let mut next: Vec<i64> = numbers.iter().copied().collect();
        while let Some(n) = next.pop() {
            let on = self.pulls.get(&n).and_then(|p| p.on);
            next.extend(on.filter(|on| numbers.insert(*on)));
        }
        numbers
    }

    /// The waits listed under `numbers`, added up.
    fn pulled(&self, numbers: &BTreeSet<i64>) -> Counts {
        let mut out = Counts::new();
        for pull in numbers.iter().filter_map(|n| self.pulls.get(n)) {
            for (at, n) in &pull.holds {
                *out.entry(at.clone()).or_default() += n;
            }
        }
        out
    }

    /// What each place may hold beside its count, by the part that goes by pull request: the waits
    /// that are on the base already, since a pull request merges before its waits are moved to the
    /// first part, and those of the pull requests that come in here. One that is on the base, or
    /// that came with one that is, has its waits there and brings them no second time.
    ///
    /// `before` is the list as it was on the base. A wait its first part listed is that part's, also
    /// where the entry is lowered here. A merged pull request's entry goes only with its wait, or to
    /// the first part: taken out with the wait left, the wait takes no other's room.
    fn beside(&self, before: &List, base: &Base, come: &Come) -> Counts {
        let come = match come {
            Come::Any => self.numbers(),
            Come::These(numbers) => self.standing(numbers.clone()),
        };
        let coming = self.pulled(&(&come - &self.standing(base.merged.clone())));
        let merged = before.standing(base.merged.clone());
        let (had, has) = (before.pulled(&merged), self.pulled(&merged));
        self.pulled(&self.numbers())
            .into_iter()
            .map(|(at, listed)| {
                let of = |counts: &Counts| counts.get(&at).copied().unwrap_or(0);
                let first = of(&before.allowed).max(of(&self.allowed));
                let there = (of(&base.waits) - first).max(0);
                let moved = (of(&self.allowed) - of(&before.allowed)).max(0);
                // What the merged ones still list covers as many of the waits there.
                let left = (there - of(&has)).max(0);
                let dropped = (of(&had) - of(&has) - moved).clamp(0, left);
                let n = listed.min(there - dropped + of(&coming));
                (at, n)
            })
            .collect()
    }
}

/// What a change starts from: how many waits each place held, and the pull requests merged by then.
struct Base {
    waits: Counts,
    merged: BTreeSet<i64>,
}

fn counted(found: &[Wait]) -> Counts {
    let mut out = Counts::new();
    for wait in found {
        *out.entry((wait.path.clone(), wait.place.clone()))
            .or_default() += 1;
    }
    out
}

/// Where the waits found and the waits listed differ. `beside` is what the part by pull request
/// adds: a wait it lists may be there, and need not.
fn differences(found: &[Wait], list: &List, beside: &Counts) -> Vec<String> {
    let mut held: BTreeMap<(String, String), Vec<&Wait>> = BTreeMap::new();
    for wait in found {
        held.entry((wait.path.clone(), wait.place.clone()))
            .or_default()
            .push(wait);
    }
    let mut out = Vec::new();
    for ((file, place), waits) in &held {
        let allowed = list
            .allowed
            .get(&(file.clone(), place.clone()))
            .copied()
            .unwrap_or(0);
        let more = beside.get(&(file.clone(), place.clone())).copied();
        if waits.len() as i64 > allowed + more.unwrap_or(0) {
            let at: Vec<String> = waits
                .iter()
                .map(|w| format!("line {} ({})", w.line, w.detector))
                .collect();
            out.push(format!(
                "a new wait: {file}, in {place}: {} found, {allowed} listed: {}",
                waits.len(),
                at.join(", ")
            ));
        }
    }
    for ((file, place), allowed) in &list.allowed {
        let found = held
            .get(&(file.clone(), place.clone()))
            .map_or(0, |w| w.len() as i64);
        if found < *allowed {
            out.push(format!(
                "a fixed wait still listed: {file}, in {place}: {found} found, {allowed} listed. \
                 Lower its count in {LIST}, or take it out"
            ));
        }
    }
    out
}

/// Where a list allows more than the one before it, whose files are named as they are now. An entry
/// may go from `fix` to `stays`, and from a pull request to the first part once `beside` says that
/// its waits are here; neither adds a wait. A wait taken out of one file pays for none in another.
fn grown(before: &List, now: &List, beside: &Counts) -> Vec<String> {
    let mut out = Vec::new();
    let mut compare = |whose: &str, had: &dyn Fn(&(String, String)) -> i64, now: &Counts| {
        for (at, n) in now {
            let (file, place) = at;
            let had = had(at);
            if *n > had {
                out.push(format!(
                    "{LIST} grew: {file}, in {place}{whose} had {had} waits listed, now {n}"
                ));
            }
        }
    };
    let of = |counts: &Counts, at: &(String, String)| counts.get(at).copied().unwrap_or(0);
    compare(
        "",
        &|at| of(&before.allowed, at) + of(beside, at),
        &now.allowed,
    );
    let none = Pull::default();
    for (number, pull) in &now.pulls {
        let had = before.pulls.get(number).unwrap_or(&none);
        let whose = format!(", under pull request {number},");
        compare(&whose, &|at| of(&had.holds, at), &pull.holds);
    }
    // A wait moved to the first part leaves the other.
    let all = |list: &List| {
        let mut all = list.pulled(&list.numbers());
        for (at, n) in &list.allowed {
            *all.entry(at.clone()).or_default() += n;
        }
        all
    };
    let had = all(before);
    compare(", in both parts,", &|at| of(&had, at), &all(now));
    for (number, pull) in &now.pulls {
        if pull.on.is_some() && before.pulls.get(number).is_none_or(|had| had.on != pull.on) {
            out.push(format!(
                "{LIST} grew: pull request {number} stands on another it did not stand on"
            ));
        }
    }
    out
}

/// The pull requests whose waits come in with a change.
#[derive(Debug, PartialEq)]
enum Come {
    /// A person's computer does not know the number of the branch it is on, so any may.
    Any,
    These(BTreeSet<i64>),
}

/// What is checked: the commit it is compared with, and the pull requests that come in on top of it.
struct Change {
    repo: PathBuf,
    base: String,
    come: Come,
    renamed: OnceCell<Renamed>,
}

/// What became of the files of the base that a rename touched.
struct Renamed {
    /// What each is called now.
    to: BTreeMap<String, String>,
    /// The ones another was renamed onto, with nothing much left of what they held.
    replaced: BTreeSet<String>,
}

/// Whether more than half the lines of `old` are gone from `now`, where the file `onto` was renamed
/// onto it. A line `onto` brought is not one that stayed, and one with no letter or digit tells nothing.
fn is_replaced(old: &str, onto: &str, now: &str) -> bool {
    let lines = |text: &str| {
        let mut out: BTreeMap<String, i64> = BTreeMap::new();
        for line in text.lines().map(str::trim) {
            if line.contains(char::is_alphanumeric) {
                *out.entry(line.into()).or_default() += 1;
            }
        }
        out
    };
    let (old, onto, now) = (lines(old), lines(onto), lines(now));
    let of = |lines: &BTreeMap<String, i64>, line| lines.get(line).copied().unwrap_or(0);
    let stayed: i64 = old
        .iter()
        .map(|(line, n)| (of(&now, line) - of(&onto, line)).clamp(0, *n))
        .sum();
    stayed * 2 < old.values().sum()
}

/// The pull requests merged in `range`, by the first line of each merge. A merge's first parent is
/// what it was merged into, so no commit of a pull request is read here, and no commit that is not a
/// merge is taken for one.
fn merged(repo: &Path, range: &str) -> BTreeSet<i64> {
    let args = ["log", "--first-parent", "--merges", "--format=%s", range];
    regex(r"(?m)^Merge pull request #(\d+) from ")
        .captures_iter(&git(repo, &args).unwrap())
        // A number too large to be one names no pull request.
        .filter_map(|m| m[1].parse().ok())
        .collect()
}

/// The change in `repo` that `event` is about, by its name and what GitHub says of it, or on a
/// person's computer the one since their branch left main.
fn change(repo: &Path, event: Option<(&str, serde_json::Value)>) -> Change {
    let commit = |name: &str| {
        git(
            repo,
            &["rev-parse", "--verify", &format!("{name}^{{commit}}")],
        )
        .map(|c| c.trim().to_string())
    };
    let of = |base: String, come: Come| Change {
        repo: repo.into(),
        base,
        come,
        renamed: OnceCell::new(),
    };
    let Some((name, event)) = event else {
        let base = git(repo, &["merge-base", "HEAD", "origin/main"])
            .map(|c| c.trim().to_string())
            .or_else(|_| commit("HEAD"));
        return of(base.unwrap(), Come::Any);
    };
    if name == "pull_request" {
        // HEAD is the pull request merged into its base. The event's own base goes stale.
        let number = event["number"].as_i64().expect("the event has a number");
        return of(commit("HEAD^1").unwrap(), Come::These([number].into()));
    }
    // The queue and a push bring in several at once, each by the merge that names it.
    let base = match name {
        "merge_group" => event["merge_group"]["base_sha"].as_str(),
        "push" => event["before"].as_str(),
        _ => panic!("no rule says what {name} is compared with"),
    };
    let base = commit(base.expect("the event says where it started")).unwrap();
    let come = merged(repo, &format!("{base}..HEAD"));
    of(base, Come::These(come))
}

/// The change this run is about.
fn this_change() -> Change {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        return change(&root(), None);
    }
    let set = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is set"));
    let event = std::fs::read_to_string(set("GITHUB_EVENT_PATH")).unwrap();
    let event = serde_json::from_str(&event).unwrap();
    change(&root(), Some((&set("GITHUB_EVENT_NAME"), event)))
}

impl Change {
    /// The files of the base that git says were renamed, and the ones they replaced. Asked once.
    fn renamed(&self) -> &Renamed {
        self.renamed.get_or_init(|| {
            // Without `--break-rewrites` a file renamed onto another reads as that one changed.
            let args = [
                "diff",
                "--find-renames",
                "--break-rewrites",
                "--diff-filter=R",
                "--name-status",
                "-z",
                &self.base,
            ];
            // `R<how alike>`, the old path and the new one, each ended by a NUL.
            let said = git(&self.repo, &args).unwrap();
            let words: Vec<&str> = said.split('\0').collect();
            let to: BTreeMap<String, String> = words
                .as_chunks::<3>()
                .0
                .iter()
                .map(|[_, old, new]| (old.to_string(), new.to_string()))
                .collect();
            // With it, a file that a larger one was folded into reads as replaced by that one.
            let replaced = to
                .iter()
                .filter(|(old, new)| {
                    self.on_base(new).is_some_and(|was| {
                        let now = std::fs::read(self.repo.join(new)).unwrap_or_default();
                        let onto = self.on_base(old).unwrap_or_default();
                        is_replaced(&was, &onto, &String::from_utf8_lossy(&now))
                    })
                })
                .map(|(_, new)| new.clone())
                .collect();
            Renamed { to, replaced }
        })
    }

    /// The text of `path` on the base, or none where the base has no such file. A git that cannot say
    /// is no answer.
    fn on_base(&self, path: &str) -> Option<String> {
        let there = git(&self.repo, &["ls-tree", "-z", &self.base, "--", path]).unwrap();
        there
            .contains(" blob ")
            .then(|| git(&self.repo, &["show", &format!("{}:{path}", self.base)]).unwrap())
    }

    /// `counts` of the base, with its files named as they are now. One that another replaced is gone,
    /// and its count with it. One that another was folded into has the counts of both.
    fn as_now(&self, counts: Counts) -> Counts {
        let renamed = self.renamed();
        let mut out = Counts::new();
        for ((file, place), n) in counts {
            let file = match renamed.to.get(&file) {
                Some(new) => new.clone(),
                None if renamed.replaced.contains(&file) => continue,
                None => file,
            };
            *out.entry((file, place)).or_default() += n;
        }
        out
    }

    /// What the change starts from.
    fn before(&self) -> Base {
        Base {
            waits: self.as_now(counted(&waits(&files_at(&self.repo, &self.base), ""))),
            merged: merged(&self.repo, &self.base),
        }
    }

    /// The list as it was on the base, or none where the base had no list.
    fn list_before(&self) -> Option<List> {
        let mut list = list(&self.on_base(LIST)?).unwrap();
        list.allowed = self.as_now(list.allowed);
        for pull in list.pulls.values_mut() {
            pull.holds = self.as_now(std::mem::take(&mut pull.holds));
        }
        Some(list)
    }

    fn list_now(&self) -> List {
        list(&std::fs::read_to_string(self.repo.join(LIST)).unwrap()).unwrap()
    }

    /// The waits no part of the list lets in, and the listed ones that are gone.
    fn new_waits(&self) -> Vec<String> {
        let files = repo_files(&self.repo);
        let (found, list) = (waits(&files, ""), self.list_now());
        let mut bad = unread(&files);
        let first = differences(&found, &list, &Counts::new());
        if !first.is_empty() {
            let before = self.list_before().unwrap_or_default();
            let beside = list.beside(&before, &self.before(), &self.come);
            bad.extend(differences(&found, &list, &beside));
        }
        bad
    }

    /// Where the list allows more than it did.
    fn growth(&self) -> Vec<String> {
        let Some(before) = self.list_before() else {
            return Vec::new();
        };
        let now = self.list_now();
        if grown(&before, &now, &Counts::new()).is_empty() {
            return Vec::new();
        }
        let beside = before.beside(&before, &self.before(), &self.come);
        grown(&before, &now, &beside)
    }
}

/// Test files in a language this check does not read, which could hold any wait unseen.
fn unread(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, text)| is_test_path(path) && lang(path, text).is_none())
        .filter(|(path, _)| {
            let name = path.rsplit('/').next().unwrap();
            match name.rsplit_once('.') {
                Some((_, ext)) => !name.starts_with('.') && !DATA.contains(&ext),
                None => false,
            }
        })
        .map(|(path, _)| format!("{path}: no detector reads this language"))
        .collect()
}

#[test]
fn no_test_waits_a_fixed_time() {
    let bad = this_change().new_waits();
    assert!(bad.is_empty(), "{}\n\n{WHAT_TO_DO}", bad.join("\n"));
}

#[test]
fn the_list_of_waits_only_shrinks() {
    let bad = this_change().growth();
    assert!(bad.is_empty(), "{}\n\n{WHAT_TO_DO}", bad.join("\n"));
}

/// One file of test code in each language, by the path that makes it one.
const RS: &str = "crates/a/tests/it/a.rs";
const JS: &str = "tools/a.test.mjs";
const SH: &str = "scripts/a.test.sh";
const SWIFT: &str = "plugins/a/Tests/ATests/A.swift";
const PY: &str = "scripts/a.test.py";
const PS: &str = "scripts/a.test.ps1";

fn file(path: &str, text: &str) -> Vec<(String, String)> {
    vec![(path.into(), text.replace('@', ""))]
}

fn found(path: &str, text: &str) -> Vec<&'static str> {
    let waits = waits(&file(path, text), "");
    waits.iter().map(|w| w.detector).collect()
}

/// A wait for each detector, which it alone finds.
const PLANTS: &[(&str, &str, &str)] = &[
    ("rust sleep", RS, "fn t() { std::thread::sl@eep(D); }"),
    ("rust sleep", RS, "fn t() { sl@eep(D).await; }"),
    ("rust sleep", RS, "fn t() { let nap = thread::sl@eep; }"),
    ("rust sleep", RS, "use std::thread::sl@eep as nap;"),
    (
        "rust sleep",
        RS,
        "fn t() { tokio::time::sl@eep_until(t).await; }",
    ),
    ("rust park", RS, "fn t() { thread::park_@timeout(D); }"),
    (
        "rust timed receive",
        RS,
        "fn t() { rx.recv_@timeout(D).unwrap(); }",
    ),
    (
        "rust timed receive",
        RS,
        "fn t() { cv.wait_@timeout_while(g, D, f); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { conn.busy_@timeout(D).unwrap(); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { s.set_read_@timeout(Some(D)); }",
    ),
    (
        "rust time limit",
        RS,
        "fn t() { tokio::time::time@out(D, f).await; }",
    ),
    (
        "rust tokio timer",
        RS,
        "fn t() { tokio::time::inter@val(D); }",
    ),
    (
        "rust yield",
        RS,
        "fn t() { while !on() { thread::yield_@now(); } }",
    ),
    (
        "rust yield",
        RS,
        "fn t() { while !on() { std::hint::spin_@loop(); } }",
    ),
    (
        RUST_POLL,
        RS,
        "fn t() { while at.elapsed() < D { if done() { break; } } }",
    ),
    (
        RUST_POLL,
        RS,
        "fn t() { loop { if rx.try_recv().is_ok() { break; } } }",
    ),
    (RUST_POLL, RS, "fn t() { while !on.load(SeqCst) {} }"),
    (
        ARGUMENT,
        RS,
        "fn t() { script(\"#!/bin/sh\\nsl@eep 30\\n\"); }",
    ),
    (
        ARGUMENT,
        RS,
        "fn t() { Command::new(\"sl@eep\").arg(\"5\"); }",
    ),
    (
        "node timer",
        JS,
        "await new Promise((r) => setTime@out(r, 50));",
    ),
    ("node timer", JS, "const nap = promisify(setTime@out);"),
    ("node timer", JS, "setInter@val(look, 50);"),
    (
        "node timer",
        JS,
        "import { setTimeout as nap } from 'node:timers/promises';\nawait n@ap(50);",
    ),
    ("node blocking wait", JS, "Atomics.wa@it(cell, 0, 0, 50);"),
    (
        "node time limit",
        JS,
        "fetch(u, { signal: AbortSignal.time@out(50) });",
    ),
    (
        "node time limit",
        JS,
        "spawnSync('x', [], { time@out: 5000 });",
    ),
    (
        NODE_POLL,
        JS,
        "while (Date.now() < end) { if (done()) break; }",
    ),
    ("shell sleep", SH, "until [ -e x ]; do sl@eep 0.1; done"),
    ("shell sleep", SH, "cat >stub <<'E'\nsl@eep 5\nE"),
    (
        "shell sleep",
        ".github/workflows/ci.yml",
        "      - run: |\n          sl@eep 5\n",
    ),
    ("shell time limit", SH, "time@out 5 ./server"),
    ("shell time limit", SH, "read -r -t@ 5 line"),
    ("shell empty loop", SH, "until [ -e x ]; do@ :; done"),
    (
        "swift sleep",
        SWIFT,
        "func t() async { try await Task.sl@eep(for: .seconds(1)) }",
    ),
    ("swift sleep", SWIFT, "func t() { usl@eep(500) }"),
    (
        "swift timer",
        SWIFT,
        "func t() { queue.async@After(deadline: .now() + 1) { x() } }",
    ),
    (
        "swift time limit",
        SWIFT,
        "func t() { wait(for: [e], time@out: 5) }",
    ),
    (
        "swift yield",
        SWIFT,
        "func t() async { while !done { await Task.yi@eld() } }",
    ),
    (
        SWIFT_POLL,
        SWIFT,
        "func t() { while Date() < end { if done { break } } }",
    ),
    ("python sleep", PY, "def t():\n    time.sl@eep(1)\n"),
    (
        "python sleep",
        PY,
        "from time import sleep as nap\nn@ap(1)\n",
    ),
    ("python time limit", PY, "subprocess.run(x, time@out=5)\n"),
    ("python time limit", PY, "done.wa@it(5)\n"),
    ("python timer", PY, "threading.Tim@er(5, f).start()\n"),
    (
        PYTHON_POLL,
        PY,
        "while time.monotonic() < end:\n    if done():\n        break\n",
    ),
    (ARGUMENT, PY, "subprocess.run([\"sl@eep\", \"5\"])\n"),
    ("powershell sleep", PS, "Start-Sl@eep -Seconds 1"),
    ("powershell time limit", PS, "$p.WaitFor@Exit(5000)"),
    (
        POWERSHELL_POLL,
        PS,
        "while ((Get-Date) -lt $end) { Test-Path x }",
    ),
    // Two waits: the one in the helper, and the one its caller asks it for.
    (
        HELPER,
        RS,
        "fn quiet(d: Duration) { nap(d); }\nfn nap(d: Duration) { thread::sl@eep(d); }\n\
         fn t() { quiet(Duration::from_secs(5)); }",
    ),
];

#[test]
fn every_detector_finds_its_wait_and_no_other_does() {
    for (name, path, text) in PLANTS {
        let plant = file(path, text);
        let of = |without: &str| {
            let mut found: Vec<&str> = waits(&plant, without).iter().map(|w| w.detector).collect();
            if *name == HELPER {
                found.retain(|d| *d != "rust sleep");
            }
            found
        };
        assert_eq!(of(""), [*name], "{text}");
        assert!(of(name).is_empty(), "{text}: found without {name}");
    }
    let planted: BTreeSet<&str> = PLANTS.iter().map(|p| p.0).collect();
    let detectors = DETECTORS.iter().map(|d| d.name);
    let all: BTreeSet<&str> = detectors.chain(STRUCTURAL.iter().copied()).collect();
    assert_eq!(planted, all, "each detector has a wait only it finds");
}

#[test]
fn a_test_with_a_clock_it_controls_passes() {
    for (path, text) in [
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn t() {\n    tokio::time::sl@eep(D).await;\n    \
             tokio::time::advance(D).await;\n}",
        ),
        (
            RS,
            "#[tokio::test]\nasync fn t() {\n    tokio::time::pause();\n    tokio::time::sl@eep(D).await;\n}",
        ),
        (
            RS,
            "fn t() { let clock = FixedClock(at); assert!(due(&clock)); }",
        ),
        (RS, "fn t() { clock.sleep(D); waiter.wait(Some(D)); }"),
        (
            JS,
            "test('a', (t) => {\n  t.mock.timers.enable({ apis: ['setTimeout'] });\n  \
             setTime@out(f, 9000);\n  t.mock.timers.tick(9000);\n});",
        ),
        (
            JS,
            "describe('a', () => {\n  beforeEach(() => {\n    mock.timers.enable();\n  });\n  \
             it('b', () => {\n    setTime@out(f, 9000);\n    mock.timers.tick(9000);\n  });\n});",
        ),
        (
            SWIFT,
            "func t() async { try await clock.sleep(for: .seconds(9)) }",
        ),
        (
            PY,
            "time.sleep = fake\nwith mock.patch(\"time.sleep\"):\n    run()\n",
        ),
    ] {
        assert_eq!(found(path, text), Vec::<&str>::new(), "{text}");
    }
}

#[test]
fn a_controlled_clock_excuses_only_what_it_moves() {
    for (path, text) in [
        // Another test's clock.
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn a() {}\n#[tokio::test]\nasync fn b() { \
             tokio::time::sl@eep(D).await; }",
        ),
        // A paused tokio clock does not move the thread's.
        (
            RS,
            "#[tokio::test(start_paused = true)]\nasync fn a() { std::thread::sl@eep(D); }",
        ),
        // The date alone is mocked.
        (
            JS,
            "test('a', (t) => {\n  t.mock.timers.enable({ apis: ['Date'] });\n  setTime@out(f, 9000);\n});",
        ),
        // The mock is over, or was another test's.
        (
            JS,
            "test('a', () => {\n  mock.timers.enable();\n  mock.timers.reset();\n  setTime@out(f, 9000);\n});",
        ),
        (
            JS,
            "test('a', () => {\n  mock.timers.enable();\n});\ntest('b', () => {\n  setTime@out(f, 9000);\n});",
        ),
    ] {
        assert_eq!(found(path, text).len(), 1, "{text}");
    }
}

#[test]
fn what_only_reads_like_a_wait_passes() {
    for (path, text) in [
        (
            RS,
            "// thread::sl@eep(D)\n/* rx.recv_@timeout(D) */\nfn t() {}",
        ),
        (
            RS,
            "fn t() { assert!(ok, \"the threads sleep until woken\"); }",
        ),
        (RS, "use std::thread::sleep;\nfn sleep(d: Duration) {}"),
        (
            RS,
            "fn t() { conn.busy_@timeout(Duration::ZERO); s.set_read_@timeout(None); }",
        ),
        (
            RS,
            "fn t() { let c = '\"'; let l: &'static str = \"\"; rx.recv().unwrap(); }",
        ),
        (
            RS,
            "fn t() { while let Ok(x) = rx.try_recv() { got.push(x); } }",
        ),
        (
            RS,
            "fn t() { let r = r#\"a \" thread::sl@eep(D) \"#; child.wait(); }",
        ),
        // Not a poll: the clock is read to say how long it took.
        (
            RS,
            "fn t() { loop { let at = Instant::now(); if go(at) { break; } } }",
        ),
        (
            JS,
            "const at = 4 / 2; // setTime@out(f, 5)\nconst p = /'/; run();",
        ),
        (SH, "# sl@eep 5\ncat >\"$work/sleep\" <<'E'\nE\nwait"),
        (SH, "for f in \"$@\"; do :; done"),
        (SWIFT, "func f(timeout: Duration) { /* Task.sl@eep(1) */ }"),
        (
            PY,
            "def f(timeout=5):\n    \"\"\"time.sl@eep(5)\"\"\"\n".trim_end_matches('\n'),
        ),
        (
            PY,
            "assert \"sl@eep 20\" in said\nthread.join()\nproc.wait()\n",
        ),
        // A person's program may wait; its tests may not.
        ("crates/a/src/a.rs", "fn f() { std::thread::sl@eep(D); }"),
        ("scripts/a.sh", "sl@eep 5"),
        // How long it takes is what a benchmark is for.
        ("scripts/perf-bench.py", "time.sl@eep(1)"),
    ] {
        let expected: Vec<&str> = if text.contains("\"\"\"") {
            // Code in a string is taken for a program the test runs, a docstring too.
            vec![ARGUMENT]
        } else {
            Vec::new()
        };
        assert_eq!(found(path, text), expected, "{text}");
    }
}

#[test]
fn test_code_is_found_wherever_it_is() {
    let nap = "fn t() { std::thread::sl@eep(D); }";
    let ours = |files: &[(&str, String)]| {
        let files: Vec<_> = files
            .iter()
            .map(|(p, t)| (p.to_string(), t.replace('@', "")))
            .collect();
        waits(&files, "")
            .iter()
            .map(|w| w.path.clone())
            .collect::<Vec<_>>()
    };
    let src = "crates/a/src/a.rs";
    for text in [
        format!("#[cfg(test)]\nmod tests {{ {nap} }}"),
        format!("#[cfg(all(test, unix))]\nmod tests {{ {nap} }}"),
        format!("#[cfg(feature = \"testing\")]\npub mod fake {{ {nap} }}"),
        format!("#[test]\n#[ignore]\n{nap}"),
        format!("#![cfg(test)]\n{nap}"),
    ] {
        assert_eq!(ours(&[(src, text.clone())]), [src], "{text}");
    }
    // The code after a test item is a person's again.
    for text in [
        format!("#[cfg(test)]\nuse a::b;\n{nap}"),
        format!("#[cfg(test)]\nmod tests {{}}\n{nap}"),
        format!("#[cfg(not(test))]\n{nap}"),
    ] {
        assert_eq!(ours(&[(src, text.clone())]), Vec::<String>::new(), "{text}");
    }
    // A module a test declares is test code, and so is one that one declares.
    let declared = [
        (src, "#[cfg(test)]\nmod tests;\nmod plain;".to_string()),
        (
            "crates/a/src/a/tests.rs",
            "#[path = \"more.rs\"]\nmod m;".to_string(),
        ),
        ("crates/a/src/a/more.rs", nap.to_string()),
        ("crates/a/src/a/plain.rs", nap.to_string()),
    ];
    assert_eq!(ours(&declared), ["crates/a/src/a/more.rs"]);
    // Helpers and fixtures, by their folder; a script with no extension, by its first line.
    for (path, text) in [
        ("crates/a/tests/fixtures/stub.sh", "sl@eep 5"),
        ("tools/fixtures/stub.sh", "sl@eep 5"),
        ("crates/a/tests/fixtures/stub", "#!/bin/sh\nsl@eep 5"),
        (
            "plugins/a/Tests/ATests/Fakes.swift",
            "func f() { usl@eep(5) }",
        ),
        ("scripts/push-wake.py", "time.sl@eep(5)"),
    ] {
        assert_eq!(ours(&[(path, text.to_string())]), [path], "{path}");
    }
}

#[test]
fn a_test_in_a_language_no_detector_reads_is_refused() {
    let files = |path: &str| vec![(path.to_string(), String::new())];
    for path in ["scripts/a.test.rb", "crates/a/tests/helper.go"] {
        assert_eq!(unread(&files(path)).len(), 1, "{path}");
    }
    for path in [
        RS,
        JS,
        SH,
        SWIFT,
        PY,
        PS,
        "crates/a/tests/fixtures/a.json",
        "src/a.go",
    ] {
        assert_eq!(unread(&files(path)), Vec::<String>::new(), "{path}");
    }
}

/// An entry of `n` waits in `t` of the Rust plant's file.
fn entry(part: &str, n: i64, more: &str) -> String {
    format!(
        "[[{part}]]\nfile = \"{RS}\"\ncount = {n}\nevent = \"e\"\nreason = \"r\"\nin = {{ t = {n} }}\n{more}\n"
    )
}

#[test]
fn a_new_wait_and_a_fixed_one_still_listed_are_both_red() {
    let of = |n: usize| {
        let nap = "std::thread::sl@eep(D); ".repeat(n);
        waits(&file(RS, &format!("fn t() {{ {nap}}}")), "")
    };
    let one = list(&entry("fix", 1, "")).unwrap();
    let none = Counts::new();
    assert_eq!(differences(&of(1), &one, &none), Vec::<String>::new());
    let more = differences(&of(2), &one, &none).join("\n");
    assert!(
        more.contains("a new wait") && more.contains("2 found, 1 listed"),
        "{more}"
    );
    let fewer = differences(&of(0), &one, &none).join("\n");
    assert!(fewer.contains("a fixed wait still listed"), "{fewer}");
    // One taken out of a function pays for none put in another.
    let moved = waits(&file(RS, "fn u() { std::thread::sl@eep(D); }"), "");
    assert_eq!(differences(&moved, &one, &none).len(), 2);
    for told in [
        "FixedClock",
        "start_paused",
        "mock.timers",
        "waits for the event itself",
    ] {
        assert!(
            WHAT_TO_DO.contains(told),
            "the message does not name {told}"
        );
    }
}

#[test]
fn an_entry_says_its_count_its_reason_and_the_missing_event() {
    let system = "because = \"system\"";
    let wired = "because = \"clock\"\nclock = \"tokio\"";
    let good = list(&format!(
        "{}{}",
        entry("stays", 2, system),
        entry("fix", 1, "")
    ))
    .unwrap();
    assert_eq!((good.stays, good.fix), (2, 1));
    assert!(list(&entry("stays", 1, wired)).is_ok());
    for bad in [
        entry("fix", 1, "").replace("reason = \"r\"", ""),
        entry("fix", 1, "").replace("event = \"e\"", "event = \" \""),
        entry("fix", 1, "").replace("count = 1", "count = 2"),
        entry("fix", 1, "").replace("count = 1", ""),
        entry("fix", 0, ""),
        entry("fix", 1, "").replace("{ t = 1 }", "{}"),
        entry("fix", 1, system),
        entry("stays", 1, ""),
        entry("stays", 1, "because = \"slow\""),
        entry("stays", 1, "because = \"clock\""),
        entry("stays", 2, wired),
        format!("{0}{0}", entry("stays", 1, wired)),
        entry("later", 1, ""),
    ] {
        assert!(list(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_list_that_grew_is_refused() {
    let system = "because = \"system\"";
    let of = |text: String| list(&text).unwrap();
    let two = of(entry("fix", 2, ""));
    let none = Counts::new();
    for fine in [
        entry("fix", 1, ""),
        entry("stays", 2, system),
        String::new(),
    ] {
        assert_eq!(
            grown(&two, &of(fine.clone()), &none),
            Vec::<String>::new(),
            "{fine}"
        );
    }
    for more in [
        entry("fix", 3, ""),
        format!("{}{}", entry("fix", 2, ""), entry("stays", 1, system)),
        entry("fix", 1, "").replace("{ t = 1 }", "{ u = 1 }"),
        // One of the same name in another file, which the one taken out here does not pay for.
        entry("fix", 1, "").replace("it/a.rs", "it/b.rs"),
    ] {
        // Once for the first part, and once for the two together.
        assert_eq!(grown(&two, &of(more.clone()), &none).len(), 2, "{more}");
    }
}

/// `n` waits in `t` of the Rust plant's file, listed under pull request `number`.
fn pull(number: i64, n: i64, on: &str) -> String {
    format!("[pull.{number}]\n{on}\n[pull.{number}.in.\"{RS}\"]\nt = {n}\n")
}

#[test]
fn the_part_by_pull_request_only_shrinks() {
    let of = |text: String| list(&text).unwrap();
    let before = of(format!("{}{}", pull(7, 2, ""), pull(8, 1, "on = 7")));
    let none = Counts::new();
    let there = Counts::from([((RS.to_string(), "t".to_string()), 2)]);
    for (now, beside) in [
        (format!("{}{}", pull(7, 1, ""), pull(8, 1, "on = 7")), &none),
        (pull(8, 1, "on = 7"), &none),
        (pull(8, 1, ""), &none),
        (String::new(), &none),
        // Its waits are on main, so they go to the first part.
        (format!("{}{}", entry("fix", 2, ""), pull(8, 1, "")), &there),
    ] {
        let bad = grown(&before, &of(now.clone()), beside);
        assert_eq!(bad, Vec::<String>::new(), "{now}");
    }
    for (now, beside) in [
        (pull(7, 3, ""), &none),
        (pull(9, 1, ""), &none),
        (pull(8, 1, "on = 9"), &none),
        (pull(7, 2, "on = 8"), &none),
        // Not here yet, or left in the part they came from.
        (entry("fix", 2, ""), &none),
        (
            format!(
                "{}{}{}",
                entry("fix", 2, ""),
                pull(7, 2, ""),
                pull(8, 1, "on = 7")
            ),
            &there,
        ),
    ] {
        assert!(
            !grown(&before, &of(now.clone()), beside).is_empty(),
            "{now}"
        );
    }
    for bad in [
        pull(7, 0, ""),
        pull(7, 1, "on = 7"),
        pull(7, 1, "on = \"8\""),
        pull(7, 1, "event = \"e\""),
        pull(7, 1, "").replace("pull.7", "pull.seven"),
        "[pull.7]\n".into(),
        pull(7, -1, ""),
        pull(0, 1, ""),
        pull(-7, 1, ""),
        pull(7, 1, "on = 0"),
        pull(7, 1, "").replace("pull.7", "pull.07"),
        "[pull]\n7 = 1\n".into(),
        // Broken beside what would stand without it.
        "[pull.7]\non = 8\nin = 1\n".into(),
        "[pull.7]\non = 8\n[pull.7.in]\n".into(),
        format!("[pull.7]\non = 8\n[pull.7.in]\n\"{RS}\" = 1\n"),
        format!("[pull.7]\non = 8\n[pull.7.in.\"{RS}\"]\n"),
        "[[pull]]\nin = 1\n".into(),
    ] {
        assert!(list(&bad).is_err(), "{bad}");
    }
}

/// A repository of its own, whose main holds a list and what each test adds.
struct Scratch(tempfile::TempDir);

impl Scratch {
    fn new(list: &str) -> Scratch {
        let made = Scratch(tempfile::tempdir().unwrap());
        made.git(&["init", "-q", "-b", "main"]);
        for (name, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
            ("core.autocrlf", "false"),
        ] {
            made.git(&["config", name, value]);
        }
        made.write("README", "");
        made.write(LIST, list);
        made.commit("one");
        made
    }

    fn git(&self, args: &[&str]) -> String {
        git(self.0.path(), args).unwrap().trim().into()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.replace('@', "")).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// Merges a branch off main that `makes` its change, as GitHub merges pull request `number`.
    fn merge(&self, number: i64, makes: impl Fn(&Scratch)) {
        self.git(&["checkout", "-q", "-b", "side", "main"]);
        makes(self);
        // A commit of the branch poses as the merge of another pull request.
        self.commit("Merge pull request #7 from a/b");
        self.git(&["checkout", "-q", "main"]);
        let says = format!("Merge pull request #{number} from a/b");
        self.git(&["merge", "-q", "--no-ff", "side", "-m", &says]);
        self.git(&["branch", "-q", "-D", "side"]);
    }

    /// What the check says of main as it is now, on `event`.
    fn says(&self, name: &str, event: serde_json::Value) -> Vec<String> {
        let change = change(self.0.path(), Some((name, event)));
        [change.new_waits(), change.growth()].concat()
    }

    fn pull_request(&self, number: i64) -> Vec<String> {
        self.says("pull_request", serde_json::json!({ "number": number }))
    }

    /// The queue's own number is the last one of the batch, and the check does not read it.
    fn queue(&self, base: &str) -> Vec<String> {
        let event = serde_json::json!({ "merge_group": {
            "base_sha": base, "head_ref": "refs/heads/gh-readonly-queue/main/pr-9-0" } });
        self.says("merge_group", event)
    }

    fn push(&self, before: &str) -> Vec<String> {
        self.says("push", serde_json::json!({ "before": before }))
    }
}

/// A file whose `t` pauses `n` times.
fn naps(n: usize) -> String {
    format!("fn t() {{ {}}}\n", "std::thread::sl@eep(D); ".repeat(n))
}

const FINE: Vec<String> = Vec::new();

#[test]
fn a_listed_wait_comes_in_with_its_pull_request_alone() {
    let naps_in = |n: usize| move |s: &Scratch| s.write(RS, &naps(n));
    for (number, n, fine) in [(7, 1, true), (7, 2, false), (8, 1, false)] {
        let s = Scratch::new(&pull(7, 1, ""));
        s.merge(number, naps_in(n));
        let bad = s.pull_request(number);
        assert_eq!(bad.is_empty(), fine, "{number}, {n}: {bad:?}");
    }
    // One that stands on another brings the other's waits too, and no other brings any.
    for (number, fine) in [(8, true), (7, false), (9, false)] {
        let s = Scratch::new(&format!("{}{}", pull(7, 1, ""), pull(8, 1, "on = 7")));
        s.merge(number, naps_in(2));
        let bad = s.pull_request(number);
        assert_eq!(bad.is_empty(), fine, "{number}: {bad:?}");
    }
}

#[test]
fn a_batch_of_the_queue_brings_in_the_waits_of_each_pull_request_in_it() {
    let s = Scratch::new(&pull(7, 1, ""));
    let base = s.head();
    s.merge(7, |s| s.write(RS, &naps(1)));
    s.merge(9, |s| s.write("b", ""));
    assert_eq!(s.queue(&base), FINE);
    // The push of the batch to main is the same commits.
    assert_eq!(s.push(&base), FINE);

    // The same wait from another of the batch, whose own commits name the listed one.
    let s = Scratch::new(&pull(7, 1, ""));
    let base = s.head();
    s.merge(8, |s| s.write(RS, &naps(1)));
    s.merge(9, |s| s.write("b", ""));
    assert_eq!(s.queue(&base).len(), 1);
}

#[test]
fn a_merged_pull_requests_waits_are_on_main_before_the_list_changes() {
    let merged = || {
        let s = Scratch::new(&pull(7, 1, ""));
        s.merge(7, |s| s.write(RS, &naps(1)));
        s
    };
    // Whatever comes next is green with nothing done, in its own run, the queue and the push.
    let s = merged();
    let base = s.head();
    s.merge(9, |s| s.write("b", ""));
    assert_eq!(s.pull_request(9), FINE);
    assert_eq!(s.queue(&base), FINE);
    assert_eq!(s.push(&base), FINE);
    // On a person's computer too.
    let here = change(s.0.path(), None);
    assert_eq!([here.new_waits(), here.growth()].concat(), FINE);
    // One more in the same place is new.
    let s = merged();
    s.merge(9, |s| s.write(RS, &naps(2)));
    assert_eq!(s.pull_request(9).len(), 1);
    // One that stands on the merged one brings its own, and the merged one's do not count twice.
    for (n, fine) in [(2, true), (3, false)] {
        let s = Scratch::new(&format!("{}{}", pull(7, 1, ""), pull(8, 1, "on = 7")));
        s.merge(7, |s| s.write(RS, &naps(1)));
        s.merge(8, |s| s.write(RS, &naps(n)));
        assert_eq!(s.pull_request(8).is_empty(), fine, "{n}");
    }
    // Nor where a third has room of its own in the same place.
    for (n, fine) in [(2, true), (3, false)] {
        let parts = [pull(7, 1, ""), pull(8, 1, "on = 7"), pull(9, 1, "")];
        let s = Scratch::new(&parts.concat());
        s.merge(7, |s| s.write(RS, &naps(1)));
        s.merge(8, |s| s.write(RS, &naps(n)));
        assert_eq!(s.pull_request(8).is_empty(), fine, "{n}");
    }
    // One that came with the merged one, which stood on it, is on main too.
    for (n, fine) in [(3, true), (4, false)] {
        let parts = [
            pull(7, 1, ""),
            pull(8, 1, "on = 7"),
            pull(9, 1, ""),
            pull(10, 1, "on = 8"),
        ];
        let s = Scratch::new(&parts.concat());
        s.merge(8, |s| s.write(RS, &naps(2)));
        s.merge(10, |s| s.write(RS, &naps(n)));
        assert_eq!(s.pull_request(10).is_empty(), fine, "{n}");
    }
    // The next pull request moves them to the first part, with none of its own among them.
    let s = merged();
    s.merge(9, |s| s.write(LIST, &entry("fix", 1, "")));
    assert_eq!(s.pull_request(9), FINE);
    let s = merged();
    s.merge(9, |s| {
        s.write(LIST, &entry("fix", 2, ""));
        s.write(RS, &naps(2));
    });
    assert!(!s.pull_request(9).is_empty());
    // Nor does the move leave another's room for one more.
    let s = Scratch::new(&format!("{}{}", pull(7, 1, ""), pull(8, 1, "")));
    s.merge(7, |s| s.write(RS, &naps(1)));
    s.merge(9, |s| {
        s.write(LIST, &format!("{}{}", entry("fix", 1, ""), pull(8, 1, "")));
        s.write(RS, &naps(2));
    });
    assert_eq!(s.pull_request(9).len(), 1);
    // Once taken out they do not come back.
    let s = merged();
    s.merge(9, |s| s.write(RS, &naps(0)));
    s.merge(10, |s| s.write(RS, &naps(1)));
    assert_eq!(s.pull_request(10).len(), 1);
}

#[test]
fn a_commit_that_is_no_merge_brings_in_no_pull_request() {
    let s = Scratch::new(&pull(7, 1, ""));
    let base = s.head();
    s.write(RS, &naps(1));
    s.commit("Merge pull request #7 from a/b");
    assert_eq!(s.push(&base).len(), 1);
}

#[test]
fn a_merge_that_names_no_possible_number_brings_in_no_pull_request() {
    let s = Scratch::new(&pull(7, 1, ""));
    let base = s.head();
    s.git(&["checkout", "-q", "-b", "side"]);
    s.write(RS, &naps(1));
    s.commit("two");
    s.git(&["checkout", "-q", "main"]);
    let says = format!("Merge pull request #{} from a/b", "9".repeat(40));
    s.git(&["merge", "-q", "--no-ff", "side", "-m", &says]);
    assert_eq!(s.push(&base).len(), 1);
}

#[test]
fn a_merged_pull_requests_entry_goes_only_with_its_wait() {
    let both = || {
        let s = Scratch::new(&format!("{}{}", pull(7, 1, ""), pull(8, 1, "")));
        s.merge(7, |s| s.write(RS, &naps(1)));
        s
    };
    // Its wait stays, and does not take the room of the other, which is still open.
    let s = both();
    s.merge(9, |s| s.write(LIST, &pull(8, 1, "")));
    assert_eq!(s.pull_request(9).len(), 1);
    // It goes with its wait, or to the first part.
    let s = both();
    s.merge(9, |s| {
        s.write(LIST, &pull(8, 1, ""));
        s.write(RS, &naps(0));
    });
    assert_eq!(s.pull_request(9), FINE);
    let s = both();
    s.merge(9, |s| {
        s.write(LIST, &format!("{}{}", entry("fix", 1, ""), pull(8, 1, "")));
    });
    assert_eq!(s.pull_request(9), FINE);
    // An open one that takes out its own entry takes nothing from the merged one's wait.
    let s = both();
    s.merge(8, |s| s.write(LIST, &pull(7, 1, "")));
    assert_eq!(s.pull_request(8), FINE);
    // Two merged and one of their waits fixed since: one entry covers the wait that is left.
    let s = both();
    s.merge(8, |s| s.write(RS, &naps(2)));
    s.merge(9, |s| s.write(RS, &naps(1)));
    s.merge(10, |s| s.write(LIST, &pull(8, 1, "")));
    assert_eq!(s.pull_request(10), FINE);
}

#[test]
fn a_stale_pull_count_lowered_to_what_is_left_is_green() {
    let s = Scratch::new(&pull(7, 2, ""));
    s.merge(7, |s| s.write(RS, &naps(2)));
    s.merge(8, |s| s.write(RS, &naps(1)));
    s.merge(9, |s| s.write(LIST, &pull(7, 1, "")));
    assert_eq!(s.pull_request(9), FINE);
}

#[test]
fn an_entry_lowered_with_its_wait_left_borrows_no_pull_requests_room() {
    let s = Scratch::new(&format!("{}{}", entry("fix", 1, ""), pull(8, 1, "")));
    s.write(RS, &naps(1));
    s.commit("two");
    s.merge(9, |s| s.write(LIST, &pull(8, 1, "")));
    assert_eq!(s.pull_request(9).len(), 1);
}

#[test]
fn the_queue_is_compared_with_where_it_started() {
    let grows = |s: &Scratch| {
        s.write(LIST, &entry("fix", 1, ""));
        s.write(RS, &naps(1));
    };
    let s = Scratch::new("");
    let base = s.head();
    s.merge(8, grows);
    s.merge(9, |s| s.write("b", ""));
    // The list grew in the first of two, which the commit before HEAD already has.
    assert!(!s.queue(&base).is_empty());
    assert!(!s.push(&base).is_empty());
}

#[test]
fn a_renamed_file_keeps_its_waits_and_another_gets_none() {
    let text = |n: usize| format!("{}{}", naps(n), "// a line that stays\n".repeat(20));
    let other = "crates/a/tests/it/b.rs";
    let listed = entry("fix", 1, "");
    let start = || {
        let s = Scratch::new(&listed);
        s.write(RS, &text(1));
        s.commit("two");
        s
    };
    let s = start();
    s.merge(9, |s| {
        s.git(&["mv", RS, other]);
        s.write(LIST, &listed.replace(RS, other));
    });
    assert_eq!(s.pull_request(9), FINE);
    // The wait is fixed in one file, and written in a function of that name in another.
    let s = start();
    s.merge(9, |s| {
        s.write(RS, &text(0));
        s.write(other, &naps(1));
        s.write(LIST, &listed.replace(RS, other));
    });
    assert!(!s.pull_request(9).is_empty());
}

#[test]
fn a_renamed_file_keeps_a_pull_requests_waits() {
    let other = "crates/a/tests/it/b.rs";
    let text = format!("{}{}", naps(1), "// a line that stays\n".repeat(20));
    let listed = pull(7, 1, "");
    for (list, fine) in [
        (listed.replace(RS, other), true),
        // Left behind under the old path.
        (listed.clone(), false),
    ] {
        let s = Scratch::new(&listed);
        s.merge(7, |s| s.write(RS, &text));
        s.merge(7, |s| {
            s.git(&["mv", RS, other]);
            s.write(LIST, &list);
        });
        let bad = s.pull_request(7);
        assert_eq!(bad.is_empty(), fine, "{list}: {bad:?}");
    }
    // Left behind by another, before the pull request that lists it has come.
    for (list, fine) in [(listed.replace(RS, other), true), (listed.clone(), false)] {
        let s = Scratch::new(&listed);
        s.write(RS, &text.replace(&naps(1), &naps(0)));
        s.commit("two");
        s.merge(9, |s| {
            s.git(&["mv", RS, other]);
            s.write(LIST, &list);
        });
        let bad = s.pull_request(9);
        assert_eq!(bad.is_empty(), fine, "{list}: {bad:?}");
    }
}

#[test]
fn a_file_renamed_onto_another_takes_none_of_its_waits() {
    let other = "crates/a/tests/it/b.rs";
    let text = |n: usize, line: &str| format!("{}{}", naps(n), line.repeat(40));
    let (stays, goes) = ("// a line that stays\n", "let gone = with(its, file);\n");
    let of = |path: &str, n: i64| entry("fix", n, "").replace(RS, path);
    // How many waits the renamed file held, the one it replaces, and the renamed one after.
    for (had, replaced, now, fine) in [(1, 3, 1, true), (1, 3, 3, false), (3, 1, 3, true)] {
        let s = Scratch::new(&format!("{}{}", of(RS, had), of(other, replaced)));
        s.write(RS, &text(had as usize, stays));
        s.write(other, &text(replaced as usize, goes));
        s.commit("two");
        s.merge(9, |s| {
            s.git(&["mv", "-f", RS, other]);
            s.write(other, &text(now as usize, stays));
            s.write(LIST, &of(other, now));
        });
        let bad = s.pull_request(9);
        assert_eq!(bad.is_empty(), fine, "{had}, {replaced}, {now}: {bad:?}");
    }
    // A file that is still there keeps its waits, though all else in it moved to a new one.
    let s = Scratch::new(&of(RS, 1));
    s.write(RS, &text(1, stays));
    s.commit("two");
    s.merge(9, |s| {
        s.write(other, &text(0, stays));
        s.write(RS, &text(1, goes));
    });
    assert_eq!(s.pull_request(9), FINE);
}

#[test]
fn a_file_folded_into_another_leaves_that_one_its_waits() {
    let other = "crates/a/tests/it/b.rs";
    let lines =
        |of: &str, n: usize| -> String { (0..n).map(|i| format!("// {of}, line {i}\n")).collect() };
    let of = |path: &str, n: i64| entry("fix", n, "").replace(RS, path);
    // How many waits the larger file held, the smaller one, and the smaller one after.
    for (had, host, now, fine) in [
        (0, 1, 1, true),
        (0, 1, 2, false),
        (1, 1, 2, true),
        (1, 1, 3, false),
    ] {
        let larger = if had == 0 { String::new() } else { of(RS, had) };
        let s = Scratch::new(&format!("{larger}{}", of(other, host)));
        s.write(
            RS,
            &format!("{}{}", naps(had as usize), lines("large", 200)),
        );
        s.write(
            other,
            &format!("{}{}", naps(host as usize), lines("small", 9)),
        );
        s.commit("two");
        s.merge(9, |s| {
            s.git(&["rm", "-q", RS]);
            let folded = [naps(now as usize), lines("small", 9), lines("large", 200)];
            s.write(other, &folded.concat());
            s.write(LIST, &of(other, now));
        });
        let event = serde_json::json!({ "number": 9 });
        let change = change(s.0.path(), Some(("pull_request", event)));
        assert_eq!(change.renamed().to.get(RS).map(String::as_str), Some(other));
        let bad = s.pull_request(9);
        assert_eq!(bad.is_empty(), fine, "{had}, {host}, {now}: {bad:?}");
    }
    // A file that holds all the other did, and takes its place, brings those lines itself.
    let s = Scratch::new(&format!("{}{}", of(RS, 1), of(other, 1)));
    let small = format!("{}{}", naps(1), lines("small", 9));
    s.write(RS, &format!("{small}{}", lines("large", 200)));
    s.write(other, &small);
    s.commit("two");
    s.merge(9, |s| {
        s.git(&["mv", "-f", RS, other]);
        let more = [naps(2), lines("small", 9), lines("large", 200)];
        s.write(other, &more.concat());
        s.write(LIST, &of(other, 2));
    });
    assert!(!s.pull_request(9).is_empty());
}

#[test]
fn a_file_renamed_to_a_path_only_a_pull_request_adds_leaves_it_its_waits() {
    let other = "crates/a/tests/it/b.rs";
    let s = Scratch::new(&pull(7, 1, "").replace(RS, other));
    s.write(
        RS,
        &format!("{}{}", naps(0), "// a line that stays\n".repeat(20)),
    );
    s.commit("two");
    s.merge(9, |s| {
        s.git(&["mv", RS, other]);
    });
    assert_eq!(s.pull_request(9), FINE);
}

#[test]
fn a_git_that_cannot_say_is_not_a_base_without_a_list() {
    let s = Scratch::new("");
    let at = |base: String| Change {
        repo: s.0.path().into(),
        base,
        come: Come::Any,
        renamed: OnceCell::new(),
    };
    let why = git(s.0.path(), &["show", "nope"]).unwrap_err();
    assert!(why.contains("git show nope"), "{why}");
    assert!(at(s.head()).list_before().is_some());
    s.git(&["rm", "-q", LIST]);
    s.commit("no list");
    assert!(at(s.head()).list_before().is_none());
    let absent = std::panic::AssertUnwindSafe(at("0".repeat(40)));
    assert!(std::panic::catch_unwind(|| absent.list_before().is_some()).is_err());
}

#[test]
fn git_is_given_a_path_it_takes() {
    for (path, plain) in [
        (r"\\?\D:\a\brain", r"D:\a\brain"),
        (r"\\?\UNC\host\a\brain", r"\\host\a\brain"),
        ("/a/brain", "/a/brain"),
    ] {
        assert_eq!(for_git(path), plain);
        let git = git_in(Path::new(path), &["status"]);
        assert!(git.get_args().any(|a| a == plain), "{path}");
    }
}

#[test]
fn the_models_ci_keeps_in_the_checkout_are_not_read() {
    git(
        &root(),
        &["check-ignore", "--no-index", ".model-cache/models/a.onnx"],
    )
    .unwrap();
}

#[test]
fn odd_source_does_not_stop_the_scan() {
    for (path, text) in [
        // A parameter with an attribute, and one taken apart, whose name is no pattern.
        (
            RS,
            "fn nap(#[allow(a::b)] d: Duration) { thread::sl@eep(d); }",
        ),
        (
            RS,
            "fn nap((Mod::Wrap(d), x): (Wrap, u64)) { thread::sl@eep(d); }",
        ),
        // The header ends inside a letter of two bytes when its indent is not counted.
        (
            PY,
            "def f():\n  while a_\u{e9}:\n    pass\n  time.sl@eep(1)\n",
        ),
        // A bracket never closed, in a file that ends on such a letter.
        (PY, "time.sl@eep(\u{e9}"),
    ] {
        assert_eq!(found(path, text).len(), 1, "{text}");
    }
}

#[test]
fn a_wait_is_held_by_the_function_it_is_in() {
    let head = "fn children(&self, e: &usize) -> Result<Vec<usize>, Unread>";
    for (path, text) in [
        (RS, format!("{head} {{ std::thread::sl@eep(D); }}")),
        (
            RS,
            "fn children<A, B>(a: A) { std::thread::sl@eep(D); }".into(),
        ),
    ] {
        let waits = waits(&file(path, &text), "");
        let places: Vec<&str> = waits.iter().map(|w| w.place.as_str()).collect();
        assert_eq!(places, ["children"], "{text}");
    }
    // The body of a test in `src/` is read whatever it returns.
    let test = "#[test]\nfn t() -> Result<(), E> { std::thread::sl@eep(D); }";
    assert_eq!(found("crates/a/src/a.rs", test), ["rust sleep"]);
}

#[test]
fn a_sleep_on_one_line_is_found() {
    let yml = ".github/workflows/ci.yml";
    for (path, text) in [
        (yml, "      - run: sl@eep 5\n"),
        (SH, "while sl@eep 1; do look; done"),
        (SH, "until sl@eep 0.1 && look; do look; done"),
        (SH, "if sl@eep 5; then look; fi"),
        (SH, "! sl@eep 5"),
        (SH, "A=1 sl@eep 5"),
        (SH, "/bin/sl@eep 5"),
        (RS, "fn t() { script(\"exec /bin/sl@eep 60\"); }"),
    ] {
        assert_eq!(found(path, text).len(), 1, "{text}");
    }
    assert_eq!(
        found(yml, "      - run: time@out 5 ./cmd\n"),
        ["shell time limit"]
    );
}

#[test]
fn what_waits_no_time_is_no_wait() {
    let helper = "fn after(d: Duration) { std::thread::sl@eep(d); }\n";
    for (path, text, expected) in [
        // A helper told to wait no time, and told to wait some.
        (
            RS,
            format!("{helper}fn t() {{ after(Duration::ZERO); }}"),
            1,
        ),
        (
            RS,
            format!("{helper}fn t() {{ after(std::time::Duration::ZERO); }}"),
            1,
        ),
        (RS, format!("{helper}fn t() {{ after(SECOND); }}"), 2),
        // A parameter that says which wait to look for.
        (
            RS,
            "fn nth(n: usize) { cv.wait_time@out_while(g, D, |g| g.at < n); }\nfn t() { nth(2); }"
                .into(),
            1,
        ),
        // Each child is asked once, that it still runs.
        (
            RS,
            "fn t() { for c in &mut all { assert!(c.try_wait().unwrap().is_none()); } }".into(),
            0,
        ),
        (
            RS,
            "fn t() { for _ in 0..900 { if rx.try_recv().is_ok() { break; } } }".into(),
            1,
        ),
        // It takes what comes until its input ends.
        (SH, "while read -r x; do@ :; done <\"$f\"".into(), 0),
        (SH, "while IFS= read -r x; do@ :; done <\"$f\"".into(), 0),
        (SH, "while [ -e \"$f\" ]; do@ :; done".into(), 1),
    ] {
        assert_eq!(found(path, &text).len(), expected, "{text}");
    }
}

#[test]
fn a_part_the_program_is_built_with_too_is_no_test() {
    let of = |asked: &str| {
        let text = format!("#[cfg({asked})]\nfn within() {{ std::thread::sl@eep(D); }}");
        found("crates/a/src/a.rs", &text).len()
    };
    for asked in [
        "any(target_os = \"linux\", test)",
        "any(test, not(unix))",
        "not(any(test, unix))",
        "not(feature = \"testing\")",
        "any(\n    test,\n    unix,\n)",
        "any()",
    ] {
        assert_eq!(of(asked), 0, "{asked}");
    }
    for asked in [
        "test",
        "all(unix, test)",
        "any(test, feature = \"testing\")",
        "any(\n    test,\n    feature = \"testing\",\n)",
        "all(\n    any(test, feature = \"testing\",),\n    unix,\n)",
        "any(\n    test,\n    feature = \"testing\", // the fakes (all of them\n)",
        "any(\n    test, /* or */\n    feature = \"testing\",\n    // no more\n)",
        "all(any(unix, windows), any(test, feature = \"count-syncs\"))",
    ] {
        assert_eq!(of(asked), 1, "{asked}");
    }
}

#[test]
fn the_commit_hook_passes_over_data_alone() {
    let hook = std::fs::read_to_string(root().join("scripts/no-waits.sh")).unwrap();
    let data = hook.lines().find_map(|l| l.strip_prefix("data='"));
    let expected = format!(r"\.({})$'", DATA.join("|"));
    assert_eq!(data, Some(expected.as_str()));
}
