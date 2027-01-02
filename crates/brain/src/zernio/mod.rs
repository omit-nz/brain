//! A person's own Zernio account, read by brain: which posts went out and how they did. Read only.
//! `connect` takes the person's key once, checks it with Zernio, keeps it in the system's secret
//! store and saves which accounts they ticked; `pull` writes a week's posts and numbers into one
//! note. Nothing is sent anywhere but Zernio, and the key is never logged, shown or written to a
//! file.

pub(crate) mod client;
mod note;
pub(crate) mod pull;
mod setup;
mod target;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_account;
#[cfg(test)]
mod tests_answers;
#[cfg(test)]
mod tests_branches;
#[cfg(test)]
mod tests_cells;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_edges;
#[cfg(test)]
mod tests_key;
#[cfg(test)]
mod tests_list;
#[cfg(test)]
mod tests_marks;
#[cfg(test)]
mod tests_reads;
#[cfg(test)]
mod tests_rows;
#[cfg(test)]
mod tests_rules;
#[cfg(test)]
mod tests_run;
#[cfg(test)]
mod tests_spec;
#[cfg(test)]
mod tests_time;
mod types;
mod week;

use std::fmt;
use std::io::{self, BufRead, Write};

use brain_platform::dirs::Dirs;
use brain_platform::secret;
use zeroize::Zeroizing;

use crate::config::Config;
use client::{Api, Client, Pace, Transport};
pub(crate) use setup::connect;

/// The name the key is kept under in the system's secret store.
const SECRET: &str = "zernio-key";
/// The key lives under the feed's own service, never sync's, so neither reads the other's item.
const STORED_UNDER: secret::Service = secret::Service::Feed;

/// The account the key is stored under, which is this brain's alone.
pub(crate) fn account(dirs: &Dirs) -> String {
    secret::account(STORED_UNDER, dirs, SECRET)
}

/// A Zernio API key. It shows as `Key(..)`, so no `{:?}` or error can print it. This one buffer
/// is zeroed when it is dropped; copies made on the way (the terminal, standard input's buffer,
/// the HTTP client's headers, the secret store) are not, so this narrows how long the key sits in
/// memory and promises no more.
#[derive(Clone)]
pub(crate) struct Key(Zeroizing<String>);

impl Key {
    /// The key as the person pasted it: one line, no spaces, printable.
    pub(crate) fn parse(line: &str) -> anyhow::Result<Key> {
        let key = line.trim();
        anyhow::ensure!(!key.is_empty(), "no key was given");
        // An old Windows console may send Ctrl+V as this character, not as a paste, while brain
        // has its own handling of keys off. From its description: not tried on Windows.
        let how = if key.contains('\u{16}') {
            "; Ctrl+V did not paste it here, so paste with a right click"
        } else {
            ""
        };
        anyhow::ensure!(
            key.len() <= 512 && key.bytes().all(|b| b.is_ascii_graphic()),
            "that does not look like a Zernio key: it should be one line of letters, digits and \
             signs, with no spaces{how}"
        );
        Ok(Key(Zeroizing::new(key.to_string())))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

/// Where the key is kept: the system's secret store, or a fake in tests.
pub(crate) trait Secrets {
    fn store(&self, key: &Key) -> io::Result<()>;
    fn load(&self) -> io::Result<Option<Key>>;
    /// `true` when there was a key and it is gone now.
    fn forget(&self) -> io::Result<bool>;
}

/// A kept item that is there and cannot be used: a connect may replace it.
fn unusable(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The system's own store, through `brain_platform::secret`. With none, both refuse.
pub(crate) struct SystemSecrets<'a>(pub &'a Dirs);

impl Secrets for SystemSecrets<'_> {
    fn store(&self, key: &Key) -> io::Result<()> {
        secret::store_in(STORED_UNDER, self.0, SECRET, key.expose().as_bytes())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        let Some(bytes) = secret::load_in(STORED_UNDER, self.0, SECRET)? else {
            return Ok(None);
        };
        let text =
            std::str::from_utf8(&bytes).map_err(|_| unusable("the kept Zernio key is not text"))?;
        Key::parse(text)
            .map(Some)
            .map_err(|_| unusable("the kept Zernio key is not one brain can use"))
    }

    fn forget(&self) -> io::Result<bool> {
        secret::forget_held(STORED_UNDER, self.0, SECRET)
    }
}

/// What the person types at `connect`: the key, read hidden on a terminal, then the answer.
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

/// Standard input: the key with the terminal's echo off.
struct Typed;

impl Input for Typed {
    fn key(&mut self) -> io::Result<Zeroizing<String>> {
        brain_platform::console::read_line_hidden()
    }

    fn line(&mut self) -> io::Result<String> {
        io::stdin().lock().line()
    }
}

/// `brain feed zernio connect`: the key from standard input, hidden on a terminal, the choice
/// from the next line.
pub(crate) fn run_connect(dirs: &Dirs) -> anyhow::Result<()> {
    Config::load(dirs)?;
    let pace = client::RealPace(std::time::Instant::now());
    connect(
        dirs,
        &client::Http::new()?,
        client::ZERNIO,
        &pace,
        &SystemSecrets(dirs),
        &mut Typed,
        &mut io::stdout(),
    )?;
    Ok(())
}

/// Where a pull reads from: Zernio, through `transport`, and the key in `secrets`.
pub(crate) struct Source<'a> {
    pub transport: &'a dyn Transport,
    pub api: Api<'a>,
    pub pace: &'a dyn Pace,
    pub secrets: &'a dyn Secrets,
}

