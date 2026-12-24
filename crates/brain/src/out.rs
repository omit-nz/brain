//! Text from notes reaches a terminal only through here. A note is written by whoever wrote it,
//! so its escape sequences could retitle the window, rewrite earlier lines or worse.

use std::io::Write as _;
use std::iter::Peekable;
use std::str::Chars;

use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;

/// Names a note brain lost track of: `name` is its path as the reader is shown one.
pub fn lost(name: &str, l: &brain_index::store::Lost) -> String {
    let what = match l.what.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    let day = l.gone_at.to_zoned(jiff::tz::TimeZone::system()).date();
    format!("brain lost track of {name}, which you had {what}; it went {day}.")
}

/// What a reader says while brain has no record of the notes to answer from: a writer holding
/// `writer.lock` is making it, or none is running to make it and `idle` says what then.
pub fn updating(dirs: &Dirs, idle: impl FnOnce() -> String) -> String {
    if writer_at_work(dirs) {
        return "brain is updating its record of your notes; ask again in a moment".into();
    }
    idle()
}

/// A daemon, or another command that writes.
pub fn writer_at_work(dirs: &Dirs) -> bool {
    Lock::is_held(&dirs.data.join(brain_index::files::WRITER_LOCK))
}

/// What a person at a terminal is told to do when no writer is making the record.
pub fn make_the_record() -> String {
    let how = if brain_platform::service::SUPPORTED {
        "start brain with `brain start`, or run `brain index`"
    } else {
        "run `brain index`"
    };
    format!("brain needs to update its record of your notes: {how}")
}

/// A line for the terminal brain runs in, written and never printed: `eprintln!` panics where
/// standard error's reader has gone, which would fail a call that was made.
pub fn on_terminal(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// `text` with every escape sequence and every C0 and C1 control character removed, except
/// newline and tab.
pub fn terminal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => skip_csi(&mut chars),
                Some(']' | 'P' | 'X' | '^' | '_') => skip_string(&mut chars),
                _ => {}
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => skip_string(&mut chars),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A control sequence: parameter and intermediate bytes, then one final byte.
fn skip_csi(chars: &mut Peekable<Chars<'_>>) {
    for c in chars.by_ref() {
        if !('\u{20}'..='\u{3f}').contains(&c) {
            return;
        }
    }
}

/// An operating-system command or other string, ended by BEL or the string terminator.
fn skip_string(chars: &mut Peekable<Chars<'_>>) {
    while let Some(c) = chars.next() {
        match c {
            '\u{7}' | '\u{9c}' => return,
            '\u{1b}' if chars.peek() == Some(&'\\') => {
                chars.next();
                return;
            }
            _ => {}
        }
    }
}
