//! A password given to a command, as a terminal title shows the line typed.

use super::{SECRET, Span, quoted};

/// Flags whose next word is a secret, whatever the program.
const FLAGS: &[&str] = &["--password", "--passwd", "--passphrase", "--token"];

/// Programs with a short flag of their own for a password.
const PROGRAMS: &[&str] = &[
    "curl",
    "mysql",
    "mysqldump",
    "mariadb",
    "sshpass",
    "redis-cli",
];

/// What the word after a flag holds.
enum Next {
    Secret,
    /// `user:password`; a user alone is asked for the password, so it holds none.
    UserPass,
}

pub(super) fn commands(s: &str, spans: &mut Vec<Span>) {
    for line in s.lines() {
        let mut program = "";
        let mut next = None;
        for word in line.split_whitespace() {
            let at = word.as_ptr() as usize - s.as_ptr() as usize;
            if let Some(held) = next.take()
                && !word.starts_with('-')
            {
                if matches!(held, Next::Secret) || holds_password(word) {
                    hide(s, at, word.len(), spans);
                }
                continue;
            }
            let base = word.rsplit('/').next().unwrap_or(word);
            if PROGRAMS.contains(&base) {
                program = base;
                continue;
            }
            if FLAGS.contains(&word) {
                next = Some(Next::Secret);
                continue;
            }
            // The value may be glued to its two byte flag.
            let glued = word.get(2..).filter(|v| !v.is_empty());
            match (program, word.get(..2), glued) {
                _ if matches!(word, "|" | "&&" | ";") => program = "",
                ("curl", _, _) if word == "--user" => next = Some(Next::UserPass),
                ("curl", Some("-u"), None) => next = Some(Next::UserPass),
                ("curl", Some("-u"), Some(v)) if holds_password(v) => {
                    hide(s, at + 2, v.len(), spans);
                }
                // `mysql -p name` asks for the password and takes `name` as the database.
                ("mysql" | "mysqldump" | "mariadb", Some("-p"), Some(v)) => {
                    hide(s, at + 2, v.len(), spans);
                }
                // Only the first `-p` is sshpass's: a later one is the port of its ssh.
                ("sshpass", Some("-p"), _) => {
                    match glued {
                        Some(v) => hide(s, at + 2, v.len(), spans),
                        None => next = Some(Next::Secret),
                    }
                    program = "";
                }
                // sshpass's own flags end where the command it runs begins.
                ("sshpass", _, _) if !word.starts_with('-') => program = "",
                ("redis-cli", _, _) if word == "-a" => next = Some(Next::Secret),
                _ => {}
            }
        }
    }
}

fn holds_password(word: &str) -> bool {
    word.split_once(':').is_some_and(|(_, p)| !p.is_empty())
}

/// The value at `at`: all a quote there holds, else the word of `len` bytes.
fn hide(s: &str, at: usize, len: usize, spans: &mut Vec<Span>) {
    let (start, end) = quoted(s, at).unwrap_or((at, at + len));
    if end > start {
        spans.push((start..end, SECRET));
    }
}
