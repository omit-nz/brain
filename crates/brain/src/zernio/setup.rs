//! `connect`: the key from the person, checked with Zernio, and which accounts to read. Only once
//! all of that is right is the key kept and the choice saved.

use std::fmt;
use std::io::{self, Write};

use brain_platform::dirs::Dirs;

use super::client::{Account, Answer, Api, Client, Error, Pace, Transport, redact, short};
use super::note::{NAME_SHOWN, quota_says};
use super::pull::{platforms_read, read_platform};
use super::{Input, Key, Secrets};
use crate::config::Config;

/// Blank lines skipped before the answer: a key pasted with its own newline, then Enter, leaves
/// one. More than a few is not a slip, and stops.
const BLANKS_SKIPPED: usize = 3;

/// One account as the person is shown it to tick, on one line whatever Zernio's names hold, and
/// each name cut.
fn account_line(n: usize, a: &Account, key: &Key) -> String {
    let name = match (a.handle(), a.display()) {
        (Some(h), Some(d)) if h.trim_start_matches('@') != d => format!("{h} ({d})"),
        (Some(h), _) => h,
        (None, Some(d)) => d.to_string(),
        (None, None) => a.id.clone(),
    };
    let followers = a.followers.map_or("followers: no data".to_string(), |f| {
        format!("{f:.0} followers")
    });
    format!(
        "{n}. {}: {}, {followers}",
        named(&a.platform, key),
        named(&name, key)
    )
}

/// A name of Zernio's as connect shows it.
fn named(text: &str, key: &Key) -> String {
    short(text, NAME_SHOWN, key)
}