/// `brain feed zernio pull`: the week's note into the vault, then the index reads it.
pub(crate) fn run_pull(
    dirs: &Dirs,
    clock: &dyn brain_platform::clock::Clock,
    week: Option<jiff::civil::Date>,
) -> anyhow::Result<()> {
    let now = clock.now();
    let http = client::Http::new()?;
    let pace = client::RealPace(std::time::Instant::now());
    let from = Source {
        transport: &http,
        api: client::ZERNIO,
        pace: &pace,
        secrets: &SystemSecrets(dirs),
    };
    pull_and_save(
        dirs,
        &from,
        now,
        &jiff::tz::TimeZone::system(),
        week,
        &mut io::stdout(),
        &mut |vault, locked, out| index_pulled(dirs, now, vault, locked, out),
    )
}

/// Has the index read a note a pull wrote, or says who will.
fn index_pulled(
    dirs: &Dirs,
    now: jiff::Timestamp,
    vault: &brain_note::Vault,
    locked: bool,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    use crate::daemon::{self, writer_index};

    if locked {
        let r = writer_index(dirs, vault, now).and_then(|mut ix| ix.reindex(vault, now))?;
        daemon::forget(dirs, &r, now);
    } else {
        writeln!(out, "{}", daemon::who_indexes(dirs))?;
    }
    Ok(())
}

/// What `index` is given once a note is new or updated: the vault, whether brain holds the writer lock
/// (else another brain command or the daemon does), and where to say so.
pub(crate) type Index<'a> =
    dyn FnMut(&brain_note::Vault, bool, &mut dyn Write) -> anyhow::Result<()> + 'a;

/// Pulls the week of `week` (the last whole one if none) from `from`, says what it read and what
/// became of the note on `out`, and calls `index` only when the note is new or updated.
pub(crate) fn pull_and_save(
    dirs: &Dirs,
    from: &Source,
    now: jiff::Timestamp,
    tz: &jiff::tz::TimeZone,
    week: Option<jiff::civil::Date>,
    out: &mut dyn Write,
    index: &mut Index,
) -> anyhow::Result<()> {
    use brain_platform::fs::Lock;

    use crate::daemon::writer_lock;
    use crate::out::terminal;

    let config = Config::load(dirs)?;
    let chosen = &config.feed.zernio.accounts;
    let not_connected =
        || anyhow::anyhow!("Zernio is not connected yet: run brain feed zernio connect first");
    // With nothing ticked there is nothing to read, so the secret store is not opened.
    if chosen.is_empty() {
        return Err(not_connected());
    }
    let Some(key) = from.secrets.load()? else {
        return Err(not_connected());
    };
    let vault = brain_note::Vault::open(&config.vault)?;
    // No note is written for a folder whose upgrade may be refused, and nothing is asked of Zernio.
    crate::sessions::left_out(dirs)?;
    let today = now.to_zoned(tz.clone()).date();
    let pulled = pull::pull(&pull::Ask {
        client: Client::new(from.transport, from.api, &key, from.pace),
        chosen,
        week: week.map_or(pull::Week::last(today), pull::Week::of),
        now,
        tz,
        me: &config.me,
    })?;
    for line in &pulled.lines {
        writeln!(out, "{}", terminal(line))?;
    }
    if !pulled.rows.is_empty() {
        let of = |o: pull::Origin| pull::posts_in(pulled.rows.iter().filter(|r| r.origin == o));
        writeln!(
            out,
            "{} booked through Zernio, {} published natively.",
            of(pull::Origin::Booked),
            of(pull::Origin::Native)
        )?;
    }
    let rendered = &pulled.note;
    let lock = Lock::try_acquire(&writer_lock(dirs))?;
    let shown = brain_note::rel_key(&rendered.rel);
    // Only a note new or updated is announced as going to the index.
    let (said, changed) = match note::save(&vault.root, rendered, &pulled)? {
        note::Saved::KeptFuller => (
            format!(
                "{shown}: kept as it was; this pull did not have all the numbers the note \
                 holds; to take this pull instead, delete the note and pull again"
            ),
            false,
        ),
        note::Saved::Written(o) if !o.kept.is_empty() => {
            (format!("{shown}: left as you changed it"), false)
        }
        note::Saved::Written(o) if !o.withheld.is_empty() => (
            format!("{shown}: not written, it looks like it holds a key or password"),
            false,
        ),
        note::Saved::Written(o) if o.new.is_empty() && o.updated.is_empty() => {
            (format!("{shown}: already up to date"), false)
        }
        note::Saved::Written(_) => (format!("{shown}: written"), true),
    };
    writeln!(out, "{}", terminal(&said))?;
    if !changed {
        return Ok(());
    }
    index(&vault, lock.is_some(), out)
}
