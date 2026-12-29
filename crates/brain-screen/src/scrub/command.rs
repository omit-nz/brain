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
const LOGINS: &[(&str, &str)] = &[("docker", "login"), ("az", "login")];

/// Once one of those programs is given a flag, all that follows its name on the line is hidden.
pub(super) fn commands(s: &str, spans: &mut Vec<Span>) {
    for line in s.lines() {
        let line_end = line.as_ptr() as usize - s.as_ptr() as usize + line.len();
        let mut before = "";
        let mut secret = false;
        for word in line.split_whitespace() {
            let at = word.as_ptr() as usize - s.as_ptr() as usize;
            if secret && !word.starts_with('-') {
                hide(s, at, word.len(), spans);
            }
            secret = FLAGS.contains(&word);
            let base = word.rsplit('/').next().unwrap_or(word);
            if PROGRAMS.contains(&base) || LOGINS.contains(&(before, base)) {
                let rest = s[at + word.len()..line_end].trim();
                // A `-` alone parts a page's name from its site's.
                if rest
                    .split_whitespace()
                    .any(|w| w.len() > 1 && w.starts_with('-'))
                {
                    let from = rest.as_ptr() as usize - s.as_ptr() as usize;
                    spans.push((from..from + rest.len(), SECRET));
                    break;
                }
            }
            before = base;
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
