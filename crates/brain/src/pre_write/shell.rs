//! The obvious writes of a shell command line, read from its words: a net, not a wall. Each
//! simple command (split on `;`, `&&`, `||`, `|`, `&`, parentheses and new lines) writes to its
//! redirect targets, the operands of `tee`, `rm`, `touch` and `mkdir`, the destination of `cp`, all
//! `mv` names, and the files of `sed -i`. Nothing else is read: no variable but `$HOME`, no command
//! substitution, no script. After a `cd`, `pushd` or `popd` a relative word names nothing. A word
//! it cannot read, or a line with a quote left open, names nothing.

use std::iter::Peekable;
use std::str::Chars;

use super::{Guard, Kind, from, slashed};

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    /// `>`, `>>`, `&>` or `>|`: the next word is written.
    To,
    /// `<`, `<<` or `<<<`: the next word is read.
    From,
}

/// Words that start a simple command and are none themselves.
const LEADS: &[&str] = &[
    "sudo", "command", "nohup", "exec", "time", "!", "{", "then", "do", "else", "elif", "if",
    "while", "until",
];

/// The kind of kept folder a command line writes into, by the rules above.
pub fn judge(
    guard: &Guard,
    line: &str,
    cwd: &str,
    resolve: &dyn Fn(&str) -> String,
) -> Option<Kind> {
    let home = guard.home.first().map_or("", String::as_str);
    let mut cwd = cwd.to_string();
    // Inside `[[ ]]`, where `>` compares; `&&` in it splits the line, so it outlives a command.
    let mut test = false;
    // A link that is replaced, not written through, is itself, in the folder it is in.
    let itself = |path: &str| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        format!("{}/{name}", resolve(folder))
    };
    let at = |word: &str, cwd: &str, resolve: &dyn Fn(&str) -> String| {
        let word = expand(&slashed(word), home);
        if word.contains(['$', '`']) {
            return None;
        }
        guard.at(&from(cwd, &word)?, resolve).map(|(kind, _)| kind)
    };
    commands(line)?.iter().find_map(|tokens| {
        let (mut words, mut targets) = (Vec::new(), Vec::new());
        let mut tokens = tokens.iter().peekable();
        while let Some(token) = tokens.next() {
            if let Token::Word(w) = token {
                let first = words.iter().all(|w| LEADS.contains(w));
                test = w != "]]" && (test || (first && w == "[["));
                words.push(w.as_str());
            } else if let Some(Token::Word(w)) = tokens.next_if(|t| matches!(t, Token::Word(_)))
                && *token == Token::To
                && !test
            {
                targets.push(w.as_str());
            }
        }
        let (name, rest) = named(&words);
        let (writes, replaces) = written(name, rest);
        let mut writes = targets.into_iter().chain(writes);
        let kind = writes.find_map(|w| at(w, &cwd, resolve));
        let kind = kind.or_else(|| replaces.iter().find_map(|w| at(w, &cwd, &itself)));
        if matches!(name, "cd" | "pushd" | "popd") {
            cwd.clear();
        }
        kind
    })
}

