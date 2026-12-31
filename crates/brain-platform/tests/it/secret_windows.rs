//! What is Windows's own. The Credential Manager's calls are in `secret` and in the store's tests.

use std::collections::BTreeSet;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use brain_platform::dirs::Dirs;
use brain_platform::secret::{self, Service};
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use zeroize::Zeroizing;

#[test]
fn the_machine_hash_is_this_machines_and_holds_still() {
    let hash = secret::machine_hash();
    assert_eq!(hash, secret::machine_hash());
    let out = Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography"])
        .args(["/v", "MachineGuid", "/reg:64"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let guid = text.split_whitespace().last().unwrap();
    assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(guid)));
}

/// The scratch home a process of the loop is given.
const LOOP_HOME: &str = "BRAIN_TEST_STORE_LOOP_HOME";
/// The file in its home where a process of the loop writes the checks that did not hold.
const FOUND: &str = "found";
/// How many rounds a process of the loop does.
const LOOP_ROUNDS: &str = "BRAIN_TEST_STORE_LOOP_ROUNDS";
/// How long the processes of the loop have, together. Under the time nextest gives a test, so the
/// items are cleaned up here.
const LOOP_LIMIT: Duration = Duration::from_secs(60);

// What the loop checks, as a failed one says it.
const IN_TIME: &str = "each process ended in time";
const ENDED_WELL: &str = "each process ended without a failure";
const WROTE: &str = "each process wrote what it found";
const STORED: &str = "a load after a store gave what was stored";
const FORGOTTEN: &str = "a load after a forget found nothing";
const ANSWERED: &str = "each call was answered";
const LAST: &str = "the last read found nothing";
const LAST_ANSWERED: &str = "the last read was answered";

/// Each round has an item of its own, so the test reads every one again once the loop is over.
fn item(round: usize) -> String {
    format!("loop-{round}")
}

/// One process of the loop. However the test ends, the process is over and its items are cleaned
/// up.
struct Looper {
    home: tempfile::TempDir,
    dirs: Dirs,
    child: Child,
    /// The rounds whose items the test has not read again.
    unread: std::ops::Range<usize>,
}

impl Looper {
    fn start(rounds: usize) -> Looper {
        let home = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["secret_windows::store_loop_process", "--exact", "--ignored"])
            .env_remove("BRAIN_TEST_SECRETS")
            .env(LOOP_HOME, home.path())
            .env(LOOP_ROUNDS, rounds.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let dirs = Dirs::from_home(home.path());
        Looper {
            home,
            dirs,
            child,
            unread: 0..rounds,
        }
    }

    /// The checks of this process that did not hold. One that still runs at `deadline` is ended
    /// there.
    fn end_by(&mut self, deadline: Instant) -> BTreeSet<String> {
        let left = deadline.saturating_duration_since(Instant::now());
        // SAFETY: the process's handle is open for as long as `child` is.
        unsafe { WaitForSingleObject(self.child.as_raw_handle(), left.as_millis() as u32) };
        let in_time = self.child.try_wait().unwrap().is_some();
        if !in_time {
            let _ = self.child.kill();
        }
        let ended_well = self.child.wait().unwrap().success();
        // A process that ran nothing ends well too, and writes nothing.
        let found = std::fs::read_to_string(self.home.path().join(FOUND));
        let checks = [
            (in_time, IN_TIME),
            (ended_well, ENDED_WELL),
            (found.is_ok(), WROTE),
        ];
        let mut failed: BTreeSet<String> = checks
            .into_iter()
            .filter(|(held, _)| !held)
            .map(|(_, check)| check.to_string())
            .collect();
        failed.extend(found.unwrap_or_default().lines().map(String::from));
        failed
    }
}

impl Drop for Looper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for round in self.unread.clone() {
            let _ = secret::forget_in(Service::Sync, &self.dirs, &item(round));
        }
    }
}

/// Reads an item again once the loop is over: the check that did not hold, if one did not. An item
/// that is there, or whose read is refused, is forgotten.
fn read_again(
    load: impl FnOnce() -> io::Result<Option<Zeroizing<Vec<u8>>>>,
    forget: impl FnOnce() -> io::Result<()>,
) -> Option<&'static str> {
    let failed = match load() {
        Ok(None) => return None,
        Ok(Some(_)) => LAST,
        Err(_) => LAST_ANSWERED,
    };
    let _ = forget();
    Some(failed)
}

#[test]
fn an_item_whose_last_read_is_refused_is_still_forgotten() {
    let mut forgotten = false;
    let failed = read_again(
        || Err(io::Error::other("made up")),
        || {
            forgotten = true;
            Ok(())
        },
    );
    assert_eq!(failed, Some(LAST_ANSWERED));
    assert!(forgotten);
}

/// Store, load, forget and load again, over and over in processes side by side, on the real store.
#[test]
fn a_short_store_loop_checks_out() {
    const PROCESSES: usize = 4;
    const ROUNDS: usize = 40;
    let deadline = Instant::now() + LOOP_LIMIT;
    let mut loopers: Vec<Looper> = (0..PROCESSES).map(|_| Looper::start(ROUNDS)).collect();
    let mut failed = BTreeSet::new();
    // Every process ends before the first item is read again.
    for looper in &mut loopers {
        failed.extend(looper.end_by(deadline));
    }
    for looper in &mut loopers {
        for round in looper.unread.by_ref() {
            let item = item(round);
            let check = read_again(
                || secret::load_in(Service::Sync, &looper.dirs, &item),
                || secret::forget_in(Service::Sync, &looper.dirs, &item),
            );
            failed.extend(check.map(String::from));
        }
    }
    assert!(failed.is_empty(), "these did not hold: {failed:?}");
}

/// One process of the loop. It writes to its home the checks that did not hold.
#[test]
#[ignore = "run by a_short_store_loop_checks_out"]
fn store_loop_process() {
    let home = std::env::var_os(LOOP_HOME).expect("the loop gives the home");
    let home = Path::new(&home);
    let rounds: usize = std::env::var(LOOP_ROUNDS)
        .ok()
        .and_then(|n| n.parse().ok())
        .expect("the loop gives the rounds");
    let dirs = Dirs::from_home(home);
    let mut failed = BTreeSet::new();
    for round in 0..rounds {
        let item = item(round);
        let value = format!("made up {round}");
        let store = || secret::store_in(Service::Sync, &dirs, &item, value.as_bytes());
        let forget = || secret::forget_in(Service::Sync, &dirs, &item);
        let load = || secret::load_in(Service::Sync, &dirs, &item);
        match store().and_then(|()| load()) {
            Ok(Some(held)) if held.as_slice() == value.as_bytes() => {}
            Ok(_) => _ = failed.insert(STORED),
            Err(_) => _ = failed.insert(ANSWERED),
        }
        match forget().and_then(|()| load()) {
            Ok(None) => {}
            Ok(Some(_)) => _ = failed.insert(FORGOTTEN),
            Err(_) => _ = failed.insert(ANSWERED),
        }
    }
    let lines: Vec<&str> = failed.into_iter().collect();
    std::fs::write(home.join(FOUND), lines.join("\n")).unwrap();
}