/// The accounts `answer` ticks out of `accounts`: `all`, or their numbers apart by any white
/// space, a tab too, or commas. What was typed is never repeated back: a key pasted twice would
/// be the answer, and a key can hold a comma, so no part of it is shown.
fn ticked(answer: &str, accounts: &[Account]) -> anyhow::Result<Vec<String>> {
    let answer = answer.trim();
    if answer.eq_ignore_ascii_case("all") {
        return Ok(accounts.iter().map(|a| a.id.clone()).collect());
    }
    let mut ids: Vec<String> = Vec::new();
    for word in answer
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
    {
        let n: usize = word
            .parse()
            .ok()
            .filter(|n| (1..=accounts.len()).contains(n))
            .ok_or_else(|| anyhow::anyhow!("type numbers from 1 to {}, or all", accounts.len()))?;
        let id = &accounts[n - 1].id;
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    anyhow::ensure!(!ids.is_empty(), "no account was ticked");
    Ok(ids)
}

/// What the store held before this connect.
enum Before {
    None,
    Kept(Key),
    /// There is an item, or the store could not say: either way it was not read, so it is
    /// neither said to be gone nor forgotten.
    Unreadable(String),
}

impl Before {
    /// Why a connect stopped, said with what is still kept.
    fn stopped(&self, why: impl fmt::Display) -> anyhow::Error {
        match self {
            Before::None => anyhow::anyhow!("{why}. Nothing was kept."),
            Before::Kept(_) => {
                anyhow::anyhow!("{why}. Nothing changed: the key connected before is still kept.")
            }
            Before::Unreadable(e) => anyhow::anyhow!(
                "{why}. Nothing new was kept; whether a key was kept before could not be read \
                 ({e}); nothing there was changed."
            ),
        }
    }
}

/// The answer to which accounts: the first line that is not blank, past a few blank ones.
fn answer(input: &mut dyn Input) -> io::Result<String> {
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

/// Takes the key from `input`, checks it with Zernio, shows the accounts it sees and takes which
/// to read. Only once all of that is right is the key kept in `secrets` and the choice saved in
/// the config; a config that cannot be saved has the key put back as it was. So a bad key, a
/// refused store, a wrong answer or a failed save keeps nothing new. A second connect replaces
/// both, and one that fails on the way leaves the key and choice of the first as they were.
pub(crate) fn connect(
    dirs: &Dirs,
    transport: &dyn Transport,
    api: Api,
    pace: &dyn Pace,
    secrets: &dyn Secrets,
    input: &mut dyn Input,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<String>> {
    // A key kept from an earlier connect, so a connect that fails half way leaves it as it was
    // and says so. A store that cannot be read is said as such, never as no key. Read before the
    // prompt: the store can open a dialog of its own, and a key pasted while it is open would be
    // typed with echo on.
    let before = match secrets.load() {
        Ok(None) => Before::None,
        Ok(Some(k)) => Before::Kept(k),
        // With no store to keep a key in, one is not asked for.
        Err(e) if e.kind() == io::ErrorKind::Unsupported => anyhow::bail!(
            "{e}. No key was asked for: brain keeps one only in this computer's secret store, and \
             found none it can use. Turn one on (on Linux a keyring that speaks the Secret \
             Service, such as GNOME Keyring), and connect again"
        ),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => anyhow::bail!(
            "{e}. No key was asked for: brain keeps one only in this computer's secret store, and \
             may not use it now. Unlock your keychain or keyring, let brain use it, and connect \
             again"
        ),
        // No key is asked for while the store does not answer.
        Err(e) if e.kind() == io::ErrorKind::TimedOut => anyhow::bail!(
            "{e}. No key was asked for: it could not be kept. Answer the window if one is open, \
             and connect again"
        ),
        // An item is there and cannot be read: connecting replaces it.
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Before::Unreadable(e.to_string()),
        Err(e) => anyhow::bail!(
            "{e}. No key was asked for: brain could not read this computer's secret store, so it \
             may not keep one. Try again. If this keeps happening, delete the {} item in this \
             computer's keychain or keyring and connect again",
            brain_platform::secret::FEED_SERVICE
        ),
    };
    writeln!(
        out,
        "Paste your Zernio API key and press Enter. It goes to zernio.com to be checked and is \
         then kept in this computer's secret store."
    )?;
    out.flush()?;
    // Every way a read can fail, of the key or of the choice, says what is still kept.
    let unread = |e: io::Error| match e.kind() {
        io::ErrorKind::Interrupted => before.stopped("stopped with Ctrl-C"),
        _ => before.stopped(e),
    };
    let typed = input.key().map_err(unread)?;
    let key = Key::parse(&typed).map_err(|e| before.stopped(e))?;
    let client = Client::new(transport, api, &key, pace);
    // Echo is back on while Zernio answers: said, so the key is not pasted again into the open.
    writeln!(out, "Checking the key with Zernio.")?;
    out.flush()?;
    let seen = match client.accounts() {
        Ok(Answer::Ready(a)) => a,
        Ok(Answer::Pending(_)) => {
            return Err(before.stopped("Zernio is still getting ready; try again soon"));
        }
        Ok(Answer::Failed) => {
            return Err(before.stopped("Zernio answered that it could not; try again later"));
        }
        Ok(Answer::Quota(at)) => return Err(before.stopped(quota_says(&at))),
        Err(Error::Status {
            status: 401 | 403, ..
        }) => {
            return Err(before.stopped("Zernio did not accept this key"));
        }
        Err(e) => return Err(before.stopped(redact(&e.to_string(), &key))),
    };
    if seen.is_empty() {
        return Err(before
            .stopped("This key sees no connected accounts in Zernio; connect one there first"));
    }
    // Only what a pull reads is offered: ticking another would give an empty note.
    let (accounts, other): (Vec<Account>, Vec<Account>) =
        seen.into_iter().partition(|a| read_platform(&a.platform));
    // Names come from Zernio: shown as text, never as terminal controls, and without the key.
    let shown = |line: &str| crate::out::terminal(&redact(line, &key));
    if accounts.is_empty() {
        return Err(before.stopped(format!(
            "This key sees no {} account in Zernio, and brain reads only those",
            platforms_read()
        )));
    }
    writeln!(out, "Zernio holds these accounts:")?;
    for (n, a) in accounts.iter().enumerate() {
        writeln!(out, "{}", shown(&account_line(n + 1, a, &key)))?;
    }
    if !other.is_empty() {
        let names: Vec<String> = other
            .iter()
            .map(|a| format!("{} {}", named(&a.platform, &key), named(&a.name(), &key)))
            .collect();
        let line = format!("Not read by brain, so not offered: {}.", names.join(", "));
        writeln!(out, "{}", shown(&line))?;
    }
    writeln!(
        out,
        "Which should brain read? Type their numbers, such as 1 3, or all, and press Enter."
    )?;
    out.flush()?;
    let chosen =
        ticked(&answer(input).map_err(unread)?, &accounts).map_err(|e| before.stopped(e))?;
    secrets.store(&key).map_err(|e| {
        before.stopped(format!(
            "brain keeps a key only in this computer's secret store, and it could not: {e}"
        ))
    })?;
    if let Err(e) = Config::edit(dirs, |c| c.feed.zernio.accounts = chosen.clone()) {
        let saved = format!("the choice could not be saved in the config ({e:#})");
        return Err(match &before {
            Before::Kept(old) => match secrets.store(old) {
                Ok(()) => anyhow::anyhow!(
                    "{saved}. The new key was not kept; the key that worked before is kept, with \
                     the accounts chosen before"
                ),
                Err(f) => anyhow::anyhow!(
                    "{saved}, and the secret store could not be put back as it was ({f}); \
                     connect again"
                ),
            },
            Before::None => match secrets.forget() {
                Ok(()) => before.stopped(format!("{saved}; connect again once it can be")),
                Err(f) => anyhow::anyhow!(
                    "{saved}, and the secret store could not be put back as it was ({f}); \
                     connect again"
                ),
            },
            // What was there could not be read, so it cannot be put back, and the new key is not
            // forgotten: it stays in its place.
            Before::Unreadable(old) => anyhow::anyhow!(
                "{saved}; whether a key was kept before could not be read ({old}), so nothing \
                 could be put back, and the new key is in the secret store with the accounts \
                 chosen before; connect again once the config can be saved"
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
