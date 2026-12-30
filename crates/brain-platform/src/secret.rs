//! Secrets live in the system's own store, through this one interface: the Keychain on macOS, the
//! Credential Manager on Windows and the Secret Service on Linux. A release build never falls back
//! to a file: with no store, every call refuses.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::dirs::Dirs;

#[cfg(any(target_os = "linux", test))]
mod deadline;
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
mod entry;
#[cfg(debug_assertions)]
mod file;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

/// The service of the items `store`, `load` and `forget` keep, and of team sync's. The account name
/// carries a hash of the data folder, so a scratch `BRAIN_HOME` never reads the real one.
pub const SERVICE: &str = "nz.omit.brain.sync";

/// The service a feed's keys are kept under, apart from the others, so neither can read or replace
/// the other's item, even under the same name.
pub const FEED_SERVICE: &str = "nz.omit.brain.feed";

/// Which items these are, which settles everything a lookup goes by: the service, the account, on
/// macOS the keychain and on Linux whether the bytes are kept as hex.
///
/// `Feed` is the form brain 0.14 wrote, and `Sync`, what `store`, `load` and `forget` use, is that
/// same form under its own service. Neither changes, so a key kept by one build is found by the
/// next with nothing moved. `Team` is team sync's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Sync,
    Feed,
    Team,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Sync | Service::Team => SERVICE,
            Service::Feed => FEED_SERVICE,
        }
    }
}

pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    store_in(Service::Sync, dirs, name, secret)
}

pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    load_in(Service::Sync, dirs, name)
}

pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()> {
    forget_in(Service::Sync, dirs, name)
}

