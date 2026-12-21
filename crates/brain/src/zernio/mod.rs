//! A person's own Zernio account, read by brain: which posts went out and how they did. Read only.
//! `connect` takes the person's key once, checks it with Zernio, keeps it in the system's secret
//! store and saves which accounts they ticked; `pull` writes a week's posts and numbers into one
//! note. Nothing is sent anywhere but Zernio, and the key is never logged, shown or written to a
//! file.

pub(crate) mod client;
pub(crate) mod pull;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_key;
mod types;

use std::fmt;
use std::io::{self, BufRead, Write};

use brain_platform::dirs::Dirs;
use zeroize::Zeroizing;

use crate::config::Config;
use client::{Account, Answer, Api, Client, Error, Pace, Transport, redact};

/// The name the key is kept under in the system's secret store.
const SECRET: &str = "zernio-key";

/// A Zernio API key. It shows as `Key(..)`, so no `{:?}` or error can print it, and its memory is
/// wiped when it is dropped.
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
pub(crate) struct SystemSecrets<'a>(pub &'a Dirs);

impl Secrets for SystemSecrets<'_> {
    fn store(&self, key: &Key) -> io::Result<()> {
        brain_platform::secret::store(self.0, SECRET, key.expose().as_bytes())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        let Some(bytes) = brain_platform::secret::load(self.0, SECRET)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| io::Error::other("the kept Zernio key is not text"))?;
        Key::parse(text)
            .map(Some)
            .map_err(|_| io::Error::other("the kept Zernio key is not one brain can use"))
    }

    fn forget(&self) -> io::Result<()> {
        brain_platform::secret::forget(self.0, SECRET)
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

/// One account as the person is shown it to tick.
pub(crate) fn account_line(n: usize, a: &Account) -> String {
    let name = match (&a.username, &a.display_name) {
        (Some(u), Some(d)) if u != d => format!("@{u} ({d})"),
        (Some(u), _) => format!("@{u}"),
        (None, Some(d)) => d.clone(),
        (None, None) => a.id.clone(),
    };
    let followers = a.followers.map_or("followers: no data".to_string(), |f| {
        format!("{f:.0} followers")
    });
    format!("{n}. {}: {name}, {followers}", a.platform)
}

/// The accounts `answer` ticks out of `accounts`: `all`, or their numbers apart by spaces or
/// commas.
pub(crate) fn ticked(answer: &str, accounts: &[Account]) -> anyhow::Result<Vec<String>> {
    let answer = answer.trim();
    if answer.eq_ignore_ascii_case("all") {
        return Ok(accounts.iter().map(|a| a.id.clone()).collect());
    }
    let mut ids: Vec<String> = Vec::new();
    for word in answer.split([' ', ',']).filter(|w| !w.is_empty()) {
        let n: usize = word
            .parse()
            .ok()
            .filter(|n| (1..=accounts.len()).contains(n))
            .ok_or_else(|| {
                anyhow::anyhow!("{word} is not one of the numbers 1 to {}", accounts.len())
            })?;
        let id = &accounts[n - 1].id;
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    anyhow::ensure!(!ids.is_empty(), "no account was ticked");
    Ok(ids)
}

/// Why a connect stopped, said with what was kept: nothing.
fn stopped(why: impl fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("{why}. Nothing was kept.")
}

/// Takes the key from `input`, checks it with Zernio, shows the accounts it sees and takes which
/// to read. Only once all of that is right is the key kept in `secrets` and the choice saved in
/// the config; a config that cannot be saved has the key forgotten again. So a bad key, a refused
/// store, a wrong answer or a failed save keeps nothing. A second connect replaces both, and one
/// that fails at the save leaves no key, old or new: connect again.
pub(crate) fn connect(
    dirs: &Dirs,
    transport: &dyn Transport,
    api: Api,
    pace: &dyn Pace,
    secrets: &dyn Secrets,
    input: &mut dyn Input,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<String>> {
    writeln!(
        out,
        "Paste your Zernio API key and press Enter. It goes to zernio.com to be checked and is \
         then kept in this computer's secret store."
    )?;
    out.flush()?;
    let key = Key::parse(&input.key()?).map_err(stopped)?;
    let client = Client::new(transport, api, &key, pace);
    let accounts = match client.accounts() {
        Ok(Answer::Ready(a)) => a,
        Ok(Answer::Pending) => {
            return Err(stopped("Zernio is still getting ready; try again soon"));
        }
        Ok(Answer::Quota(at)) => {
            return Err(stopped(format!(
                "Zernio's quota is used up; try again after {at}"
            )));
        }
        Err(Error::Status {
            status: 401 | 403, ..
        }) => {
            return Err(stopped("Zernio did not accept this key"));
        }
        Err(e) => return Err(stopped(redact(&e.to_string(), &key))),
    };
    if accounts.is_empty() {
        return Err(stopped(
            "This key sees no connected accounts in Zernio; connect one there first",
        ));
    }
    writeln!(out, "Zernio holds these accounts:")?;
    for (n, a) in accounts.iter().enumerate() {
        writeln!(out, "{}", redact(&account_line(n + 1, a), &key))?;
    }
    writeln!(
        out,
        "Which should brain read? Type their numbers, such as 1 3, or all, and press Enter."
    )?;
    out.flush()?;
    let chosen = ticked(&input.line()?, &accounts).map_err(stopped)?;
    secrets.store(&key).map_err(|e| {
        stopped(format!(
            "brain keeps a key only in this computer's secret store, and it could not: {e}"
        ))
    })?;
    if let Err(e) = Config::edit(dirs, |c| c.feed.zernio.accounts = chosen.clone()) {
        return Err(match secrets.forget() {
            Ok(()) => stopped(format!(
                "the choice could not be saved in the config: {e:#}"
            )),
            Err(f) => anyhow::anyhow!(
                "the choice could not be saved in the config ({e:#}), and the key could not be \
                 taken out of the secret store again ({f}); connect again"
            ),
        });
    }
    writeln!(
        out,
        "Connected. brain reads {} of {} accounts.",
        chosen.len(),
        accounts.len()
    )?;
    Ok(chosen)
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

/// `brain feed zernio pull`: the week's note into the vault, then the index reads it.
pub(crate) fn run_pull(
    dirs: &Dirs,
    clock: &dyn brain_platform::clock::Clock,
    week: Option<jiff::civil::Date>,
) -> anyhow::Result<()> {
    use brain_platform::fs::Lock;

    use crate::daemon::{self, writer_lock};
    use crate::out::terminal;

    let config = Config::load(dirs)?;
    let chosen = &config.feed.zernio.accounts;
    let key = SystemSecrets(dirs).load()?;
    let (Some(key), false) = (key, chosen.is_empty()) else {
        anyhow::bail!("Zernio is not connected yet: run brain feed zernio connect first");
    };
    let vault = brain_note::Vault::open(&config.vault)?;
    let tz = jiff::tz::TimeZone::system();
    let now = clock.now();
    let today = now.to_zoned(tz.clone()).date();
    let http = client::Http::new()?;
    let pace = client::RealPace(std::time::Instant::now());
    let pulled = pull::pull(&pull::Ask {
        client: Client::new(&http, client::ZERNIO, &key, &pace),
        chosen,
        week: week.map_or(pull::Week::last(today), pull::Week::of),
        now,
        tz: &tz,
        me: &config.me,
    })?;
    for line in &pulled.lines {
        println!("{}", terminal(line));
    }
    let native = pulled
        .rows
        .iter()
        .filter(|r| r.origin == pull::Origin::Native)
        .count();
    if !pulled.rows.is_empty() {
        let booked = pulled.rows.len() - native;
        println!("{booked} booked through Zernio, {native} published natively.");
    }
    let Some(note) = pulled.note else {
        return Ok(());
    };
    let lock = Lock::try_acquire(&writer_lock(dirs))?;
    let out = crate::import::provider::write(&vault.root, std::slice::from_ref(&note))?;
    let shown = brain_note::rel_key(&note.rel);
    let said = if !out.kept.is_empty() {
        format!("{shown}: left as you changed it")
    } else if !out.withheld.is_empty() {
        format!("{shown}: not written, it looks like it holds a key or password")
    } else {
        format!("{shown}: written")
    };
    println!("{}", terminal(&said));
    match lock {
        Some(_) => {
            let r = daemon::writer_index(dirs, &vault, now)
                .and_then(|mut ix| ix.reindex(&vault, now))?;
            daemon::forget(dirs, &r, now);
        }
        None => println!("brain's daemon will index it"),
    }
    Ok(())
}