/// The name of a simple command, without its folder or what leads it, and its arguments.
fn named<'a, 'b>(words: &'b [&'a str]) -> (&'a str, &'b [&'a str]) {
    let assignment = |w: &&str| {
        w.split_once('=').is_some_and(|(name, _)| {
            name.starts_with(|c: char| c.is_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
    };
    let lead = words
        .iter()
        .take_while(|w| LEADS.contains(w) || assignment(w));
    let Some((first, rest)) = words[lead.count()..].split_first() else {
        return ("", &[]);
    };
    (first.rsplit(['/', '\\']).next().unwrap_or(first), rest)
}

/// The operands a simple command writes, by its name, and those it puts another file in place of.
fn written<'a>(name: &str, rest: &[&'a str]) -> (Vec<&'a str>, Vec<&'a str>) {
    let (mut operands, mut target, mut in_place, mut scripted) = (Vec::new(), None, false, false);
    let mut follows = false;
    let mut rest = rest.iter().copied().peekable();
    while let Some(word) = rest.next() {
        if word == "--" {
            operands.extend(rest.by_ref());
        } else if word.len() > 1 && word.starts_with('-') {
            // The last letter of `-rt` or `-pm` is the one that takes the next word.
            let last = word.chars().last().filter(|_| !word.starts_with("--"));
            let joined = ["--target-directory=", "-t"]
                .iter()
                .find_map(|o| word.strip_prefix(o));
            match (name, last) {
                ("cp" | "mv", _) if joined.is_some_and(|d| !d.is_empty()) => target = joined,
                ("cp" | "mv", _) if last == Some('t') || word == "--target-directory" => {
                    target = rest.next();
                }
                ("touch", Some('r' | 't' | 'd'))
                | ("mkdir", Some('m'))
                | ("cp" | "mv", Some('S')) => {
                    rest.next();
                }
                ("sed", _) => {
                    // An option and what is joined to it: `-ne`, `-es/a/b/`, `-i.bak`, `--file=x`.
                    let (option, joined) = match word.strip_prefix("--") {
                        Some(long) => long.split_once('=').unwrap_or((long, "")),
                        None => match word.find(['e', 'f', 'i']) {
                            Some(at) => (&word[at..=at], &word[at + 1..]),
                            None => continue,
                        },
                    };
                    match option {
                        "e" | "f" | "expression" | "file" => {
                            scripted = true;
                            if joined.is_empty() {
                                rest.next();
                            }
                        }
                        "follow-symlinks" => follows = true,
                        "i" | "in-place" => {
                            in_place = true;
                            // `-i ''` and `-i .bak` on a Mac: a suffix, where no script starts so.
                            let alone = option == "i" && joined.is_empty();
                            rest.next_if(|w| {
                                alone && (w.is_empty() || w.starts_with('.') && !w.contains('/'))
                            });
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        } else {
            operands.push(word);
        }
    }
    let mut replaces = Vec::new();
    let writes = match name {
        "rm" | "touch" | "mkdir" | "tee" => operands,
        // What it moves leaves its folder. A target that is surely a folder is not replaced.
        "mv" => {
            if let (None, [_, to]) = (target, &operands[..])
                && !matches!(to.rsplit('/').next(), Some("" | "."))
            {
                replaces.push(*to);
            }
            operands.into_iter().chain(target).collect()
        }
        "cp" => target.or(operands.last().copied()).into_iter().collect(),
        "sed" if in_place => {
            replaces = operands.split_off(usize::from(!scripted).min(operands.len()));
            match follows {
                true => std::mem::take(&mut replaces),
                false => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    (writes, replaces)
}

/// `~` or `$HOME` as the first part of a path, put in.
fn expand(word: &str, home: &str) -> String {
    let rest = ["~", "$HOME", "${HOME}"]
        .iter()
        .find_map(|h| word.strip_prefix(h));
    match rest.filter(|r| r.is_empty() || r.starts_with('/')) {
        Some(rest) => format!("{home}{rest}"),
        None => word.to_string(),
    }
}

/// The simple commands of a line, by their tokens; none when a quote is left open. A command
/// substitution stays inside its word, which then names nothing. A here-document's body, and
/// everything after the line that starts one, is not read; nor is anything after one that a quoted
/// substitution holds.
fn commands(line: &str) -> Option<Vec<Vec<Token>>> {
    let mut out: Vec<Vec<Token>> = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut chars = line.chars().peekable();
    let mut here = false;
    // A group ran to the end of the line, so no later one is looked for: that would read the rest
    // once for each. In a line this long none is.
    let mut open = line.len() > 32 * 1024;
    let flush = |out: &mut Vec<Vec<Token>>, word: &mut Option<String>| {
        if let (Some(w), Some(last)) = (word.take(), out.last_mut()) {
            last.push(Token::Word(w));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' | '`' => {
                let w = word.get_or_insert_default();
                // A backtick's mark stays, so the word names nothing.
                if c == '`' {
                    w.push(c);
                }
                loop {
                    match chars.next()? {
                        q if q == c => break,
                        q => w.push(q),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            '\n' => {}
                            e @ ('"' | '\\' | '$' | '`') => w.push(e),
                            e => w.extend(['\\', e]),
                        },
                        '$' if !open && chars.peek() == Some(&'(') => {
                            w.push('$');
                            let (end, rest) = group(&chars, '$');
                            match end {
                                End::Closed => {
                                    w.push('(');
                                    chars = rest;
                                }
                                End::Here => {
                                    flush(&mut out, &mut word);
                                    return Some(out);
                                }
                                End::Open => open = true,
                            }
                        }
                        q => w.push(q),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(e) => word.get_or_insert_default().push(e),
            },
            // `$'..'`, where a backslash keeps a quote.
            '$' if chars.next_if_eq(&'\'').is_some() => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        '\\' => w.push(chars.next()?),
                        q => w.push(q),
                    }
                }
            }
            '$' if chars.peek() == Some(&'(') => {
                let w = word.get_or_insert_default();
                w.push_str("$(");
                match (!open).then(|| group(&chars, '$')) {
                    Some((End::Closed, rest)) => chars = rest,
                    // Its parentheses alone, whatever quotes a body in it leaves open.
                    found => {
                        open |= matches!(found, Some((End::Open, _)));
                        let mut depth = 0usize;
                        for c in chars.by_ref() {
                            match c {
                                '(' => depth += 1,
                                ')' => depth -= 1,
                                _ => {}
                            }
                            if depth == 0 {
                                break;
                            }
                        }
                    }
                }
            }
            '#' if word.is_none() => while chars.next_if(|c| *c != '\n').is_some() {},
            '>' | '<' => {
                // `2>`: the digits before it name a stream, not a word.
                if word
                    .as_ref()
                    .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                flush(&mut out, &mut word);
                let doubled = chars.next_if_eq(&c).is_some();
                here |= c == '<' && doubled && chars.next_if_eq(&'<').is_none();
                let token = match c {
                    '>' => {
                        // `>&2` and `2>& -` copy or close a stream: the word is its number.
                        let stream = chars.next_if_eq(&'&').is_some() && {
                            let ends = |c: &char| c.is_whitespace() || ";|&()<>".contains(*c);
                            let word = chars.clone().skip_while(|c| matches!(c, ' ' | '\t'));
                            let word: String = word.take_while(|c| !ends(c)).collect();
                            let number = word.trim_end_matches('-');
                            number.chars().all(|c| c.is_ascii_digit())
                        };
                        chars.next_if_eq(&'|');
                        if stream { Token::From } else { Token::To }
                    }
                    _ => Token::From,
                };
                out.last_mut()?.push(token);
            }
            '&' if chars.peek() == Some(&'>') => flush(&mut out, &mut word),
            ';' | '|' | '&' | '(' | ')' | '\n' => {
                flush(&mut out, &mut word);
                if c == '\n' && here {
                    return Some(out);
                }
                out.push(Vec::new());
                // `(( a > b ))` is arithmetic; `((a) b)` is two subshells.
                if c == '(' && !open && chars.peek() == Some(&'(') {
                    let (end, mut rest) = group(&chars, '(');
                    open = end == End::Open;
                    if end == End::Closed && rest.peek() == Some(&')') {
                        chars = rest;
                    }
                }
            }
            c if c.is_whitespace() => flush(&mut out, &mut word),
            c => word.get_or_insert_default().push(c),
        }
    }
    flush(&mut out, &mut word);
    Some(out)
}

#[derive(PartialEq)]
enum End {
    Closed,
    /// A here-document starts in it.
    Here,
    /// It runs to the end of the line.
    Open,
}

/// How the group that starts at the `(` next in `chars` ends, and what is left there. `before` is
/// what stands before it: a `(` after another one is arithmetic, where `<<` is a shift. What waits
/// to be closed is kept in a list, so a line of any depth runs out of no stack.
fn group<'a>(chars: &Peekable<Chars<'a>>, before: char) -> (End, Peekable<Chars<'a>>) {
    const ARITHMETIC: char = '+';
    let mut chars = chars.clone();
    let (mut waiting, mut last) = (Vec::new(), before);
    while let Some(c) = chars.next() {
        match (waiting.last().copied(), c) {
            (_, '\\') => _ = chars.next(),
            (Some('"'), '(') if last == '$' => waiting.push('('),
            (Some('"'), c) if c != '"' => {}
            (Some('"'), _) | (_, ')') => _ = waiting.pop(),
            (_, '"') => waiting.push('"'),
            (_, '\'') => _ = chars.find(|c| *c == '\''),
            (_, '#') if last.is_whitespace() => while chars.next_if(|c| *c != '\n').is_some() {},
            (Some(ARITHMETIC), '(') if last != '$' => waiting.push(ARITHMETIC),
            (_, '(') => waiting.push(if last == '(' { ARITHMETIC } else { '(' }),
            // `<<`, but neither `<<<` nor a shift.
            (top, '<')
                if chars.next_if_eq(&'<').is_some()
                    && chars.next_if_eq(&'<').is_none()
                    && top != Some(ARITHMETIC) =>
            {
                return (End::Here, chars);
            }
            _ => {}
        }
        if waiting.is_empty() {
            return (End::Closed, chars);
        }
        last = c;
    }
    (End::Open, chars)
}
