//! A debug build's stand-in for the system's store, asked for with `BRAIN_TEST_SECRETS=1`, so a
//! test needs no store: one owner-only file a secret, in a folder a service under the data
//! folder. No release build has
//! this module.

use std::io;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::Service;
use crate::dirs::Dirs;
use crate::fs::{Privacy, create_dir_private, remove, write_atomic};

const FOLDER: &str = "test-secrets";

pub(super) fn asked() -> bool {
    std::env::var_os("BRAIN_TEST_SECRETS").is_some_and(|v| v == "1")
}

fn folder(service: Service) -> PathBuf {
    Path::new(FOLDER).join(format!("{service:?}"))
}

fn item(service: Service, name: &str) -> PathBuf {
    folder(service).join(name)
}

pub(super) fn store(service: Service, dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    create_dir_private(&dirs.data.join(folder(service)))?;
    write_atomic(&dirs.data, &item(service, name), secret, Privacy::Private)
}

pub(super) fn load(
    service: Service,
    dirs: &Dirs,
    name: &str,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match std::fs::read(dirs.data.join(item(service, name))) {
        Ok(held) => Ok(Some(Zeroizing::new(held))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn forget(service: Service, dirs: &Dirs, name: &str) -> io::Result<()> {
    remove(&dirs.data.join(item(service, name)))
}

#[cfg(test)]
mod tests {
    use super::super::Service;
    use super::{item, store};
    use crate::dirs::Dirs;

    #[test]
    fn a_stand_in_file_is_its_owners_alone() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        store(Service::Sync, &dirs, "seed", b"a made-up secret").unwrap();
        let held = dirs
            .data
            .join(item(Service::Sync, "seed"))
            .metadata()
            .unwrap();
        assert!(held.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(held.permissions().mode() & 0o077, 0);
        }
        // On Windows a file takes its folder's access list, and the data folder is the person's.
    }
}
