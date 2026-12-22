//! `connect`: the key from the person, checked with Zernio, and which accounts to read. Only once
//! all of that is right is the key kept and the choice saved.

use std::io::{self, Write};

use brain_platform::dirs::Dirs;

use super::client::{Account, Answer, Api, Client, Error, Pace, Transport, redact};
use super::note::quota_says;
use super::pull::{platforms_read, read_platform};
use super::{Input, Key, Secrets};
use crate::config::Config;
use crate::feed::{Before, Words};

/// Blank lines skipped before the answer: a key pasted with its own newline, then Enter, leaves
/// one. More than a few is not a slip, and stops.
const BLANKS_SKIPPED: usize = 3;

/// One account as the person is shown it to tick.
fn account_line(n: usize, a: &Account) -> String {
    let name = match (a.handle(), &a.display_name) {
        (Some(h), Some(d)) if h.trim_start_matches('@') != d => format!("{h} ({d})"),
        (Some(h), _) => h,
        (None, Some(d)) => d.clone(),
        (None, None) => a.id.clone(),
    };
    let followers = a.followers.map_or("followers: no data".to_string(), |f| {
        format!("{f:.0} followers")
    });
    format!("{n}. {}: {name}, {followers}", a.platform)
}

/// The accounts `answer` ticks out of `accounts`: `all`, or their numbers apart by spaces or
/// commas. What was typed is never repeated back: a key pasted twice would be the answer, and a
/// key can hold a comma, so no part of it is shown.
fn ticked(answer: &str, accounts: &[Account]) -> anyhow::Result<Vec<String>> {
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
            .ok_or_else(|| anyhow::anyhow!("type numbers from 1 to {}, or all", accounts.len()))?;
        let id = &accounts[n - 1].id;
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    anyhow::ensure!(!ids.is_empty(), "no account was ticked");
    Ok(ids)
}

/// How `connect` names the key and the choice saved beside it.
const WORDS: Words = Words {
    secret: "key",
    choice: "accounts",
};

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
    let before = Before::of(secrets.load());
    writeln!(
        out,
        "Paste your Zernio API key and press Enter. It goes to zernio.com to be checked and is \
         then kept in this computer's secret store."
    )?;
    out.flush()?;
    let typed = input.key().map_err(|e| match e.kind() {
        io::ErrorKind::Interrupted => before.stopped(&WORDS, "stopped with Ctrl-C"),
        _ => e.into(),
    })?;
    let key = Key::parse(&typed).map_err(|e| before.stopped(&WORDS, e))?;
    let client = Client::new(transport, api, &key, pace);
    // Echo is back on while Zernio answers: said, so the key is not pasted again into the open.
    writeln!(out, "Checking the key with Zernio.")?;
    out.flush()?;
    let seen = match client.accounts() {
        Ok(Answer::Ready(a)) => a,
        Ok(Answer::Pending) => {
            return Err(before.stopped(&WORDS, "Zernio is still getting ready; try again soon"));
        }
        Ok(Answer::Failed) => {
            return Err(
                before.stopped(&WORDS, "Zernio answered that it could not; try again later")
            );
        }
        Ok(Answer::Quota(at)) => return Err(before.stopped(&WORDS, quota_says(&at))),
        Err(Error::Status {
            status: 401 | 403, ..
        }) => {
            return Err(before.stopped(&WORDS, "Zernio did not accept this key"));
        }
        Err(e) => return Err(before.stopped(&WORDS, redact(&e.to_string(), &key))),
    };
    if seen.is_empty() {
        return Err(before.stopped(
            &WORDS,
            "This key sees no connected accounts in Zernio; connect one there first",
        ));
    }
    // Only what a pull reads is offered: ticking another would give an empty note.
    let (accounts, other): (Vec<Account>, Vec<Account>) =
        seen.into_iter().partition(|a| read_platform(&a.platform));
    // Names come from Zernio: shown as text, never as terminal controls, and without the key.
    let shown = |line: &str| crate::out::terminal(&redact(line, &key));
    if accounts.is_empty() {
        return Err(before.stopped(
            &WORDS,
            format!(
                "This key sees no {} account in Zernio, and brain reads only those",
                platforms_read()
            ),
        ));
    }
    writeln!(out, "Zernio holds these accounts:")?;
    for (n, a) in accounts.iter().enumerate() {
        writeln!(out, "{}", shown(&account_line(n + 1, a)))?;
    }
    if !other.is_empty() {
        let names: Vec<String> = other
            .iter()
            .map(|a| format!("{} {}", a.platform, a.name()))
            .collect();
        let line = format!("Not read by brain, so not offered: {}.", names.join(", "));
        writeln!(out, "{}", shown(&line))?;
    }
    writeln!(
        out,
        "Which should brain read? Type their numbers, such as 1 3, or all, and press Enter."
    )?;
    out.flush()?;
    let chosen = ticked(&answer(input)?, &accounts).map_err(|e| before.stopped(&WORDS, e))?;
    secrets.store(&key).map_err(|e| {
        before.stopped(
            &WORDS,
            format!(
                "brain keeps a key only in this computer's secret store, and it could not: {e}"
            ),
        )
    })?;
    if let Err(e) = Config::edit(dirs, |c| c.feed.zernio.accounts = chosen.clone()) {
        let saved = format!("the choice could not be saved in the config ({e:#})");
        return Err(before.put_back(&WORDS, saved, |old| secrets.store(old), || secrets.forget()));
    }
    writeln!(
        out,
        "Connected. brain reads {} of {} accounts.",
        chosen.len(),
        accounts.len()
    )?;
    Ok(chosen)
}
