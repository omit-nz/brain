//! Holds: the chats and numbers brain keeps nothing of. A hold is written straight to the store,
//! by whoever asks for it, in one transaction; the daemon is left to delete the files.
//!
//! A person has two addresses, by number and by linked id, and a hold is on both: the one asked
//! for and the one the link has learned is the same person's. One learned later is held as it is
//! learned.

use std::collections::BTreeSet;
use std::fmt;

use anyhow::bail;
use brain_index::store::Store;
use brain_index::whatsapp::{WaChat, WaTx};
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use jiff::Timestamp;
use whatsapp_rust::{Jid, Server};

use brain_index::whatsapp::NAMES_PRINT;
pub use brain_index::whatsapp::{Delete, HeldBy};

use crate::{chat_hash, session};

/// The Names key is gone, or is another than the one the holds were taken under. They would match
/// nothing, which must not read as there being none.
#[derive(Debug)]
pub struct NamesLost;

impl fmt::Display for NamesLost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "brain cannot tell which chats you keep out: the Keychain item {} is gone or is not \
             the one it used, so brain reads and records nothing from WhatsApp, and cannot link, \
             hold or unhold, and linking again will not help. Put that item back in your login \
             Keychain, from the Keychain or the Mac it was on, and brain starts again. Unlinking \
             WhatsApp still works, and a yes in its window deletes what brain stored",
            Item::Names.service()
        )
    }
}

impl std::error::Error for NamesLost {}

/// The key chats are hashed under, checked to be the one this store's holds were taken under.
/// `make` is for what may be the first to need it, a link or a hold being asked for: it is made
/// only for a store that has never had one.
pub(crate) fn names_key(keychain: &dyn Keychain, store: &Store, make: bool) -> anyhow::Result<Key> {
    if let Some(print) = store.meta(NAMES_PRINT)? {
        return kept_key(keychain, &print);
    }
    // Under the store's write lock, so a second first caller finds the key and print of the first
    // instead of writing its own over them.
    store.wa_write(|_| {
        if let Some(print) = store.meta(NAMES_PRINT)? {
            return kept_key(keychain, &print);
        }
        let key = match make {
            true => keychain.make(Item::Names)?,
            false => keychain.get(Item::Names)?,
        };
        store.set_meta(NAMES_PRINT, &print_of(&key))?;
        Ok(key)
    })
}

/// The Names key the store has the print `print` of.
fn kept_key(keychain: &dyn Keychain, print: &str) -> anyhow::Result<Key> {
    let key = match keychain.get(Item::Names) {
        Err(KeyError::Missing) => bail!(NamesLost),
        key => key?,
    };
    if print_of(&key) != print {
        bail!(NamesLost);
    }
    Ok(key)
}

fn print_of(key: &Key) -> String {
    session::hmac(key.bytes(), b"brain whatsapp names key")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What a held chat's name is kept as, so that it can be named once brain has deleted it. Neither
/// case nor the space around it tells two apart.
pub(crate) fn name_hash(names: &Key, name: &str) -> [u8; 32] {
    let name = format!("name\0{}", name.trim().to_lowercase());
    session::hmac(names.bytes(), name.as_bytes())
}

/// A chat as a person or an agent names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatRef {
    Name(String),
    /// A number with its country code, digits only.
    Number(String),
    /// One of the chats a name matched, by its place among brain's.
    Id(i64),
}

impl ChatRef {
    /// `+` starts a number, `#` one of the chats listed for a name; anything else is a name.
    pub fn parse(chat: &str) -> anyhow::Result<ChatRef> {
        let chat = chat.trim();
        if chat.starts_with('+') {
            return ChatRef::number(chat);
        }
        let id = chat.strip_prefix('#').and_then(|id| id.parse().ok());
        Ok(id.map_or_else(|| ChatRef::Name(chat.to_owned()), ChatRef::Id))
    }

    /// A number as the company's records write it, `+` and its country code first.
    pub fn number(number: &str) -> anyhow::Result<ChatRef> {
        // A trunk zero in brackets is dialled at home and left out abroad: it is no digit of the number.
        let digits: Option<String> = number
            .trim()
            .strip_prefix('+')
            .filter(|rest| !has_trunk_zero(rest))
            .map(|rest| {
                rest.chars()
                    .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')'))
                    .collect()
            });
        match digits {
            Some(digits)
                if (7..=15).contains(&digits.len())
                    && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                Ok(ChatRef::Number(digits))
            }
            _ => bail!(
                "a number is a + and its country code, as in +44 20 7946 0000, with no trunk zero in brackets"
            ),
        }
    }
}

/// Whether a bracketed part of a number starts with 0, as `(0)`, `(01)` and `( 020 )` do.
fn has_trunk_zero(number: &str) -> bool {
    number.split('(').skip(1).any(|part| {
        let inside = part.split(')').next().unwrap_or_default();
        inside.trim_start().starts_with('0')
    })
}

