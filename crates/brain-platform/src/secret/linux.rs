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
use super::{Service, entry, hash_of_id};

/// A service started by the first call to it has this long to come up.
const LIMIT: Duration = Duration::from_secs(30);

static OVERDUE: Overdue = Overdue::new(Vec::new());

/// What `call` makes of the account's entry, once the keyring is seen to need no window.
fn on<T: Send + 'static>(
    service: Service,
    account: &str,
    call: impl FnOnce(&Entry) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let account = account.to_owned();
    within(&OVERDUE, LIMIT, move || {
        unlocked(service, &account)?;
        let entry = Store::new()
            .and_then(|store| store.build(service.name(), &account, None))
            .map_err(entry::refused)?;
        call(&entry)
    })
}

/// That there is a default keyring, and that neither it nor an item of this account is locked. A
/// locked keyring may name none of its items, so this is asked even where nothing is found, and
/// before the search, which KeePassXC can answer with a window where all it holds is locked.
fn unlocked(service: Service, account: &str) -> io::Result<()> {
    let why = |kind, what: &str, e: secret_service::Error| {
        io::Error::new(kind, format!("the Secret Service refused: {what}{e}"))
    };
    let refused = |e| why(io::ErrorKind::Other, "", e);
    // No secret is read over this connection, so its session needs no key exchange.
    let secrets =
        SecretService::connect(EncryptionType::Plain).map_err(|e| why(no_connection(&e), "", e))?;
    let keyring = secrets
        .get_default_collection()
        .map_err(|e| match no_keyring(&e) {
            io::ErrorKind::Unsupported => {
                why(io::ErrorKind::Unsupported, "no default keyring: ", e)
            }
            _ => refused(e),
        })?;
    let ours = HashMap::from([("service", service.name()), ("username", account)]);
    if keyring.is_locked().map_err(refused)?
        || !secrets
            .search_items(ours)
            .map_err(refused)?
            .locked
            .is_empty()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the keyring is locked: unlock it, then try again",
        ));
    }
    Ok(())
}

/// With no session bus, or no Secret Service on it, there is no store brain can use, which a
/// caller tells apart from one that is there and failed.
fn no_connection(e: &secret_service::Error) -> io::ErrorKind {
    let absent = match e {
        // The bus's address says there is none.
        secret_service::Error::Unavailable => true,
        // No socket at the address, or one nothing listens on.
        secret_service::Error::Zbus(zbus::Error::Connection(e, _)) => matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        ),
        // The bus has no Secret Service, and none it can start.
        secret_service::Error::Zbus(zbus::Error::MethodError(name, ..)) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        ),
        _ => false,
    };
    if absent {
        io::ErrorKind::Unsupported
    } else {
        io::ErrorKind::Other
    }
}

/// Only the service's own "no such keyring" is a store that is not there. A bus that fails on the
/// way is not.
fn no_keyring(e: &secret_service::Error) -> io::ErrorKind {
    match e {
        secret_service::Error::NoResult => io::ErrorKind::Unsupported,
        _ => io::ErrorKind::Other,
    }
}

/// Team sync's secrets are bytes, kept as hex digits since KDE's wallet keeps only text. The
/// `Sync` and `Feed` items are kept as their bytes, as brain 0.14 kept a feed's key.
pub(super) fn store(service: Service, account: &str, secret: &[u8]) -> io::Result<()> {
    let kept = match service {
        Service::Team => hex(secret),
        Service::Sync | Service::Feed => Zeroizing::new(secret.to_vec()),
    };
    on(service, account, move |item| entry::store(item, &kept))
}

pub(super) fn load(service: Service, account: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let held = on(service, account, |item| entry::load(item, || Ok(())))?;
    match service {
        Service::Team => held.map(|text| unhex(&text)).transpose(),
        Service::Sync | Service::Feed => Ok(held),
    }
}

pub(super) fn forget(service: Service, account: &str) -> io::Result<()> {
    on(service, account, |item| entry::forget(item, || Ok(())))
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
    use std::io;

    use super::{hex, no_keyring, unhex};

    #[test]
    fn only_no_such_keyring_reads_as_no_store() {
        let none = secret_service::Error::NoResult;
        assert_eq!(no_keyring(&none), io::ErrorKind::Unsupported);
        let failed = secret_service::Error::Unavailable;
        assert_eq!(no_keyring(&failed), io::ErrorKind::Other);
    }

    #[test]
    fn text_that_is_not_a_secret_is_refused() {
        assert_eq!(hex(&[0x00, 0x9f, 0xff]).as_slice(), b"009fff");
        assert_eq!(unhex(b"009fff").unwrap().as_slice(), [0x00, 0x9f, 0xff]);
        assert!(unhex(b"0").is_err(), "half a byte");
        assert!(unhex(b"0g").is_err(), "not a digit");
        assert!(unhex(b"g0").is_err(), "not a digit");
    }
}
