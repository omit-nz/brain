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

/// The modules whose `open` takes a path first, as the plain `open(` does.
const PATH_FIRST: &[&str] = &[
    "io", "codecs", "os", "gzip", "bz2", "lzma", "tarfile", "zipfile", "fs", "File", "IO",
];

/// Each `open(` whose mode writes, with the file it opens when that is a plain string. A method
/// `.open(` of anything but a module that takes a path first (`Path(..).open('w')`) may take the
/// mode first, and then names no file.
pub fn opened_to_write(script: &str) -> Vec<Option<&str>> {
    ["open(", "openSync("]
        .iter()
        .flat_map(|call| script.match_indices(call))
        .filter_map(|(at, call)| {
            let args = arguments(&script[at + call.len()..]);
            let named = |key: &str| {
                args.iter()
                    .find_map(|a| a.trim().strip_prefix(key).map(str::trim))
            };
            let mode = named("mode=").or_else(|| args.get(1).map(|a| a.trim()));
            if mode.is_some_and(writing) {
                // Perl's `open(my $fh, '>', 'a.md')` names the file after the mode.
                let at = if mode.is_some_and(redirects) { 2 } else { 0 };
                let file = named("file=").or_else(|| args.get(at).copied());
                return Some(file.and_then(literal));
            }
            let first = args.first().is_some_and(|a| writing(a.trim()));
            (call == "open(" && method(&script[..at]) && first).then_some(None)
        })
        .collect()
}

/// Whether the `open(` after `before` is a method of something that takes no path first.
fn method(before: &str) -> bool {
    let Some(receiver) = before.strip_suffix('.') else {
        return false;
    };
    let name = receiver
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
        .unwrap_or("");
    !PATH_FIRST.contains(&name)
}

/// The text of a plain string argument, quotes and a raw, bytes or unicode prefix (`r'a.md'`)
/// taken off: none for a name, an expression or an f-string, whose value the script makes.
fn literal(arg: &str) -> Option<&str> {
    let arg = arg.trim();
    let unprefixed = arg.trim_start_matches(['r', 'R', 'b', 'B', 'u', 'U']);
    if arg.len() - unprefixed.len() > 2 {
        return None;
    }
    let arg = unprefixed;
    let quote = arg.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let inner = arg.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote)).then_some(inner)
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

/// Whether a quoted mode is Perl's `>` or `>>` alone, so the file is the argument after it.
fn redirects(mode: &str) -> bool {
    let word = mode.trim_matches(['\'', '"']);
    matches!(word, ">" | ">>")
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
