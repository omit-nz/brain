//! A debug build's stand-in for the system's store, asked for with `BRAIN_TEST_SECRETS=1`, so a
//! test needs no store: one owner-only file a secret, in a folder a service under the data
//! folder. No release build has
//! this module.

use std::io;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::Service;
use crate::dirs::Dirs;
use crate::fs::{Privacy, checked, create_dir_private, read_in, remove, write_atomic};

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
    let item = item(service, name);
    // Asked before the folder is made: a refused name leaves nothing behind.
    checked(&dirs.data, &item)?;
    create_dir_private(&dirs.data.join(folder(service)))?;
    write_atomic(&dirs.data, &item, secret, Privacy::Private)
}

pub(super) fn load(
    service: Service,
    dirs: &Dirs,
    name: &str,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    Ok(read_in(&dirs.data, &item(service, name))?.map(Zeroizing::new))
}

pub(super) fn forget(service: Service, dirs: &Dirs, name: &str) -> io::Result<()> {
    remove(&checked(&dirs.data, &item(service, name))?)
}

#[cfg(test)]
mod tests {
    use super::super::Service;
    use super::{forget, item, load, store};
    use crate::dirs::Dirs;

    #[test]
    fn a_name_that_leaves_the_data_folder_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        crate::fs::create_dir_private(&dirs.data).unwrap();
        for service in [Service::Team, Service::Sync, Service::Feed] {
            assert!(store(service, &dirs, "../../outside", b"not kept").is_err());
            assert!(load(service, &dirs, "../../outside").is_err());
            assert!(forget(service, &dirs, "../../outside").is_err());
        }
        assert!(
            !dirs.data.join(super::FOLDER).exists(),
            "a refused store made its folder"
        );
    }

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
