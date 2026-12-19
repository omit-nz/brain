//! What a `keyring` entry's answer means on Windows and Linux. A store that is refused or absent
//! is an error: only "no entry" is no secret, and only once the store is shown to be one that
//! would have answered with it.

use std::io;

use keyring_core::{Entry, Error};
use zeroize::Zeroizing;

pub(super) fn refused(e: Error) -> io::Error {
    io::Error::other(format!("the secret store refused: {e}"))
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

/// Whether the store takes a write, asked of an entry nothing is kept under. A store that refuses
/// writes is not believed when it says there is nothing to read.
#[cfg(any(windows, test))]
pub(super) fn takes_a_write(probe: &Entry) -> io::Result<()> {
    store(probe, b"probe")?;
    forget(probe, || Ok(()))
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::io;
    use std::sync::Arc;

    use keyring_core::api::{CredentialApi, CredentialStoreApi};
    use keyring_core::{Entry, Error, mock};

    use super::{forget, load, store, takes_a_write};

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
        takes_a_write(&clean).unwrap();
        assert!(load(&clean, looks).unwrap().is_none(), "the probe was left");
        assert!(takes_a_write(&unreachable_store(false)).is_err());
        assert!(takes_a_write(&unreachable_store(true)).is_err());
        let probe = || takes_a_write(&unreachable_store(false));
        assert!(load(&unreachable_store(false), probe).is_err());
        assert!(forget(&unreachable_store(false), probe).is_err());
    }
}
