//! The secret store behind its four calls. Where a test may not use this system's store (a test
//! binary on a Mac, a Linux machine with no Secret Service), a debug build's files stand in for it,
//! in a process of its own so the variable that asks for them is no other test's.

use std::io;
use std::path::Path;
use std::process::Command;

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, SERVICE};
use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

#[test]
fn the_secret_store_keeps_its_four_signatures() {
    let _: fn(&Dirs, &str, &[u8]) -> io::Result<()> = secret::store;
    let _: fn(&Dirs, &str) -> Loaded = secret::load;
    let _: fn(&Dirs, &str) -> io::Result<()> = secret::forget;
    let _: fn() -> [u8; 32] = secret::machine_hash;
}

#[test]
fn every_secret_lives_under_one_service() {
    assert_eq!(SERVICE, "nz.omit.brain.sync");
}

/// A scratch data folder whose items are forgotten on the way out, a failed test's included: on
/// Windows and Linux they are in the store of whoever runs it.
struct Scratch {
    _home: tempfile::TempDir,
    dirs: Dirs,
}

impl Scratch {
    fn new() -> Scratch {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        Scratch { _home: home, dirs }
    }

    fn load(&self) -> Option<Vec<u8>> {
        secret::load(&self.dirs, "seed")
            .unwrap()
            .map(|held| held.to_vec())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = secret::forget(&self.dirs, "seed");
    }
}

/// Every byte value, so a store that keeps only text fails the round trip.
fn seed() -> Vec<u8> {
    (0..=255).collect()
}

pub fn round_trip() {
    let at = Scratch::new();
    assert_eq!(at.load(), None);
    secret::forget(&at.dirs, "seed").expect("forgetting what was never stored");
    secret::store(&at.dirs, "seed", b"an older one").unwrap();
    secret::store(&at.dirs, "seed", &seed()).unwrap();
    assert_eq!(at.load(), Some(seed()));
    secret::forget(&at.dirs, "seed").unwrap();
    assert_eq!(at.load(), None);
}

pub fn two_folders() {
    let (a, b) = (Scratch::new(), Scratch::new());
    secret::store(&a.dirs, "seed", b"the first folder's").unwrap();
    assert_eq!(b.load(), None);
    secret::store(&b.dirs, "seed", b"the second folder's").unwrap();
    assert_eq!(a.load().as_deref(), Some(&b"the first folder's"[..]));
    secret::forget(&a.dirs, "seed").unwrap();
    assert_eq!(a.load(), None);
    assert_eq!(b.load().as_deref(), Some(&b"the second folder's"[..]));
}

/// Runs the ignored test `child` in a process of its own, with `BRAIN_TEST_SECRETS` as `asked`,
/// and no session bus for a Secret Service to be on.
fn alone(child: &str, asked: Option<&str>) {
    let mut run = Command::new(std::env::current_exe().unwrap());
    run.args([&format!("secret::{child}"), "--exact", "--ignored"])
        .env_remove("BRAIN_TEST_SECRETS")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
    if let Some(asked) = asked {
        run.env("BRAIN_TEST_SECRETS", asked);
    }
    let out = run.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_secret_comes_back_and_is_forgotten() {
    alone("round_trip_in_files", Some("1"));
    // Windows always has a store a test may use; Linux's is in `secret_linux`.
    #[cfg(windows)]
    round_trip();
}

#[test]
#[ignore = "run by a_secret_comes_back_and_is_forgotten"]
fn round_trip_in_files() {
    round_trip();
}

#[test]
fn two_data_folders_never_share_a_secret() {
    alone("two_folders_in_files", Some("1"));
    #[cfg(windows)]
    two_folders();
}

#[test]
#[ignore = "run by two_data_folders_never_share_a_secret"]
fn two_folders_in_files() {
    two_folders();
}

/// Set for the copy of this test program that reads the other's item.
#[cfg(any(target_os = "linux", windows))]
const READER_OF: &str = "BRAIN_TEST_SECRET_READER_OF";

/// Run by the test below, in another program of the same user.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn reads_for_another_program() {
    let Some(home) = std::env::var_os(READER_OF) else {
        return;
    };
    let dirs = Dirs::from_home(home.as_ref());
    let read = secret::load(&dirs, "seed").unwrap().unwrap();
    println!("read {}", String::from_utf8_lossy(&read));
}

/// The real store, on Windows and Linux: what keeps an item from other people does not keep it
/// from another program of the same person, as `docs/limits.md` says.
#[cfg(any(target_os = "linux", windows))]
#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "uses the default keyring: CI's Linux job runs it in a throwaway one"
)]
fn a_same_user_program_reads_the_key_on_windows_and_linux() {
    #[cfg(target_os = "linux")]
    crate::secret_linux::assert_throwaway();
    let at = Scratch::new();
    let other = at
        .dirs
        .data
        .with_file_name(format!("other{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(std::env::current_exe().unwrap(), &other).unwrap();
    secret::store(&at.dirs, "seed", b"made-up key").unwrap();

    let read = Command::new(&other)
        .args([
            "--exact",
            "secret::reads_for_another_program",
            "--nocapture",
        ])
        .env_remove("BRAIN_TEST_SECRETS")
        .env(READER_OF, at.dirs.data.parent().unwrap())
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&read.stdout);
    assert!(said.contains("read made-up key"), "{said}");
}

/// A release build does with the variable set what a debug build does without it: only `1` asks a
/// debug build for files.
#[test]
fn a_release_build_with_no_secret_store_refuses() {
    let unasked: &[Option<&str>] = if cfg!(debug_assertions) {
        &[None, Some(""), Some("0")]
    } else {
        &[Some("1")]
    };
    for asked in unasked {
        alone("with_no_store", *asked);
    }
}

/// No store: a test binary has no Keychain entitlement, `alone` leaves no session bus for a
/// Secret Service, and on Windows the thread is given a logon session that holds no credentials.
#[test]
#[ignore = "run by a_release_build_with_no_secret_store_refuses"]
fn with_no_store() {
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    std::fs::create_dir_all(&dirs.data).unwrap();
    #[cfg(windows)]
    let anonymous = Anonymous::new();
    let answers = [
        secret::store(&dirs, "seed", b"not kept"),
        secret::load(&dirs, "seed").map(drop),
        secret::forget(&dirs, "seed"),
    ];
    #[cfg(windows)]
    drop(anonymous);
    for (call, answer) in ["store", "load", "forget"].into_iter().zip(answers) {
        assert!(answer.is_err(), "{call} was answered with no store");
    }
    assert_eq!(files_under(home.path()), 0, "a secret went to a file");
}

fn files_under(folder: &Path) -> usize {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| if p.is_dir() { files_under(&p) } else { 1 })
        .sum()
}

/// This thread as the anonymous user, which has no credential set, as a network logon has none.
#[cfg(windows)]
struct Anonymous;

#[cfg(windows)]
impl Anonymous {
    fn new() -> Anonymous {
        use windows_sys::Win32::Security::ImpersonateAnonymousToken;
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        // SAFETY: the pseudo handle of this thread needs no closing.
        let done = unsafe { ImpersonateAnonymousToken(GetCurrentThread()) };
        assert_ne!(done, 0, "{}", io::Error::last_os_error());
        Anonymous
    }
}

#[cfg(windows)]
impl Drop for Anonymous {
    fn drop(&mut self) {
        // SAFETY: it takes nothing and ends what `new` began on this thread.
        unsafe { windows_sys::Win32::Security::RevertToSelf() };
    }
}
