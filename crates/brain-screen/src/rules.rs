//! What gates a window beyond the probe's own answers. So far the clients on the person's never
//! list, as a title names them. The private folders, documents, apps and sites follow, and nothing
//! calls this until they do. If the list or the client directory cannot be read there are no rules.
//!
//! In doubt nothing is recorded: a title is read as it is typed, and again with every mark that is
//! not a plain letter or digit as a space, and either reading gates.

use std::collections::BTreeSet;

use brain_hours::{Directory, fold};
use brain_index::people::is_filler;
use brain_note::norm;
use brain_note::script::written_unspaced;
use brain_platform::screen::{host_in_letters, normalise_host, split_web_url};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

use crate::store::Store;
use crate::types::Kind;

/// The source that could not be read: `never` or `directory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable {
    pub what: &'static str,
}

/// What the rules hold a window back as. Carries nothing of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gated {
    Client,
}

#[derive(Debug)]
pub struct Rules {
    /// Every never client's names, domains and contacts, from its row and the directory, as
    /// [`words`] gives them.
    clients: Vec<String>,
    /// The never clients' names that fold to no word, as [`as_written`] gives them.
    client_marks: Vec<String>,
}

impl Rules {
    /// `directory` is the client directory as it was read, or why it could not be.
    pub fn load(store: &Store, directory: &anyhow::Result<Directory>) -> Result<Rules, Unreadable> {
        let never = store.never().map_err(|_| Unreadable { what: "never" })?;
        let unreadable = Unreadable { what: "directory" };
        let directory = directory.as_ref().map_err(|_| unreadable)?;
        let mut rules = Rules {
            clients: Vec::new(),
            client_marks: Vec::new(),
        };
        for row in never.into_iter().filter(|row| row.kind == Kind::Client) {
            let mut said = row.names;
            if let Some(c) = directory.client(&row.key) {
                let now = [&c.name].into_iter().chain(&c.domains).chain(&c.contacts);
                said.extend(now.cloned());
            }
            let hosts: Vec<String> = said.iter().filter_map(|n| host(n)).collect();
            let count = |r: &Rules| r.clients.len() + r.client_marks.len();
            let before = count(&rules);
            // A domain typed as an address or under www is found in a title by its host, in
            // ASCII and in the letters it stands for.
            let letters: Vec<String> = hosts.iter().map(|h| host_in_letters(h)).collect();
            for name in said.iter().chain(&hosts).chain(&letters) {
                found_by(name, &mut rules.clients, &mut rules.client_marks);
            }
            // A client row that names nothing would gate nothing, silently.
            if count(&rules) == before {
                return Err(unreadable);
            }
        }
        Ok(rules)
    }

    /// A never client named in `text`.
    pub fn title(&self, text: &str) -> Option<Gated> {
        let folded = readings(text);
        let written = written_ways(text);
        let word = |w: &String| folded.iter().any(|f| f.contains(w.as_str()));
        let mark = |m: &String| written.iter().any(|w| w.contains(m.as_str()));
        (self.clients.iter().any(word) || self.client_marks.iter().any(mark))
            .then_some(Gated::Client)
    }
}

/// A character that shows as nothing: a soft hyphen, a zero width space, a Hangul filler.
fn hidden(c: char) -> bool {
    is_filler(c) || get_general_category(c) == GeneralCategory::Format
}

/// Part of the word it is typed in: an accent, or a letter or decimal digit that is not another
/// one drawn differently. A mark that decomposes to an accent first (Thai and Lao am) is a letter
/// of its word.
fn plain(c: char) -> bool {
    use GeneralCategory::*;
    let itself = || {
        let one = || std::iter::once(c);
        one().nfkd().eq(one().nfd()) || one().nfkd().next().is_some_and(is_combining_mark)
    };
    match get_general_category(c) {
        NonspacingMark | SpacingMark => true,
        UppercaseLetter | LowercaseLetter | TitlecaseLetter | OtherLetter | DecimalNumber => {
            itself()
        }
        _ => false,
    }
}

/// `text` with every mark a person sees (a grapheme cluster) that is not all [`plain`] as a space.
fn spaced(text: &str) -> String {
    text.graphemes(true)
        .map(|mark| if mark.chars().all(plain) { mark } else { " " })
        .collect()
}

/// Every way `text` folds: as it is typed or with its signs as spaces, and a hidden character as
/// a space or not there. Hangul is put together again, so a syllable is
/// compared whole: unfolded to jamo, 기아 begins 기안서.
fn readings(text: &str) -> BTreeSet<String> {
    let shown = text.replace(hidden, "");
    [text, &shown]
        .iter()
        .flat_map(|t| [fold(t), fold(&spaced(t))])
        .map(|f| scripts_apart(&norm::fold(&f)))
        .collect()
}

/// `text` as a name is held as written: in either Unicode form, without hidden characters or the
/// selectors that only choose how a symbol is drawn.
fn as_written(text: &str) -> String {
    let drawn = |c| hidden(c) || matches!(c, '\u{fe00}'..='\u{fe0f}');
    norm::fold(text).replace(drawn, "")
}

