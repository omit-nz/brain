//! The secret store: its frozen names and signatures, and what it keeps and gives back.

use std::io;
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

/// Names the one test a copy of this program is to run.
const ALONE: &str = "BRAIN_TEST_SECRET_ALONE";

/// Whether this process is the one to run `test`, started with the switch as given. Otherwise it
/// starts that process and holds it to passing: the switch is read from the environment, which the
/// threads of one test program share, so no test changes its own.
fn in_a_process_of_its_own(test: &str, switch: Option<&str>) -> bool {
    if std::env::var_os(ALONE).is_some_and(|v| v == test) {
        return true;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", &format!("secret::{test}"), "--nocapture"])
        .env(ALONE, test)
        .env_remove("BRAIN_TEST_SECRETS");
    if let Some(value) = switch {
        command.env("BRAIN_TEST_SECRETS", value);
    }
    let ran = command.output().unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    false
}

#[cfg(debug_assertions)]
#[test]
fn a_secret_comes_back_and_is_forgotten() {
    if !in_a_process_of_its_own("a_secret_comes_back_and_is_forgotten", Some("1")) {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());

    assert!(secret::load(&dirs, "seed").unwrap().is_none());
    secret::store(&dirs, "seed", b"first").unwrap();
    secret::store(&dirs, "seed", &[0, 159, 255]).unwrap();
    secret::store(&dirs, "ticket", b"other").unwrap();
    assert_eq!(
        *secret::load(&dirs, "seed").unwrap().unwrap(),
        [0, 159, 255]
    );

    secret::forget(&dirs, "seed").unwrap();
    assert!(secret::load(&dirs, "seed").unwrap().is_none());
    assert_eq!(*secret::load(&dirs, "ticket").unwrap().unwrap(), b"other");
    secret::forget(&dirs, "seed").unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn two_data_folders_never_share_a_secret() {
    if !in_a_process_of_its_own("two_data_folders_never_share_a_secret", Some("1")) {
        return;
    }
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (one, two) = (Dirs::from_home(one.path()), Dirs::from_home(two.path()));

    secret::store(&one, "seed", b"one").unwrap();
    // A system store is one for every folder, so give the second folder all the first one holds:
    // only the name of the item can keep them apart.
    let kept = |dirs: &Dirs| dirs.data.join("test-secrets");
    std::fs::create_dir_all(kept(&two)).unwrap();
    for item in std::fs::read_dir(kept(&one)).unwrap() {
        let item = item.unwrap();
        std::fs::copy(item.path(), kept(&two).join(item.file_name())).unwrap();
    }
    assert!(secret::load(&two, "seed").unwrap().is_none());
    secret::store(&two, "seed", b"two").unwrap();
    secret::forget(&two, "seed").unwrap();
    assert_eq!(*secret::load(&one, "seed").unwrap().unwrap(), b"one");
}

/// Equal only when the machine's id was read: a machine whose id cannot be read never matches.
#[test]
fn the_machine_hash_holds_on_one_machine() {
    assert_eq!(secret::machine_hash(), secret::machine_hash());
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
    let read = secret::load(&dirs, "screen").unwrap().unwrap();
    println!("read {}", String::from_utf8_lossy(&read));
}

/// The real store, on Windows and Linux: what keeps an item from other people does not keep it
/// from another program of the same person.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_same_user_program_reads_the_key_on_windows_and_linux() {
    if !in_a_process_of_its_own(
        "a_same_user_program_reads_the_key_on_windows_and_linux",
        None,
    ) {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(home.path());
    let other = home
        .path()
        .join(format!("other{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(std::env::current_exe().unwrap(), &other).unwrap();

    secret::store(&dirs, "screen", b"made-up key").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = secret::load(&Dirs::from_home(elsewhere.path()), "screen").unwrap();
    let read = Command::new(&other)
        .args([
            "--exact",
            "secret::reads_for_another_program",
            "--nocapture",
        ])
        .env(READER_OF, home.path())
        .output()
        .unwrap();
    secret::forget(&dirs, "screen").unwrap();

    assert!(
        elsewhere.is_none(),
        "another data folder reads another item"
    );
    let said = String::from_utf8_lossy(&read.stdout);
    assert!(said.contains("read made-up key"), "{said}");
    assert!(secret::load(&dirs, "screen").unwrap().is_none());
    assert!(!dirs.data.exists(), "the real store writes no file");
}
