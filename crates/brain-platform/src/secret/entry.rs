//! What a `keyring` entry's answer means, on every system. A store that is refused or absent is
//! an error: only "no entry" is no secret, and only once the store is shown to be one that would
//! have answered with it.

use std::io;
#[cfg(any(windows, target_os = "macos", test))]
use std::sync::{Mutex, PoisonError};

use keyring_core::{Entry, Error};
use zeroize::Zeroizing;

pub(super) fn refused(e: Error) -> io::Error {
    let store = if cfg!(target_os = "macos") {
        "the Keychain"
    } else {
        "the secret store"
    };
    let kind = match e {
        Error::NoStorageAccess(_) => io::ErrorKind::PermissionDenied,
        Error::NotSupportedByStore(_) => io::ErrorKind::Unsupported,
        Error::BadEncoding(_) | Error::BadDataFormat(..) => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    };
    // A secret's bytes are never in an error.
    let why = match &e {
        Error::BadEncoding(_) | Error::BadDataFormat(..) => "an item it could not read".into(),
        other => other.to_string(),
    };
    io::Error::new(kind, format!("{store} refused: {why}"))
}

pub(super) fn store(entry: &Entry, secret: &[u8]) -> io::Result<()> {
    entry.set_secret(secret).map_err(refused)
}

/// `may_look` runs where nothing is found, and refuses if the store might not have said.
pub(super) fn load(
    entry: &Entry,
    may_look: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match entry.get_secret() {
        Ok(secret) => Ok(Some(Zeroizing::new(secret))),
        Err(Error::NoEntry) => may_look().map(|()| None),
        Err(e) => Err(refused(e)),
    }
}

/// `may_look` runs where there was nothing to delete, as in `load`.
pub(super) fn forget(entry: &Entry, may_look: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(Error::NoEntry) => may_look(),
        Err(e) => Err(refused(e)),
    }
}

/// `load` on the store whose entries `item` makes, where only a write shows that the store may be
/// looked in: the Keychain and the Credential Manager. `may_write` is asked before that write and can
/// refuse it.
#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn load_probed(
    account: &str,
    may_write: impl FnOnce() -> io::Result<()>,
    item: impl Fn(&str) -> io::Result<Entry>,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    load(&item(account)?, || {
        may_write().and_then(|()| reachable(&item))
    })
}

/// `forget`, as `load_probed` is `load`.
#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn forget_probed(
    account: &str,
    may_write: impl FnOnce() -> io::Result<()>,
    item: impl Fn(&str) -> io::Result<Entry>,
) -> io::Result<()> {
    forget(&item(account)?, || {
        may_write().and_then(|()| reachable(&item))
    })
}

/// Whether the store takes a write, asked of an entry nothing is kept under, which `item` makes.
/// A read or a delete that may not look can answer "no entry": a Mac user with no desktop login
/// gets that from both, and only a write is refused. A Windows network logon is documented to be
/// refused all three, and brain does not rest on that. So nothing is taken to be missing until a
/// write is accepted.
#[cfg(any(windows, target_os = "macos", test))]
fn reachable(item: impl FnOnce(&str) -> io::Result<Entry>) -> io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let probe = item(&probe_account())?;
    store(&probe, b"probe")?;
    forget(&probe, || Ok(()))
}

