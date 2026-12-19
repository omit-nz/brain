//! What a script of another language says when it writes.

const WRITES: &[&str] = &[
    ".write(",
    "write_text",
    "write_bytes",
    "writeFile",
    "appendFile",
    "unlink(",
    "os.remove",
    "os.rename",
    "rmtree",
    "shutil.",
    "makedirs",
    "mkdir(",
    "symlink(",
    ".truncate(",
    "fs.rm",
    "fs.rename",
    "fs.copy",
];

/// What prints, though it says `write(`.
const PRINTS: &[&str] = &["stdout.write(", "stdout.buffer.write(", "stderr.write("];

pub fn writes(script: &str) -> bool {
    let mut script = script.to_string();
    for print in PRINTS {
        script = script.replace(print, "");
    }
    WRITES.iter().any(|w| script.contains(w)) || !opened_to_write(&script).is_empty()
}

/// The first argument of each `open(` whose mode writes, without its quotes.
pub fn opened_to_write(script: &str) -> Vec<&str> {
    ["open(", "openSync("]
        .iter()
        .flat_map(|call| script.match_indices(call))
        .filter_map(|(at, call)| {
            let args = arguments(&script[at + call.len()..]);
            let mode = args
                .iter()
                .skip(1)
                .find_map(|a| a.trim().strip_prefix("mode=").map(str::trim))
                .or_else(|| args.get(1).map(|a| a.trim()))?;
            writing(mode).then(|| args[0].trim().trim_matches(['\'', '"']))
        })
        .collect()
}

/// Whether a quoted mode opens for writing: `w`, `a`, `x` or `+`, or Perl's `>`.
fn writing(mode: &str) -> bool {
    let Some(mode) = mode.strip_prefix(['\'', '"']) else {
        return false;
    };
    let word = mode.split(['\'', '"']).next().unwrap_or("");
    word.starts_with('>')
        || (word.chars().all(|c| "rwaxbt+".contains(c)) && word.contains(['w', 'a', 'x', '+']))
}

/// The arguments of the call whose `(` stands before `rest`.
fn arguments(rest: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut from, mut quote) = (0, 0, None);
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') if depth > 0 => depth -= 1,
            (None, ')') => {
                out.push(&rest[from..i]);
                return out;
            }
            (None, ',') if depth == 0 => {
                out.push(&rest[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&rest[from..]);
    out
}
