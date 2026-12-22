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
mod tests_answers;
#[cfg(test)]
mod tests_branches;
#[cfg(test)]
mod tests_connect;
#[cfg(test)]
mod tests_edges;
#[cfg(test)]
pub(crate) mod tests_key;
#[cfg(test)]
mod tests_list;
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

use std::fmt;
use std::io::{self, Write};

use brain_platform::dirs::Dirs;
use brain_platform::secret;
use zeroize::Zeroizing;

use crate::config::Config;
use client::{Api, Client, Pace, Transport};
pub(crate) use setup::connect;

/// The name the key is kept under in the system's secret store.
pub(crate) const SECRET: &str = "zernio-key";
/// The key lives under the feed's own service, never sync's, so neither reads the other's item.
const STORED_UNDER: secret::Service = secret::Service::Feed;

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
        anyhow::ensure!(
            key.len() <= 512 && key.bytes().all(|b| b.is_ascii_graphic()),
            "that does not look like a Zernio key: it should be one line of letters, digits and \
             signs, with no spaces"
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
    fn forget(&self) -> io::Result<()>;
}

/// The system's own store, through `brain_platform::secret`. With none, both refuse.
pub(crate) struct SystemSecrets<'a>(pub &'a dyn crate::feed::Items);

impl Secrets for SystemSecrets<'_> {
    fn store(&self, key: &Key) -> io::Result<()> {
        self.0.store(STORED_UNDER, SECRET, key.expose().as_bytes())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        let Some(bytes) = self.0.load(STORED_UNDER, SECRET)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| io::Error::other("the kept Zernio key is not text"))?;
        Key::parse(text)
            .map(Some)
            .map_err(|_| io::Error::other("the kept Zernio key is not one brain can use"))
    }

    fn forget(&self) -> io::Result<()> {
        self.0.forget(STORED_UNDER, SECRET)
    }
}

pub(crate) use crate::feed::Input;
use crate::feed::Typed;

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
        &SystemSecrets(&crate::feed::System(dirs)),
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
        secrets: &SystemSecrets(&crate::feed::System(dirs)),
    };
    pull_and_save(
        dirs,
        &from,
        now,
        &jiff::tz::TimeZone::system(),
        week,
        &mut io::stdout(),
        &mut crate::feed::reindex(dirs, now),
    )
}

pub(crate) use crate::feed::Index;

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
    let pulled = pull::pull(&pull::Ask {
        client: Client::new(from.transport, from.api, &key, from.pace),
        chosen,
        week: pull::Week::asked(week, now, tz),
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
    let Some(rendered) = &pulled.note else {
        return Ok(());
    };
    crate::feed::save_and_say(dirs, &vault, rendered, out, index, |root| {
        Ok(match note::save(root, rendered, &pulled)? {
            note::Saved::KeptFuller => Err("kept as it was; it holds more numbers than this \
                                            pull read; to take this pull instead, delete the \
                                            note and pull again, and lines you added to it go \
                                            too"
            .into()),
            note::Saved::Written(o) => Ok(o),
        })
    })
}
