//! No arbitrary waits in test code. Every pause, timed receive, time limit and poll loop in the
//! tests of every language here is found and compared with `waits.toml`, which may only shrink.
//! The plants below spell a wait with `@` in its name, so this file holds none itself.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::sync::Mutex;

use regex::Regex;

use super::root;

const LIST: &str = "crates/brain-repo-rules/waits.toml";

const WHAT_TO_DO: &str = "Do not wait a fixed time in a test.
  - A test about time uses a clock it controls: brain_platform::clock::FixedClock or another passed-in clock, tokio's start_paused and advance, node:test's mock.timers.
  - A test that waits for something waits for the event itself: a channel's recv, a join, a child's exit, a line it prints. The runner ends a test that hangs.
  - How fast something is belongs in a benchmark.
crates/brain-repo-rules/waits.toml lists the waits that are left. It may only shrink.";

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
        r#"(?m)(?:^|[;&|({`'"]|\b(?:do|then|else|exec|command|nohup)\s)\s*(u?sleep)\s+["']?[\d.${]"#,
    ),
    detector(
        "shell time limit",
        Lang::Shell,
        Kind::Limit,
        r#"(?m)(?:^|[;&|({`'"]|\b(?:do|then|else|exec|if|while|until|command)\s)\s*(g?timeout\s+(?:-\S+\s+)*["']?[\d.$]|read\s+(?:-\w+\s+)*-\w*t\s*[\d.$])"#,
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

/// The first `{` from `from` that no bracket holds, or the `;` or `,` that comes before it.
fn body(code: &str, from: usize) -> Option<usize> {
    let b = code.as_bytes();
    let mut i = from;
    while i < b.len() {
        match b[i] {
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
    if !regex(r"^#!?\[\s*cfg\s*\(").is_match(attribute) {
        return regex(r"^#\[\s*(?:\w+::)*test\b").is_match(attribute);
    }
    let named = regex(r#"\btest\b|feature\s*=\s*"(?:testing|count-syncs)""#);
    named.is_match(&regex(r"not\s*\([^()]*\)").replace_all(attribute, ""))
}

/// The test parts of a Rust file, and the files its test parts name with `mod`.
fn rust_tests(file: &Code, whole: bool) -> (Vec<std::ops::Range<usize>>, Vec<String>) {
    let (code, text) = (&file.code, &file.text);
    let mut parts = Vec::new();
    if whole {
        parts.push(0..code.len());
    } else {
        for m in regex(r"#!?\[").find_iter(code) {
            let mut end = close(code, m.end() - 1);
            if !cfg_is_test(&text[m.start()..end]) {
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
            let end = close(code, open);
            &code[open + 1..end.saturating_sub(1).max(open + 1)]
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
            let head = code[m.start()..end].lines().next().unwrap_or("");
            out.push((m.start()..end, head.trim().to_string()));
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
        // `while let Ok(x) = rx.try_recv()` takes what is there and ends.
        let asks = !head.starts_with("while let") && ask.is_match(&own);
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
        Lang::Shell if what.ends_with("sleep") => !regex(r"^\s*sleep\s*\(\)").is_match(what),
        _ => true,
    }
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
                let Some((p, _)) = p.split_once(':') else {
                    continue;
                };
                let p = p.trim().trim_start_matches("mut ");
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
                    if time.is_match(&argument) {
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

