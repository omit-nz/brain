//! The log scan both the store and the helper run over their sources: a log line may carry
//! counts, sequence numbers, exit codes and kinds, never a payload.

use std::path::{Path, PathBuf};

pub(crate) fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
}

/// `args` split at its top-level commas, strings and brackets kept whole. Ends at the bracket
/// that closes the call, so `args` may run past it; returns the parts and whether it closed.
fn parts(args: &str) -> (Vec<&str>, bool) {
    let (mut out, mut start, mut depth) = (Vec::new(), 0, 0);
    let (mut quoted, mut escaped) = (false, false);
    for (i, ch) in args.char_indices() {
        if quoted {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                out.push(args[start..i].trim());
                out.retain(|p| !p.is_empty());
                return (out, true);
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(args[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    (out, false)
}

/// Whether `s` is a plain path such as `e.seq` or `batch`.
fn path(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// Whether a log field can only carry a count, a sequence number, an exit code or an event's
/// kind. The scan can't see types, so it reads the value's shape: `seq = <path>.seq`, `n` or
/// `count` = `<path>.len()`, a batch's counts as the same field of an `Applied` (`stored =
/// <path>.stored`), `status = <path>.code()`, and `kind` a string literal or the event-kind
/// function, when `src` defines it returning a `&'static str`.
fn allowed(field: &str, src: &str) -> bool {
    let Some((name, value)) = field.split_once('=') else {
        return false;
    };
    let value = value.trim();
    match name.trim() {
        "seq" => value.strip_suffix(".seq").is_some_and(path),
        "n" | "count" => value.strip_suffix(".len()").is_some_and(path),
        f @ ("lost" | "stored" | "replayed" | "skipped") => {
            value.strip_suffix(&format!(".{f}")).is_some_and(path)
        }
        "status" => value.strip_suffix(".code()").is_some_and(path),
        "kind" => {
            let literal = value.len() > 1
                && value.starts_with('"')
                && value.ends_with('"')
                && !value[1..value.len() - 1].contains(['"', '{']);
            let kind_fn = value.starts_with("kind(")
                && value.ends_with(')')
                && src.contains("fn kind(e: &Event) -> &'static str");
            literal || kind_fn
        }
        _ => false,
    }
}

/// Each place in `src` that could log a payload through `krate` (`tracing` or `log`). A call
/// passes only with fields `allowed` reads as safe, then one message with no placeholder, and
/// nothing after it. An import, `extern crate`, `instrument` or a print macro fails outright,
/// since the scan can't follow it, as does a call it can't close.
pub(crate) fn leaks(src: &str, krate: &str) -> Vec<String> {
    let prefix = format!("{krate}::");
    let mut out: Vec<String> = [
        format!("use {krate}"),
        format!("use ::{krate}"),
        format!("extern crate {krate}"),
        "instrument".into(),
        "println!".into(),
        "print!(".into(),
        "dbg!(".into(),
    ]
    .into_iter()
    .filter(|w| src.contains(w.as_str()))
    .collect();
    for (at, _) in src.match_indices(prefix.as_str()) {
        let rest = &src[at..];
        let name = rest[prefix.len()..]
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .map_or(0, |n| n + prefix.len());
        if !rest[name..].starts_with("!(") {
            continue;
        }
        let call: String = rest.chars().take(80).collect();
        let (args, closed) = parts(&rest[name + 2..]);
        let Some(m) = args.iter().position(|p| p.starts_with('"')) else {
            out.push(call);
            continue;
        };
        let bad_field = args[..m].iter().any(|f| !allowed(f, src));
        if !closed || bad_field || args[m].contains('{') || args.len() > m + 1 {
            out.push(call);
        }
    }
    out
}