/// `text` as [`as_written`] gives it, and again with each compatibility form (a full width or
/// small sign) as the plain one: both ways a mark, and the text it is looked for in, are read. A
/// whole name is read the first way alone: a folder typed `E！` holds the word `e`, which the
/// second would make the mark `e!`.
fn written_ways(text: &str) -> [String; 2] {
    [
        as_written(text),
        as_written(&text.nfkc().collect::<String>()),
    ]
}

/// A symbol a name is told apart by (`C++`, `C#`, `A+`, `E!`, `5%`, a key cap, the drive `C:`),
/// as the punctuation around a name is not.
fn symbol(c: char) -> bool {
    use GeneralCategory::*;
    matches!(c, '*' | '#' | ':' | '!' | '%' | '\u{20e3}')
        || matches!(
            get_general_category(c),
            MathSymbol | CurrencySymbol | ModifierSymbol | OtherSymbol
        )
}

/// A name as it is found in folded text: a reading of it, with a space on each side that a word
/// ends, and none beside a script written without spaces, so it is found whole. `None` for a
/// reading with no word.
fn words(folded: &str) -> Option<String> {
    let words = folded.trim();
    if words.is_empty() {
        return None;
    }
    let start = if words.starts_with(written_unspaced) {
        ""
    } else {
        " "
    };
    // A Korean particle is written against the name before it.
    let end = if words.ends_with(|c| written_unspaced(c) || hangul(c)) {
        ""
    } else {
        " "
    };
    Some(format!("{start}{words}{end}"))
}

/// The host a client's domain covers, however it was typed: an address, `*.` or `.` before
/// it, or `www.`. `None` for a name or a contact.
fn host(name: &str) -> Option<String> {
    let name = name.trim().trim_start_matches('@');
    let host = match split_web_url(name) {
        Some((host, _)) => host,
        None => normalise_host(name.split('/').next()?),
    };
    let host = host.trim_start_matches("*.").trim_start_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.contains('.').then(|| host.to_string())
}

/// Folded text with a space wherever scripts written without spaces, Hangul and the rest meet, so
/// a name written against kana, Han or a Korean particle (`Kea Joineryの見積`) ends at a word as
/// it would at a space, and none between two letters of a script written without spaces, which
/// are written with a space or without.
fn scripts_apart(folded: &str) -> String {
    let mut out = String::with_capacity(folded.len());
    let mut was: Option<(bool, bool)> = None;
    let mut gap = false;
    for c in folded.chars() {
        if c == ' ' {
            gap = true;
            continue;
        }
        let now = (written_unspaced(c), hangul(c));
        let kept = gap && !(was.is_some_and(|w| w.0) && now.0);
        if kept || (!gap && was.is_some_and(|w| w != now)) {
            out.push(' ');
        }
        out.push(c);
        (was, gap) = (Some(now), false);
    }
    if gap {
        out.push(' ');
    }
    out
}

/// Folded text without the spaces between Hangul, which a Korean name is written with or without.
fn hangul_joined(folded: &str) -> String {
    let mut out = String::new();
    for word in folded.split_whitespace() {
        if !(out.ends_with(hangul) && word.starts_with(hangul)) {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// A name's words, or when it has none, its symbols as written. One letter or digit beside a
/// symbol (`C++`, `A+`) is no word, or it would gate every `main.c`: the two are held as written,
/// without the signs and punctuation around them. A letter that can be a word by itself, of
/// Hangul or a script written without spaces, stays one.
fn found_by(name: &str, words_of: &mut Vec<String>, marks: &mut Vec<String>) {
    let written = as_written(name.trim());
    // A sign that stands for a letter or digit is no part of the name's symbols. U+20E3 is what
    // tells a key cap from its digit.
    let sign = |c: char| !plain(c) && std::iter::once(c).nfkd().any(char::is_alphanumeric);
    let around = |c| (sign(c) && c != '\u{20e3}') || !(c.is_alphanumeric() || symbol(c));
    let bare = written.trim_matches(around);
    let lone = |w: &String| {
        let mut letters = w.trim().chars();
        let one = letters.next().filter(|_| letters.next().is_none());
        bare.contains(symbol) && one.is_some_and(|c| !written_unspaced(c) && !hangul(c))
    };
    let read = readings(name);
    let joined = read.iter().map(|f| hangul_joined(f));
    let (dropped, found): (BTreeSet<_>, BTreeSet<_>) = (read.iter().cloned().chain(joined))
        .filter_map(|f| words(&f))
        .partition(lone);
    let mark = if dropped.is_empty() { &written } else { bare };
    if (!dropped.is_empty() || found.is_empty()) && !mark.is_empty() {
        // Kept as it is: folded again, a letter and its accent could compose.
        let [_, plain] = written_ways(mark);
        marks.extend([mark.to_string(), plain]);
    }
    words_of.extend(found);
}

/// Hangul as [`readings`] leaves it: syllables, and the jamo of Old Korean that make none.
fn hangul(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0xA960..=0xA97F | 0xAC00..=0xD7FF)
}
