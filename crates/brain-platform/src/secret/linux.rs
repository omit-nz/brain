//! The Secret Service: GNOME Keyring, KDE's wallet or another program that answers for them. With
//! none, or no unlocked default keyring, every call refuses.
//!
//! brain never has a keyring unlocked. The store crate would, by a window the person did not ask
//! for, waited on for as long as it is open, so what is locked is asked first. A keyring locked
//! between the two can still raise that window, and a service can hang, so a call is also given up
//! on after `LIMIT`.

use std::collections::HashMap;
use std::io;
use std::time::Duration;

use keyring_core::Entry;
use keyring_core::api::CredentialStoreApi;
use secret_service::EncryptionType;
use secret_service::blocking::SecretService;
use zbus_secret_service_keyring_store::Store;
use zeroize::Zeroizing;

use super::deadline::{Overdue, within};
use super::{SERVICE, entry, hash_of_id};

/// A service started by the first call to it has this long to come up.
const LIMIT: Duration = Duration::from_secs(30);

static OVERDUE: Overdue = Overdue::new(Vec::new());

/// What `call` makes of the account's entry, once the keyring is seen to need no window.
fn on<T: Send + 'static>(
    account: &str,
    call: impl FnOnce(&Entry) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let account = account.to_owned();
    within(&OVERDUE, LIMIT, move || {
        unlocked(&account)?;
        let entry = Store::new()
            .and_then(|store| store.build(SERVICE, &account, None))
            .map_err(entry::refused)?;
        call(&entry)
    })
}

/// That there is a default keyring, and that neither it nor an item of this account is locked. A
/// locked keyring may name none of its items, so this is asked even where nothing is found, and
/// before the search, which KeePassXC can answer with a window where all it holds is locked.
fn unlocked(account: &str) -> io::Result<()> {
    let refused = |what: &str, e: secret_service::Error| {
        io::Error::other(format!("the Secret Service refused: {what}{e}"))
    };
    let service = SecretService::connect(EncryptionType::Dh).map_err(|e| refused("", e))?;
    let keyring = service
        .get_default_collection()
        .map_err(|e| refused("no default keyring: ", e))?;
    let ours = HashMap::from([("service", SERVICE), ("username", account)]);
    if keyring.is_locked().map_err(|e| refused("", e))?
        || !service
            .search_items(ours)
            .map_err(|e| refused("", e))?
            .locked
            .is_empty()
    {
        return Err(io::Error::other(
            "the keyring is locked: unlock it, then try again",
        ));
    }
    Ok(())
}

/// Kept as hex digits: KDE's wallet keeps only text.
pub(super) fn store(account: &str, secret: &[u8]) -> io::Result<()> {
    let text = hex(secret);
    on(account, move |item| entry::store(item, &text))
}

pub(super) fn load(account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let held = on(account, |item| entry::load(item, || Ok(())))?;
    held.map(|text| unhex(&text)).transpose()
}

pub(super) fn forget(account: &str) -> io::Result<()> {
    on(account, |item| entry::forget(item, || Ok(())))
}

pub(super) fn machine_hash() -> [u8; 32] {
    hash_of_id(["/etc/machine-id", "/var/lib/dbus/machine-id"].map(std::fs::read_to_string))
        .expect("this computer gave no machine id")
}

fn hex(secret: &[u8]) -> Zeroizing<Vec<u8>> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = Zeroizing::new(Vec::with_capacity(2 * secret.len()));
    for byte in secret {
        text.push(DIGITS[usize::from(byte >> 4)]);
        text.push(DIGITS[usize::from(byte & 15)]);
    }
    text
}

fn unhex(text: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a secret brain wrote");
    let digit = |d: u8| char::from(d).to_digit(16).ok_or_else(bad);
    let (pairs, half) = text.as_chunks::<2>();
    if !half.is_empty() {
        return Err(bad());
    }
    let mut secret = Zeroizing::new(Vec::with_capacity(pairs.len()));
    for [high, low] in pairs {
        secret.push((digit(*high)? << 4 | digit(*low)?) as u8);
    }
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::{hex, unhex};

    #[test]
    fn text_that_is_not_a_secret_is_refused() {
        assert_eq!(hex(&[0x00, 0x9f, 0xff]).as_slice(), b"009fff");
        assert_eq!(unhex(b"009fff").unwrap().as_slice(), [0x00, 0x9f, 0xff]);
        assert!(unhex(b"0").is_err(), "half a byte");
        assert!(unhex(b"0g").is_err(), "not a digit");
        assert!(unhex(b"g0").is_err(), "not a digit");
    }
}
