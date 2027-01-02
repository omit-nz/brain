//! What gates a window beyond the probe's own answers. So far the clients on the person's never
//! list, as a title names them. The private folders, documents, apps and sites follow, and nothing
//! calls this until they do. If the list or the client directory cannot be read there are no rules.
//!
//! In doubt nothing is recorded: while a client is listed, a title with one mark that folds to a
//! letter or digit and is not a plain one (`™`, `①`, a key cap) is gated, since it cannot be read
//! for sure. A letter in a square folds to nothing and is not seen. A listed name that holds
//! such a mark is also read with the mark as a space, so `Moa Signs™` is found as `Moa Signs`. It
//! is not found without the mark when the rest is symbols alone (`!!!™`) or one letter beside one
//! (`Q®`), nor written closed up where the mark stood between letters (`Acme™Labs` as `AcmeLabs`).
//!
//! A word written against a name is read past for Hangul and scripts written without spaces, and
//! before a name in Arabic (the article's alef dropped) or Hebrew. Every other change a language
//! makes to a name (other joined words, endings, inflected forms) follows with what takes an
//! entry apart.
//!
//! Each entry is held whole, as it is typed. What takes an entry apart (legal endings, hosts in
//! both forms, addresses, persons) follows, with a title's escapes written out (`%20`, `&amp;`).
//! Nothing calls this until they and the private folders, apps and sites do.
//!
//! A never client's project word signs name it too, whole, when they are two words or more. One
//! word may be an ordinary one, so it is left out.

use std::collections::BTreeSet;

use brain_hours::{Directory, SignKind, fold};
use brain_names::UNSEEN;
use brain_note::norm;
use brain_note::script::written_unspaced;
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::store::Store;
use crate::types::Kind;

/// The source that could not be read: `directory`, or `never` for the list or a client on it
/// that names nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable {
    pub what: &'static str,
}

/// What the rules hold a window back as. Carries nothing of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gated {
    Client,
}

pub struct Rules {
    /// Every never client's names, domains and contacts, from its row and the directory, as
    /// [`words`] gives them.
    clients: Vec<String>,
    /// The never clients' names held as written (no word, or one letter beside a symbol), as
    /// [`as_written`] gives them.
    client_marks: Vec<String>,
}

/// Shows no name: what is held never reaches a log.
impl std::fmt::Debug for Rules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rules").finish_non_exhaustive()
    }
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
            // The words that place a title on one of the client's projects name the client too.
            // One word alone may be an ordinary one.
            let projects = directory.projects.iter();
            let signs = projects
                .filter(|p| p.client_id == row.key)
                .flat_map(|p| &p.signs);
            // Words are those typed apart: `Node.js` is one.
            let two = |v: &str| {
                let typed = v.split_whitespace();
                typed
                    .filter(|w| !fold(w).trim().is_empty())
                    .nth(1)
                    .is_some()
            };
            let words = signs.filter(|s| s.kind == SignKind::Word && two(&s.value));
            said.extend(words.map(|s| s.value.clone()));
            let count = |r: &Rules| r.clients.len() + r.client_marks.len();
            let before = count(&rules);
            for name in &said {
                found_by(name, &mut rules.clients, &mut rules.client_marks);
            }
            // A client row that names nothing would gate nothing, silently.
            if count(&rules) == before {
                return Err(Unreadable { what: "never" });
            }
        }
        Ok(rules)
    }

    /// A never client named in `text`, or a `text` that cannot be read for sure.
    pub fn title(&self, text: &str) -> Option<Gated> {
        if self.clients.is_empty() && self.client_marks.is_empty() {
            return None;
        }
        let shown = text.replace(hidden, "");
        if unsure(&shown) {
            return Some(Gated::Client);
        }
        let folded = readings(&[text, &shown]);
        let written = written_ways(text);
        let word = |w: &String| folded.iter().any(|f| f.contains(w.as_str()));
        let mark = |m: &String| written.iter().any(|w| w.contains(m.as_str()));
        (self.clients.iter().any(word) || self.client_marks.iter().any(mark))
            .then_some(Gated::Client)
    }
}

