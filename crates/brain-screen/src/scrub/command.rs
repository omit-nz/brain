//! A password given to a command, as a terminal title shows the line typed.

use super::{SECRET, Span, quoted};

/// Flags whose next word is a secret, whatever the program.
const FLAGS: &[&str] = &[
    "--password",
    "--passwd",
    "--passphrase",
    "--token",
    "--api-key",
    "--client-secret",
];

/// Programs that take a password on their line, each with too many ways to write it to list.
const PROGRAMS: &[&str] = &[
    "curl",
    "wget",
    "mysql",
    "mysqldump",
    "mariadb",
    "mongosh",
    "sqlcmd",
    "ldapsearch",
    "sshpass",
    "redis-cli",
    "zip",
];

/// The same, where the program is named by two words.
const LOGINS: &[&str] = &["docker login", "az login"];

/// What may stand right before a program's name, besides a space: `sh -c "curl`, `$(curl`,
/// `body|curl`, `/usr/bin/curl`.
const BEFORE: &[char] = &['"', '\'', '`', '(', '[', '{', '/', '|', '&', ';'];

/// Once one of those programs is given a flag, all that follows its name on the line is hidden.
pub(super) fn commands(s: &str, spans: &mut Vec<Span>) {
    for line in s.lines() {
        let mut secret = false;
        for word in line.split_whitespace() {
            if secret && !word.starts_with('-') {
                let at = word.as_ptr() as usize - s.as_ptr() as usize;
                hide(s, at, word.len(), spans);
            }
            secret = FLAGS.contains(&word);
        }
        for name in PROGRAMS.iter().chain(LOGINS) {
            // The first place the name stands alone: a flag after a later one is after it too.
            let Some((at, _)) = line.match_indices(name).find(|&(i, _)| {
                (i == 0 || line[..i].ends_with(|c: char| c.is_whitespace() || BEFORE.contains(&c)))
                    && line[i + name.len()..].starts_with(char::is_whitespace)
            }) else {
                continue;
            };
            let rest = line[at + name.len()..].trim();
            // A `-` alone parts a page's name from its site's.
            if rest
                .split_whitespace()
                .any(|w| w.len() > 1 && w.starts_with('-'))
            {
                let from = rest.as_ptr() as usize - s.as_ptr() as usize;
                spans.push((from..from + rest.len(), SECRET));
            }
        }
    }
}

/// The value at `at`: all a quote there holds, else the word of `len` bytes.
fn hide(s: &str, at: usize, len: usize, spans: &mut Vec<Span>) {
    let (start, end) = quoted(s, at).unwrap_or((at, at + len));
    if end > start {
        spans.push((start..end, SECRET));
    }
}