/// Who a hold is for and when what brain has goes.
#[derive(Debug, Clone, Copy)]
pub struct Held {
    pub by: HeldBy,
    pub delete: Delete,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HoldOutcome {
    /// Nothing more is recorded. `waits` when what brain already has waits for a yes.
    Held { waits: bool },
    /// The name is more than one chat's, or only part of one: nothing is held.
    Candidates(Vec<WaChat>),
    /// No chat is called that: nothing is held.
    Nothing,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unheld {
    /// A window has to say yes.
    Asked,
    /// This holder holds none of it; `by_another` when the other one does.
    NotHeld {
        by_another: bool,
    },
    Candidates(Vec<WaChat>),
    Nothing,
}

/// Holds `chat`, whether brain has seen it or not.
pub fn set(
    store: Store,
    keychain: &dyn Keychain,
    chat: &ChatRef,
    held: Held,
    now: Timestamp,
) -> anyhow::Result<HoldOutcome> {
    // With no key ever, brain has seen no chat, so only a number means anyone.
    if !matches!(chat, ChatRef::Number(_)) && store.meta(NAMES_PRINT)?.is_none() {
        return Ok(HoldOutcome::Nothing);
    }
    let names = names_key(keychain, &store, true)?;
    let session = session_key(keychain)?;
    store.wa_destroy(|wa| {
        let addresses = match find(wa, &names, chat)? {
            Found::These(addresses) => addresses,
            Found::Candidates(chats) => return Ok(HoldOutcome::Candidates(chats)),
            Found::Nothing => return Ok(HoldOutcome::Nothing),
        };
        let waits = hold(wa, &names, session.as_ref(), addresses, held, now)?;
        Ok(HoldOutcome::Held { waits })
    })
}

/// Asks for the holds of `by` on `chat` to be lifted. The daemon shows the window.
pub fn unhold(
    store: Store,
    keychain: &dyn Keychain,
    chat: &ChatRef,
    by: HeldBy,
    now: Timestamp,
) -> anyhow::Result<Unheld> {
    // With no key ever there is no hold, and none is made to find that out.
    if store.meta(NAMES_PRINT)?.is_none() {
        return Ok(match chat {
            ChatRef::Number(_) => Unheld::NotHeld { by_another: false },
            ChatRef::Name(_) | ChatRef::Id(_) => Unheld::Nothing,
        });
    }
    let names = names_key(keychain, &store, false)?;
    let session = session_key(keychain)?;
    let tail = match chat {
        ChatRef::Number(digits) => digits.get(digits.len().saturating_sub(4)..),
        ChatRef::Name(_) | ChatRef::Id(_) => None,
    };
    store.wa_write(|wa| {
        let deleted = match chat {
            ChatRef::Name(name) if !name.trim().is_empty() => {
                wa.held_named(&name_hash(&names, name))?
            }
            _ => Vec::new(),
        };
        // A held chat's name means it, whatever chats are called that now.
        let found = match deleted.is_empty() {
            true => find(wa, &names, chat)?,
            false => Found::These(deleted),
        };
        let addresses = match found {
            Found::These(addresses) => addresses,
            Found::Candidates(chats) => return Ok(Unheld::Candidates(chats)),
            Found::Nothing => return Ok(Unheld::Nothing),
        };
        let addresses = spread(wa, &names, session.as_ref(), addresses)?;
        if wa.ask_lift(&addresses, by, tail, now)? {
            return Ok(Unheld::Asked);
        }
        let mut by_another = false;
        for address in &addresses {
            by_another |= wa.held(address)?;
        }
        Ok(Unheld::NotHeld { by_another })
    })
}

/// What the person ticked of the chats the link showed them, held as their own command holds, and
/// the account is reviewed, all at once, so nothing is rendered in between.
pub(crate) fn review(
    store: &Store,
    names: &Key,
    session: &Key,
    chats: &[i64],
    now: Timestamp,
) -> anyhow::Result<()> {
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };
    store.wa_destroy(|wa| {
        let ticked = wa
            .chats()?
            .into_iter()
            .filter(|(chat, _)| chats.contains(&chat.id))
            .map(|(_, address)| address)
            .collect();
        hold(wa, names, Some(session), ticked, held, now)?;
        wa.set_reviewed()
    })
}

/// Whether a line `sender` wrote in `chat` is dropped. Call it in the transaction that inserts the
/// line, so a hold and an arriving message cannot pass each other.
pub fn is_held_in(wa: &WaTx, names: &Key, chat: &Jid, sender: &Jid) -> anyhow::Result<bool> {
    wa.drops(&chat_hash(names, chat), &chat_hash(names, sender))
}

/// The Session key, when there is one: without it there is no link to have learned anything from.
fn session_key(keychain: &dyn Keychain) -> Result<Option<Key>, KeyError> {
    match keychain.get(Item::Session) {
        Err(KeyError::Missing) => Ok(None),
        key => key.map(Some),
    }
}

enum Found {
    These(Vec<Vec<u8>>),
    Candidates(Vec<WaChat>),
    Nothing,
}

/// The chats a door means, when it asks about them and holds nothing.
#[derive(Debug)]
pub enum Meant {
    Chats(Vec<i64>),
    /// More than one it could be.
    Candidates(Vec<WaChat>),
}

/// The chats `chat` means, read as a hold reads it.
pub fn meant(store: &Store, keychain: &dyn Keychain, chat: &ChatRef) -> anyhow::Result<Meant> {
    let names = names_key(keychain, store, false)?;
    store.wa_read(|wa| {
        Ok(match find(wa, &names, chat)? {
            Found::These(addresses) => {
                let mut chats = wa.chats()?;
                chats.retain(|(_, address)| addresses.contains(address));
                Meant::Chats(chats.into_iter().map(|(chat, _)| chat.id).collect())
            }
            Found::Candidates(chats) => Meant::Candidates(chats),
            Found::Nothing => Meant::Chats(Vec::new()),
        })
    })
}

/// The hashes of the addresses `chat` names. A name takes one chat, spelled whole.
fn find(wa: &WaTx, names: &Key, chat: &ChatRef) -> anyhow::Result<Found> {
    let name = match chat {
        ChatRef::Number(digits) => {
            let address = Jid::new(digits.as_str(), Server::Pn);
            return Ok(Found::These(vec![chat_hash(names, &address).to_vec()]));
        }
        ChatRef::Id(id) => {
            let chats = wa.chats()?;
            // A chat called `#3` is as much meant as the third place: ask which.
            let called = format!("#{id}");
            let alike = |c: &WaChat| c.id == *id || c.name.trim().to_lowercase() == called;
            if chats.iter().filter(|(c, _)| alike(c)).count() > 1 {
                let chats = chats.into_iter().map(|(c, _)| c).filter(alike).collect();
                return Ok(Found::Candidates(chats));
            }
            let at = chats.into_iter().find(|(c, _)| c.id == *id);
            return Ok(at.map_or(Found::Nothing, |(_, hash)| Found::These(vec![hash])));
        }
        ChatRef::Name(name) => name.to_lowercase(),
    };
    let whole = |(chat, _): &(WaChat, Vec<u8>)| chat.name.to_lowercase() == name;
    let mut chats = wa.chats()?;
    chats.retain(|(c, _)| !name.is_empty() && c.name.to_lowercase().contains(&name));
    // A chat called just that is the one meant, whatever other names have those words in them.
    let spelled_whole = chats.iter().any(whole);
    if spelled_whole {
        chats.retain(whole);
    }
    Ok(match chats.len() {
        0 => Found::Nothing,
        1 if spelled_whole => Found::These(chats.into_iter().map(|(_, hash)| hash).collect()),
        _ => Found::Candidates(chats.into_iter().map(|(chat, _)| chat).collect()),
    })
}

/// `addresses` with the other addresses of the same people, as far as the link has learned them.
fn spread(
    wa: &WaTx,
    names: &Key,
    session: Option<&Key>,
    addresses: Vec<Vec<u8>>,
) -> anyhow::Result<Vec<Vec<u8>>> {
    let mappings = match session {
        Some(session) => session::mappings(wa, session)?,
        None => Vec::new(),
    };
    let pairs: Vec<(String, [Vec<u8>; 2])> = mappings
        .into_iter()
        .map(|entry| {
            let pn = Jid::new(entry.phone_number.as_str(), Server::Pn);
            let lid = Jid::new(entry.lid.as_str(), Server::Lid);
            let hashes = [pn, lid].map(|jid| chat_hash(names, &jid).to_vec());
            (entry.phone_number, hashes)
        })
        .collect();
    let mut all: BTreeSet<Vec<u8>> = addresses.into_iter().collect();
    let numbers: BTreeSet<&str> = pairs
        .iter()
        .filter(|(_, hashes)| hashes.iter().any(|hash| all.contains(hash)))
        .map(|(number, _)| number.as_str())
        .collect();
    for (number, hashes) in &pairs {
        if numbers.contains(number.as_str()) {
            all.extend(hashes.iter().cloned());
        }
    }
    Ok(all.into_iter().collect())
}

/// Holds every address of those in `addresses`, and takes what was waiting to be read of them.
fn hold(
    wa: &WaTx,
    names: &Key,
    session: Option<&Key>,
    addresses: Vec<Vec<u8>>,
    held: Held,
    now: Timestamp,
) -> anyhow::Result<bool> {
    let mut waits = false;
    for address in spread(wa, names, session, addresses)? {
        let name_hash = |name: &str| name_hash(names, name);
        waits |= wa.hold(&address, held.by, held.delete, now, &name_hash)?;
    }
    let own = match session {
        Some(session) => session::own_in(wa, names, session)?,
        None => Vec::new(),
    };
    session::drop_waiting(wa, &own)?;
    Ok(waits)
}