/// A character that is no part of what a word says: one that shows as nothing, and the strokes
/// that only stretch an Arabic or N'Ko word (tatweel, lajanyalan).
fn hidden(c: char) -> bool {
    matches!(c, '\u{640}' | '\u{7fa}') || UNSEEN.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Part of the word it is typed in: an accent, or a letter or decimal digit that is not another
/// one drawn differently. In a script written without spaces, and in the full and half width
/// forms, such a letter is still the letter of its word, and so are the half width voiced marks. Half width
/// Hangul is not: it does not fold back to the syllable it spells.
fn plain(c: char) -> bool {
    use GeneralCategory::*;
    let itself = || {
        let one = || std::iter::once(c);
        written_unspaced(c) || matches!(c, '\u{ff00}'..='\u{ffa0}') || one().nfkd().eq(one().nfd())
    };
    match get_general_category(c) {
        NonspacingMark | SpacingMark => true,
        _ if matches!(c, '\u{ff9e}' | '\u{ff9f}') => true,
        UppercaseLetter | LowercaseLetter | TitlecaseLetter | OtherLetter | DecimalNumber => {
            itself()
        }
        _ => false,
    }
}

/// `text` with every mark a person sees (a grapheme cluster) that is not all [`plain`] as a space.
/// An `&` in any form stays, since it folds to the word and.
fn spaced(text: &str) -> String {
    text.graphemes(true)
        .map(|mark| if sign(mark) { " " } else { mark })
        .collect()
}

/// A mark that [`spaced`] takes out.
fn sign(mark: &str) -> bool {
    !(mark.nfkd().eq("&".chars()) || mark.chars().all(plain))
}

/// Whether `text` holds a sign that folds to a letter or digit.
fn unsure(text: &str) -> bool {
    text.graphemes(true)
        .any(|mark| sign(mark) && !fold(mark).trim().is_empty())
}

/// Every way these texts fold. Hangul is put together again, so a syllable is compared whole:
/// unfolded to jamo, 투이 begins 투인서.
fn readings(texts: &[&str]) -> BTreeSet<String> {
    (texts.iter())
        .map(|t| scripts_apart(&norm::fold(&fold(t))))
        .collect()
}

/// `text` as a name is held as written: in either Unicode form, without hidden characters, among
/// them the selectors that only choose how a symbol is drawn.
fn as_written(text: &str) -> String {
    norm::fold(text).replace(hidden, "")
}

/// `text` as [`as_written`] gives it, and again with each compatibility form (a full width or
/// small sign) as the plain one: both ways a mark, and the text it is looked for in, are read. A
/// whole name is read the first way alone: a name typed `E！` holds the word `e`, which the
/// second would make the mark `e!`.
fn written_ways(text: &str) -> [String; 2] {
    [
        as_written(text),
        as_written(&text.nfkc().collect::<String>()),
    ]
}

/// A symbol a name is told apart by (`C++`, `C#`, `A+`, `E!`, `5%`, a key cap),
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
/// ends, and none beside Hangul or a script written without spaces, where a particle or a company
/// form is written against it, and none before Arabic or Hebrew, where "for" and "and" are.
/// The Arabic article loses its alef behind "for", so a name is looked for without it.
/// `None` for a reading with no word.
fn words(folded: &str) -> Option<String> {
    let words = folded.trim();
    if words.is_empty() {
        return None;
    }
    let article = words.strip_prefix('\u{627}');
    // One letter left over would read as a lone letter beside a symbol, which is no word.
    let words = article.filter(|r| r.starts_with('\u{644}') && r.chars().nth(1).is_some());
    let words = words.unwrap_or(folded.trim());
    let unspaced = |c| written_unspaced(c) || hangul(c);
    let attached = |c| unspaced(c) || prefixing(c);
    let start = if words.starts_with(attached) { "" } else { " " };
    let end = if words.ends_with(unspaced) { "" } else { " " };
    Some(format!("{start}{words}{end}"))
}

/// Arabic or Hebrew, which write a short word such as "for" against the one after it.
fn prefixing(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x06FF | 0x0750..=0x077F | 0x0870..=0x08FF)
}

/// Folded text with a space wherever scripts written without spaces, Hangul, Arabic or Hebrew and
/// the rest meet, so a name written against kana, Han or a Korean particle (`Kea Joineryの見積`) ends at a word as
/// it would at a space, and none between two letters of a script written without spaces, or two of
/// Hangul, which are written with a space or without.
fn scripts_apart(folded: &str) -> String {
    let mut out = String::with_capacity(folded.len());
    let mut was: Option<(bool, bool, bool)> = None;
    let mut gap = false;
    for c in folded.chars() {
        if c == ' ' {
            gap = true;
            continue;
        }
        let now = (written_unspaced(c), hangul(c), prefixing(c));
        let kept = gap && !(was == Some(now) && (now.0 || now.1));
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

/// A name's words, or when it has none, its symbols as written. One letter or digit beside a
/// symbol (`C++`, `A+`) is no word, or it would gate every `main.c`: the two are held as written,
/// without the signs and punctuation around them. A letter that can be a word by itself, of
/// Hangul or a script written without spaces, stays one.
fn found_by(name: &str, words_of: &mut Vec<String>, marks: &mut Vec<String>) {
    let written = as_written(name.trim());
    // A character that folds to a letter or digit is no part of the name's symbols.
    let drawn = |c: char| !plain(c) && std::iter::once(c).nfkd().any(char::is_alphanumeric);
    let around = |c| drawn(c) || !(c.is_alphanumeric() || symbol(c));
    let bare = written.trim_matches(around);
    let lone = |w: &String| {
        let mut letters = w.trim().chars();
        let one = letters.next().filter(|_| letters.next().is_none());
        bare.contains(symbol) && one.is_some_and(|c| !written_unspaced(c) && !hangul(c))
    };
    // A name with a sign in it is read with the sign and without.
    let shown = name.replace(hidden, "");
    let read = readings(&[name, &shown, &spaced(&shown)]);
    let (dropped, found): (BTreeSet<_>, BTreeSet<_>) =
        read.iter().filter_map(|f| words(f)).partition(lone);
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