/// On Linux a store or forget that was given up on can still take effect, once the window it
/// waited on is answered.
pub fn store_in(service: Service, dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()> {
    #[cfg(debug_assertions)]
    if file::asked() {
        return file::store(service, dirs, name, secret);
    }
    system::store(service, &account(service, dirs, name), secret)
}

pub fn load_in(
    service: Service,
    dirs: &Dirs,
    name: &str,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    #[cfg(debug_assertions)]
    if file::asked() {
        return file::load(service, dirs, name);
    }
    system::load(service, &account(service, dirs, name))
}

pub fn forget_in(service: Service, dirs: &Dirs, name: &str) -> io::Result<()> {
    #[cfg(debug_assertions)]
    if file::asked() {
        return file::forget(service, dirs, name);
    }
    system::forget(service, &account(service, dirs, name))
}

/// A hash of this machine's id. A seed whose stored hash is not this one was copied here.
pub fn machine_hash() -> [u8; 32] {
    system::machine_hash()
}

/// The item's name and the data folder's hash. Team sync's folder is resolved, so every spelling
/// of it names the same items. The released form hashes the folder as spelled.
fn account(service: Service, dirs: &Dirs, name: &str) -> String {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    match service {
        Service::Sync | Service::Feed => {
            let folder = Sha256::digest(dirs.data.to_string_lossy().as_bytes());
            format!("{name}.{}", hex(&folder[..8]))
        }
        Service::Team => {
            let data = resolved(&dirs.data);
            let folder = Sha256::digest(data.as_os_str().as_encoded_bytes());
            format!("{}/{name}", hex(&folder[..16]))
        }
    }
}

/// The hash of the first of these that reads as an id, or nothing where none does.
#[cfg(any(windows, target_os = "linux", test))]
fn hash_of_id(read: impl IntoIterator<Item = io::Result<String>>) -> Option<[u8; 32]> {
    read.into_iter().flatten().find_map(|text| {
        let id = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        // A GUID or 32 hex digits. All zeros is an id nothing has set.
        let is_id = id.len() >= 32
            && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            && id.bytes().any(|b| !matches!(b, b'0' | b'-'));
        is_id.then(|| Sha256::digest(id).into())
    })
}

/// `path` made absolute, with what there is of it resolved, so it reads the same before and after
/// it is made.
fn resolved(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    path.canonicalize().unwrap_or_else(|_| {
        let Some(parent) = path.parent() else {
            return path.clone();
        };
        let mut out = resolved(parent);
        match path.file_name() {
            Some(name) => out.push(name),
            // With a parent and no name it ends in `..`, here past a folder not made yet.
            None => {
                out.pop();
            }
        }
        out
    })
}

/// brain knows no secret store on any other system.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod system {
    use std::io;

    use zeroize::Zeroizing;

    use super::Service;

    fn refused() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "brain has no secret store on this system",
        )
    }

    pub(super) fn store(_service: Service, _account: &str, _secret: &[u8]) -> io::Result<()> {
        Err(refused())
    }

    pub(super) fn load(
        _service: Service,
        _account: &str,
    ) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Err(refused())
    }

    pub(super) fn forget(_service: Service, _account: &str) -> io::Result<()> {
        Err(refused())
    }

    pub(super) fn machine_hash() -> [u8; 32] {
        panic!("brain has no machine id on this system")
    }
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::{Service, account, hash_of_id};
    use crate::dirs::Dirs;

    /// A constant in place of a missing id would let a seed copied between two machines that
    /// have none pass as one that never moved.
    #[test]
    fn a_missing_id_is_no_hash() {
        let guid = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
        let bare = "0123456789abcdef0123456789abcdef";
        let read = |texts: &[&str]| hash_of_id(texts.iter().map(|t| Ok(t.to_string())));
        for none in [
            "",
            "\n",
            "uninitialized\n",
            "00000000000000000000000000000000",
            "00000000-0000-0000-0000-000000000000",
            "0123456789abcdef",
            "not an id, though it is long enough",
        ] {
            assert_eq!(read(&[none]), None, "{none:?}");
        }
        let missing = || Err(std::io::Error::other("no such file"));
        assert_eq!(hash_of_id([missing()]), None);
        let hash = |id: &str| Some(<[u8; 32]>::from(Sha256::digest(id)));
        assert_eq!(read(&[guid]), hash(guid));
        assert_eq!(read(&[&format!("{bare}\n")]), hash(bare));
        assert_eq!(read(&["uninitialized", bare]), hash(bare));
        assert_eq!(hash_of_id([missing(), Ok(bare.into())]), hash(bare));
        assert_eq!(read(&[guid, bare]), hash(guid), "the first id is the one");
        // The registry counts the nuls a string was written with, however many.
        for nuls in ["\0", "\0\0"] {
            assert_eq!(read(&[&format!("{guid}{nuls}")]), hash(guid), "{nuls:?}");
        }
    }

    #[test]
    fn a_released_account_is_the_folder_as_spelled() {
        let of = |data: &str| {
            let mut dirs = Dirs::from_home(std::path::Path::new("/"));
            dirs.data = data.into();
            account(Service::Feed, &dirs, "key")
        };
        assert_eq!(
            of("/brain-released-form-test"),
            "key.ad74d218f4c311f5",
            "the form 0.14 wrote"
        );
        assert_ne!(
            of("/brain-released-form-test/"),
            of("/brain-released-form-test")
        );
    }

    /// An item stored before the data folder is made is found once it is there. A Mac's temporary
    /// folder is under a link and Windows spells a resolved path its own way, so both tell.
    #[test]
    fn an_account_is_the_same_before_and_after_its_folder_is_made() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let before = account(Service::Team, &dirs, "seed");
        crate::fs::create_dir_private(&dirs.data).unwrap();
        assert_eq!(account(Service::Team, &dirs, "seed"), before);
    }

    /// A `..` past a folder not made yet, and a folder named from the one brain was started in.
    #[test]
    fn an_account_does_not_go_by_how_a_folder_not_made_yet_is_named() {
        let home = tempfile::tempdir().unwrap();
        let of = |data: std::path::PathBuf| {
            let mut dirs = Dirs::from_home(home.path());
            dirs.data = data;
            account(Service::Team, &dirs, "seed")
        };
        let plain = of(home.path().join("data"));
        assert_eq!(of(home.path().join("missing/../data")), plain);
        let here = std::env::current_dir().unwrap();
        assert_eq!(of("brain-not-made".into()), of(here.join("brain-not-made")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn one_folder_has_one_account_however_it_is_spelled() {
        use std::path::{Path, PathBuf};

        let of = |data: &str| {
            let mut dirs = Dirs::from_home(Path::new("/"));
            dirs.data = PathBuf::from(data);
            account(Service::Team, &dirs, "seed")
        };
        let plain = of("/private/tmp");
        for spelled in ["/tmp", "/private//tmp", "/private/./tmp", "/private/tmp/"] {
            assert_eq!(of(spelled), plain, "{spelled}");
        }
        assert_ne!(of("/private/var"), plain);
    }
}
