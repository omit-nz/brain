//! What brain's feeds share: the week a pull reads, text from a service made safe for a note,
//! the HTTP client and how much of an answer it reads, what the person types at `connect`, what a
//! `connect` that stops leaves kept, and how a week's note is saved and said. Each feed (`zernio`,
//! `umami`) holds only what is its own.

use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::Duration;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use zeroize::Zeroizing;

use crate::import::provider::{Outcome, Rendered};

/// Monday to Sunday, in the person's time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Week {
    pub monday: Date,
}

impl Week {
    pub(crate) fn of(day: Date) -> Week {
        let back = i64::from(day.weekday().to_monday_zero_offset());
        Week {
            monday: day.checked_sub(back.days()).unwrap_or(day),
        }
    }

    /// The week before the one `today` is in: the last whole week.
    pub(crate) fn last(today: Date) -> Week {
        Week::of(today.checked_sub(7.days()).unwrap_or(today))
    }

    /// `day` if given, else the last whole week before `now` in `tz`.
    pub(crate) fn asked(day: Option<Date>, now: Timestamp, tz: &TimeZone) -> Week {
        day.map_or(Week::last(now.to_zoned(tz.clone()).date()), Week::of)
    }

    /// As `2026-W51`.
    pub(crate) fn label(&self) -> String {
        let iso = self.monday.iso_week_date();
        format!("{}-W{:02}", iso.year(), iso.week())
    }

    pub(crate) fn sunday(&self) -> Date {
        self.monday.checked_add(6.days()).unwrap_or(self.monday)
    }

    pub(crate) fn holds(&self, at: Timestamp, tz: &TimeZone) -> bool {
        let day = at.to_zoned(tz.clone()).date();
        day >= self.monday && day <= self.sunday()
    }

    /// The week in milliseconds since the epoch, both ends in it: from the first moment of
    /// Monday in `tz` to the last millisecond before the next Monday begins, so a week holding a
    /// change of the clocks is 167 or 169 hours.
    pub(crate) fn millis(&self, tz: &TimeZone) -> anyhow::Result<(i64, i64)> {
        let start = self.monday.to_zoned(tz.clone())?.timestamp();
        let next = self.monday.checked_add(7.days())?.to_zoned(tz.clone())?;
        Ok((
            start.as_millisecond(),
            next.timestamp().as_millisecond() - 1,
        ))
    }
}

/// `text` on one line, safe in one table cell, and never read as a link, a tag or a terminal
/// control: terminal controls are taken out, a `|` would end the cell, `[[` would open a wikilink
/// in brain's notes, and a `#` would let a stranger's text tag the whole note (`#no-ai` in a body
/// keeps the note from every model). Square brackets become round ones outright, since taking
/// one bracket off a run only shortens it (`[[[x]]]` would still hold `[[x]]`).
/// White space parts words, a carriage return among it: it is made a space before the controls
/// go, and `terminal` leaves no control but the newline and tab the split takes.
pub(crate) fn cell(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .collect();
    crate::out::terminal(&spaced)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
        .replace('[', "(")
        .replace(']', ")")
        .replace('#', "")
}

/// `text` as `cell` makes it, cut to at most `most` characters, the `...` that says so included.
/// Take any secret out before: a cut can split one so it no longer matches.
pub(crate) fn one_line(text: &str, most: usize) -> String {
    cut(cell(text), most)
}

