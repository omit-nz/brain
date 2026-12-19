//! What the words of one command say: the command they run, its flags and its variables.

use std::collections::HashMap;

/// The arguments of a command, its flags read.
#[derive(Default)]
pub struct Args<'a> {
    pub operands: Vec<&'a str>,
    /// The folder `-t` or `--target-directory` names.
    pub target: Option<&'a str>,
    /// An `-i` or `--in-place`, for a command that has one.
    pub in_place: bool,
    /// The script was given by a flag, so no operand is it.
    pub scripted: bool,
}

/// `words` without the commands that only run another: `sudo`, `timeout` and the like. None when
/// nothing is run.
pub fn unwrapped<'a, 'b>(mut words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    loop {
        let (first, mut rest) = words.split_first()?;
        let cmd = base(first);
        // The short flags that take a value, and the long ones.
        let (short, long): (&str, &[&str]) = match cmd {
            "sudo" => (
                "ughpCDrtTUR",
                &[
                    "--user",
                    "--group",
                    "--host",
                    "--prompt",
                    "--chdir",
                    "--close-from",
                    "--role",
                    "--type",
                ],
            ),
            "env" => ("uCS", &["--unset", "--chdir", "--split-string"]),
            "nice" => ("n", &["--adjustment"]),
            "timeout" => ("sk", &["--signal", "--kill-after"]),
            "stdbuf" => ("ioe", &["--input", "--output", "--error"]),
            "time" => ("of", &["--output", "--format"]),
            "exec" => ("a", &[]),
            "command" | "nohup" => ("", &[]),
            _ => return Some(words),
        };
        while let Some((word, after)) = rest.split_first() {
            if assignment(word).is_some() {
                rest = after;
                continue;
            }
            if !word.starts_with('-') {
                break;
            }
            rest = after;
            if *word == "--" {
                break;
            }
            // `command -v` only looks a name up.
            if cmd == "command" && word.contains(['v', 'V']) {
                return None;
            }
            let value_follows = if word.starts_with("--") {
                long.contains(word)
            } else {
                let cluster = &word[1..];
                cluster
                    .find(|c| short.contains(c))
                    .is_some_and(|i| i + 1 == cluster.len())
            };
            if value_follows {
                rest = rest.get(1..).unwrap_or_default();
            }
        }
        if cmd == "timeout" {
            rest = rest.get(1..).unwrap_or_default();
        }
        words = rest;
    }
}

pub fn args<'a>(cmd: &str, rest: &[&'a str]) -> Args<'a> {
    let (short, long): (&str, &[&str]) = match cmd {
        "truncate" => ("sr", &["--size", "--reference"]),
        "touch" => ("dtrA", &["--date", "--reference"]),
        "mkdir" => ("m", &["--mode"]),
        "mv" | "cp" | "ln" => ("tS", &["--target-directory", "--suffix"]),
        "install" => (
            "tSmog",
            &["--target-directory", "--mode", "--owner", "--group"],
        ),
        "rsync" => ("ef", &["--exclude", "--include", "--rsh", "--filter"]),
        "shred" => ("ns", &["--iterations", "--size"]),
        "sed" => ("efl", &["--expression", "--file"]),
        "perl" => ("eEMIm", &[]),
        "ruby" => ("eIr", &[]),
        _ => ("", &[]),
    };
    let edits = matches!(cmd, "sed" | "perl" | "ruby");
    let targets = matches!(cmd, "mv" | "cp" | "ln" | "install");
    let mut args = Args::default();
    let mut words = rest.iter().copied();
    while let Some(word) = words.next() {
        if word == "--" {
            args.operands.extend(words.by_ref());
        } else if word.starts_with("--") {
            let (name, value) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (word, long.contains(&word).then(|| words.next()).flatten()),
            };
            args.in_place |= edits && name == "--in-place";
            args.scripted |= edits && matches!(name, "--expression" | "--file");
            if targets && name == "--target-directory" {
                args.target = value;
            }
        } else if word.len() > 1 && word.starts_with('-') {
            for (i, flag) in word.char_indices().skip(1) {
                if edits && flag == 'i' {
                    args.in_place = true;
                    break;
                }
                if short.contains(flag) {
                    let attached = &word[i + flag.len_utf8()..];
                    let value = (!attached.is_empty())
                        .then_some(attached)
                        .or_else(|| words.next());
                    args.scripted |= edits && matches!(flag, 'e' | 'E' | 'f');
                    if targets && flag == 't' {
                        args.target = value;
                    }
                    break;
                }
            }
        } else if !word.is_empty() {
            args.operands.push(word);
        }
    }
    args
}

/// `word` as `NAME=value`.
pub fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let named = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    named.then_some((name, value))
}

/// `text` with each `$NAME` and `${NAME}` that is known put in. A name that is not stays as it is.
pub fn substitute(text: &str, vars: &HashMap<String, String>) -> String {
    let mut parts = text.split('$');
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        let braced = part.strip_prefix('{');
        let inside = braced.unwrap_or(part);
        let end = if inside.starts_with('@') {
            1
        } else {
            inside
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(inside.len())
        };
        let (name, after) = inside.split_at(end);
        let after = match braced {
            Some(_) => after.strip_prefix('}'),
            None => Some(after),
        };
        match (vars.get(name), after) {
            (Some(value), Some(after)) => {
                out.push_str(value);
                out.push_str(after);
            }
            _ => {
                out.push('$');
                out.push_str(part);
            }
        }
    }
    out
}

pub fn base(word: &str) -> &str {
    word.rsplit('/')
        .next()
        .unwrap_or(word)
        .trim_end_matches(".exe")
}