/// An account no secret is kept under: every account of brain's own carries a folder hash.
/// Each process has its own, so one never deletes another's between its write and its delete.
#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn probe_account() -> String {
    format!("never-stored/{}", std::process::id())
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::cell::RefCell;
    use std::io;
    use std::sync::Arc;

    use keyring_core::api::{CredentialApi, CredentialStoreApi};
    use keyring_core::{Entry, Error, mock};

    use super::{forget, forget_probed, load, load_probed, reachable, refused, store};

    fn entry() -> Entry {
        mock::Store::new()
            .unwrap()
            .build("service", "account", None)
            .unwrap()
    }

    fn fail_next(entry: &Entry, error: Error) {
        entry
            .as_any()
            .downcast_ref::<mock::Cred>()
            .unwrap()
            .set_error(error);
    }

    /// Every way a real store says no but "no entry": no logon session, a locked keyring, a
    /// dismissed prompt, no Secret Service.
    fn refusals() -> [Error; 3] {
        let why = |s: &str| Box::new(io::Error::other(s.to_string()));
        [
            Error::NoStorageAccess(why("no logon session")),
            Error::PlatformFailure(why("no provider")),
            Error::NoDefaultStore,
        ]
    }

    fn looks() -> io::Result<()> {
        Ok(())
    }

    fn may_not_look() -> io::Result<()> {
        Err(io::Error::other("locked"))
    }

    #[test]
    fn a_secret_is_stored_read_and_deleted() {
        let entry = entry();
        store(&entry, b"seed").unwrap();
        let held = load(&entry, may_not_look).unwrap().unwrap();
        assert_eq!(held.as_slice(), b"seed");
        forget(&entry, may_not_look).unwrap();
        assert!(load(&entry, looks).unwrap().is_none());
    }

    /// Connecting a feed tells a refused store and a missing one from any other failure by these.
    #[test]
    fn a_refusal_keeps_its_kind() {
        let why = || Box::new(io::Error::other("no"));
        for (error, kind) in [
            (
                Error::NoStorageAccess(why()),
                io::ErrorKind::PermissionDenied,
            ),
            (
                Error::NotSupportedByStore("no".into()),
                io::ErrorKind::Unsupported,
            ),
            (Error::PlatformFailure(why()), io::ErrorKind::Other),
            // Only an item that is there and cannot be read lets a connect go on and replace it.
            (Error::BadEncoding(vec![0]), io::ErrorKind::InvalidData),
            (
                Error::BadDataFormat(vec![0], why()),
                io::ErrorKind::InvalidData,
            ),
        ] {
            assert_eq!(refused(error).kind(), kind);
        }
    }

    #[test]
    fn a_refusal_is_never_no_secret_and_never_forgotten() {
        for (i, call) in ["store", "load", "forget"].into_iter().enumerate() {
            for error in refusals() {
                let entry = entry();
                let said = error.to_string();
                fail_next(&entry, error);
                let answer = match i {
                    0 => store(&entry, b"seed"),
                    1 => load(&entry, looks).map(drop),
                    _ => forget(&entry, looks),
                };
                assert!(answer.is_err(), "{call}: {said}");
            }
        }
    }

    #[test]
    fn nothing_found_where_the_store_may_not_look_is_a_refusal() {
        assert!(load(&entry(), may_not_look).is_err());
        assert!(forget(&entry(), may_not_look).is_err());
        assert!(load(&entry(), looks).unwrap().is_none());
        forget(&entry(), looks).unwrap();
    }

    /// A store in a session that may not look, as a Mac's keychain answers one and a Windows
    /// network logon might: a write is refused, while a read and a delete say "no entry". Or one
    /// that takes a write and will not delete.
    struct Unreachable {
        writes: bool,
    }

    impl CredentialApi for Unreachable {
        fn set_secret(&self, _: &[u8]) -> keyring_core::Result<()> {
            if self.writes {
                Ok(())
            } else {
                Err(Error::NoStorageAccess(Box::new(io::Error::other("no"))))
            }
        }

        fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
            Err(Error::NoEntry)
        }

        fn delete_credential(&self) -> keyring_core::Result<()> {
            if self.writes {
                Err(Error::NoStorageAccess(Box::new(io::Error::other("kept"))))
            } else {
                Err(Error::NoEntry)
            }
        }

        fn get_credential(&self) -> keyring_core::Result<Option<Arc<keyring_core::Credential>>> {
            Ok(None)
        }

        fn get_specifiers(&self) -> Option<(String, String)> {
            None
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn unreachable_store(writes: bool) -> Entry {
        Entry::new_with_credential(Arc::new(Unreachable { writes }))
    }

    #[test]
    fn a_probe_passes_only_where_the_store_writes_and_deletes() {
        let clean = entry();
        let mut asked = None;
        reachable(|account| {
            asked = Some(account.to_string());
            Ok(clean)
        })
        .unwrap();
        let ours = format!("never-stored/{}", std::process::id());
        assert_eq!(asked, Some(ours));
        assert!(reachable(|_| Ok(unreachable_store(false))).is_err());
        assert!(reachable(|_| Ok(unreachable_store(true))).is_err());
        let probe = || reachable(|_| Ok(unreachable_store(false)));
        assert!(load(&unreachable_store(false), probe).is_err());
        assert!(forget(&unreachable_store(false), probe).is_err());
    }

    /// The delete itself may answer "no entry" in a session that may not look.
    #[test]
    fn a_probed_store_that_takes_no_write_holds_nothing_back_as_missing() {
        let unreachable = |_: &str| Ok(unreachable_store(false));
        assert!(load_probed("account", looks, unreachable).is_err());
        assert!(forget_probed("account", looks, unreachable).is_err());
        let store = mock::Store::new().unwrap();
        let item = |account: &str| Ok(store.build("service", account, None).unwrap());
        assert!(load_probed("account", looks, item).unwrap().is_none());
        forget_probed("account", looks, item).unwrap();
    }

    #[test]
    fn nothing_is_written_where_a_write_would_raise_a_window() {
        let held = mock::Store::new().unwrap();
        let asked = RefCell::new(Vec::new());
        let item = |account: &str| {
            asked.borrow_mut().push(account.to_string());
            Ok(held.build("service", account, None).unwrap())
        };
        assert!(load_probed("account", may_not_look, item).is_err());
        assert!(forget_probed("account", may_not_look, item).is_err());
        assert_eq!(*asked.borrow(), ["account", "account"], "a probe was made");

        // What is found needs no write, so it is read and removed as ever.
        store(&item("account").unwrap(), b"seed").unwrap();
        let found = load_probed("account", may_not_look, item).unwrap();
        assert_eq!(found.unwrap().as_slice(), b"seed");
        forget_probed("account", may_not_look, item).unwrap();
        assert!(load(&item("account").unwrap(), looks).unwrap().is_none());
    }

    #[test]
    fn a_probe_leaves_nothing_behind() {
        let store = mock::Store::new().unwrap();
        let item = |account: &str| Ok(store.build("service", account, None).unwrap());
        reachable(item).unwrap();
        let left = item(&super::probe_account()).unwrap();
        assert!(load(&left, looks).unwrap().is_none(), "the probe was left");
    }
}