/// `line` cut to at most `most` characters, the `...` that says so included.
pub(crate) fn cut(line: String, most: usize) -> String {
    if line.chars().count() <= most {
        return line;
    }
    let cut: String = line.chars().take(most.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

/// The most of one answer a feed reads; no service's page comes near it.
pub(crate) const BODY_MOST: usize = 16 << 20;

/// Why a call gave brain no answer to read.
#[derive(Debug)]
pub(crate) enum Fault {
    /// No answer came back.
    Unreached(String),
    /// One came back and could not be read: too large, or broken off before its end.
    Unread(String),
}

/// The HTTP client every feed calls through: a 30 second timeout, and no redirect followed, so
/// what a call carries is never sent to another host.
pub(crate) fn http() -> anyhow::Result<reqwest::blocking::Client> {
    http_waiting(Duration::from_secs(30))
}

/// The feeds' client, waiting at most `timeout` for an answer.
pub(crate) fn http_waiting(timeout: Duration) -> anyhow::Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// What the client's own errors say, with the URL taken out: a URL can hold a secret.
pub(crate) fn unreached(e: reqwest::Error) -> Fault {
    Fault::Unreached(e.without_url().to_string())
}

/// An answer's body, read up to `BODY_MOST` and refused past it, so a huge answer is never held.
/// Bytes that are not text become U+FFFD, so the status still decides what the answer is.
pub(crate) fn body_of(from: impl io::Read) -> Result<String, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    from.take(BODY_MOST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > BODY_MOST {
        return Err(format!(
            "it was too large to read (over {} MB)",
            BODY_MOST >> 20
        ));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Blank lines skipped before an answer: the secret pasted with its own newline, then Enter.
const BLANKS_SKIPPED: usize = 3;

/// The answer to a question at `connect`: the first line that is not blank, past a few blank
/// ones. An empty answer is the end of input.
pub(crate) fn answer(input: &mut dyn Input) -> io::Result<String> {
    let mut line = input.line()?;
    for _ in 0..BLANKS_SKIPPED {
        // An empty read is the end of input, not a blank line.
        if line.is_empty() || !line.trim().is_empty() {
            break;
        }
        line = input.line()?;
    }
    Ok(line)
}

/// Where a feed keeps its secret: one item, named for the feed, under a service of the system's
/// secret store, or a fake in tests.
pub(crate) trait Items {
    fn store(&self, service: Service, name: &str, secret: &[u8]) -> io::Result<()>;
    fn load(&self, service: Service, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>;
    fn forget(&self, service: Service, name: &str) -> io::Result<()>;
}

/// This computer's secret store, for brain home `.0`.
pub(crate) struct System<'a>(pub &'a Dirs);

impl Items for System<'_> {
    fn store(&self, service: Service, name: &str, secret: &[u8]) -> io::Result<()> {
        secret::store_in(service, self.0, name, secret)
    }
    fn load(&self, service: Service, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        secret::load_in(service, self.0, name)
    }
    fn forget(&self, service: Service, name: &str) -> io::Result<()> {
        secret::forget_in(service, self.0, name)
    }
}

/// What field `key` of the note at `rel` under `root` says, if the note is there and says it. A
/// note that cannot be read says nothing: the import writer keeps what it cannot read.
pub(crate) fn held(root: &Path, rel: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(rel)).ok()?;
    brain_note::Split::parse(&text)
        .fm
        .ok()
        .flatten()?
        .words(key)
}

/// What the person types at `connect`: the secret, read hidden on a terminal, then answers.
pub(crate) trait Input {
    fn key(&mut self) -> io::Result<Zeroizing<String>>;
    fn line(&mut self) -> io::Result<String>;
}

/// Lines from a reader, as tests and piped input give them.
impl<R: BufRead> Input for R {
    fn key(&mut self) -> io::Result<Zeroizing<String>> {
        let mut line = Zeroizing::new(String::new());
        self.read_line(&mut line)?;
        Ok(line)
    }

    fn line(&mut self) -> io::Result<String> {
        let mut line = String::new();
        self.read_line(&mut line)?;
        Ok(line)
    }
}

/// Standard input: the secret with the terminal's echo off.
pub(crate) struct Typed;

impl Input for Typed {
    fn key(&mut self) -> io::Result<Zeroizing<String>> {
        brain_platform::console::read_line_hidden()
    }

    fn line(&mut self) -> io::Result<String> {
        io::stdin().lock().line()
    }
}

/// How a feed names its secret and the choice saved beside it, in what `connect` says.
pub(crate) struct Words {
    /// `key`, `link`.
    pub secret: &'static str,
    /// `accounts`, `pages`.
    pub choice: &'static str,
}

/// What the store held before a `connect`.
pub(crate) enum Before<T> {
    None,
    Kept(T),
    /// There is an item, or the store could not say: either way it was not read, so it is
    /// neither said to be gone nor forgotten.
    Unreadable(String),
}

impl<T> Before<T> {
    pub(crate) fn of(loaded: io::Result<Option<T>>) -> Before<T> {
        match loaded {
            Ok(None) => Before::None,
            Ok(Some(t)) => Before::Kept(t),
            Err(e) => Before::Unreadable(e.to_string()),
        }
    }

    /// Why a connect stopped, said with what is still kept.
    pub(crate) fn stopped(&self, w: &Words, why: impl std::fmt::Display) -> anyhow::Error {
        let s = w.secret;
        match self {
            Before::None => anyhow::anyhow!("{why}. Nothing was kept."),
            Before::Kept(_) => {
                anyhow::anyhow!("{why}. Nothing changed: the {s} connected before is still kept.")
            }
            Before::Unreadable(e) => anyhow::anyhow!(
                "{why}. Nothing new was kept; whether a {s} was kept before could not be read \
                 ({e}); nothing there was changed."
            ),
        }
    }

    /// What to say when the choice could not be saved after the new secret was stored: the
    /// store is put back as it was where it can be, with `store` or `forget`.
    pub(crate) fn put_back(
        &self,
        w: &Words,
        saved: String,
        store: impl Fn(&T) -> io::Result<()>,
        forget: impl Fn() -> io::Result<()>,
    ) -> anyhow::Error {
        let (s, c) = (w.secret, w.choice);
        let not_back = |f: io::Error| {
            anyhow::anyhow!(
                "{saved}, and the secret store could not be put back as it was ({f}); connect \
                 again"
            )
        };
        match self {
            Before::Kept(old) => match store(old) {
                Ok(()) => anyhow::anyhow!(
                    "{saved}. The new {s} was not kept; the {s} that worked before is kept, with \
                     the {c} chosen before"
                ),
                Err(f) => not_back(f),
            },
            Before::None => match forget() {
                Ok(()) => self.stopped(w, format!("{saved}; connect again once it can be")),
                Err(f) => not_back(f),
            },
            // What was there could not be read, so it cannot be put back, and the new secret is
            // not forgotten: it stays in its place.
            Before::Unreadable(old) => anyhow::anyhow!(
                "{saved}; whether a {s} was kept before could not be read ({old}), so nothing \
                 could be put back, and the new {s} is in the secret store with the {c} chosen \
                 before; connect again once the config can be saved"
            ),
        }
    }
}

/// What `index` is given once a note is new or updated: the vault, whether brain holds the writer
/// lock (else the daemon does and will index it), and where to say so.
pub(crate) type Index<'a> =
    dyn FnMut(&brain_note::Vault, bool, &mut dyn Write) -> anyhow::Result<()> + 'a;

/// The index as the commands run it: brain reindexes when it holds the lock, else says the
/// daemon will.
pub(crate) fn reindex(
    dirs: &Dirs,
    now: Timestamp,
) -> impl FnMut(&brain_note::Vault, bool, &mut dyn Write) -> anyhow::Result<()> + '_ {
    use crate::daemon::{self, writer_index};
    move |vault, locked, out| {
        if locked {
            let r = writer_index(dirs, vault, now).and_then(|mut ix| ix.reindex(vault, now))?;
            daemon::forget(dirs, &r, now);
        } else {
            writeln!(out, "brain's daemon will index it")?;
        }
        Ok(())
    }
}

/// Saves `rendered` under the writer lock with `save`, which answers what the writer did or the
/// feed's own words for a note it kept, says what became of it on `out`, and hands only a note
/// new or updated to `index`.
pub(crate) fn save_and_say(
    dirs: &Dirs,
    vault: &brain_note::Vault,
    rendered: &Rendered,
    out: &mut dyn Write,
    index: &mut Index,
    save: impl FnOnce(&Path) -> anyhow::Result<Result<Outcome, String>>,
) -> anyhow::Result<()> {
    let lock = brain_platform::fs::Lock::try_acquire(&crate::daemon::writer_lock(dirs))?;
    let shown = brain_note::rel_key(&rendered.rel);
    let (said, changed) = match save(&vault.root)? {
        Err(kept) => (kept, false),
        Ok(o) if !o.kept.is_empty() => ("left as you changed it".into(), false),
        Ok(o) if !o.withheld.is_empty() => (
            "not written, it looks like it holds a key or password".into(),
            false,
        ),
        Ok(o) if o.new.is_empty() && o.updated.is_empty() => ("already up to date".into(), false),
        Ok(_) => ("written".into(), true),
    };
    writeln!(out, "{}", crate::out::terminal(&format!("{shown}: {said}")))?;
    if !changed {
        return Ok(());
    }
    index(vault, lock.is_some(), out)
}
