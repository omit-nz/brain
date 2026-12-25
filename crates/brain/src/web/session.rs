//! Sessions. A launch code is made only for the control endpoint, spent once within a minute for
//! a session, and a session lives in this process alone: it ends when the daemon stops, after 8
//! hours unused, or as the oldest past 8. Codes, tokens and proofs are 32 bytes from the system's
//! generator, and every secret is compared in constant time.
//!
//! A code's minute is held twice. The clock this module is given covers a computer that slept;
//! a timer of real time, started with each code, covers a clock set back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brain_platform::clock::Clock;
use jiff::{SignedDuration, Timestamp};

/// How long a launch code is good for, once.
const CODE_LIFE: SignedDuration = SignedDuration::from_secs(60);
/// How long a spent code is still said to be spent: longer than a launcher waits to ask.
const SPENT_KEPT: SignedDuration = SignedDuration::from_mins(5);
/// How long a session lives unused.
const SESSION_IDLE: SignedDuration = SignedDuration::from_hours(8);
/// The most live sessions; the oldest ends to make room.
const SESSIONS: usize = 8;
/// The real time after which a code is ended, whatever the clock says.
const CODE_WAIT: Duration = Duration::from_secs(61);
/// The most codes held at once, spent ones counted; past it the oldest goes with its file.
const CODES: usize = 16;

/// `bytes` from the system's generator, as lowercase hex.
pub fn random_hex(bytes: usize) -> String {
    let mut raw = vec![0u8; bytes];
    // No session at all is better than a guessable one.
    getrandom::fill(&mut raw).expect("the system's random generator failed");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `a` and `b` are the same, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let differ = a
        .iter()
        .zip(b)
        .fold(u8::from(a.len() != b.len()), |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(differ) == 0
}

struct Code {
    /// Taken when the code is spent, so a spent code has nothing to be compared with.
    secret: Option<String>,
    id: String,
    made: Timestamp,
    /// The launch file that holds it, removed once it is spent or out of date.
    file: Option<PathBuf>,
}

struct Session {
    token: String,
    proof: String,
    used: Timestamp,
}

#[derive(Default)]
struct Held {
    codes: Vec<Code>,
    /// Oldest first.
    sessions: Vec<Session>,
    /// Launch files still to remove: each stays here until it is gone.
    files: Vec<PathBuf>,
}

impl Held {
    /// Removes the launch file `file`, or keeps it to try again.
    fn remove(&mut self, file: PathBuf) {
        self.files.push(file);
        self.retry();
    }

    fn retry(&mut self) {
        self.files
            .retain(|file| brain_platform::fs::remove(file).is_err());
    }
}

/// The launch codes and sessions of one daemon.
pub struct Store {
    clock: Arc<dyn Clock>,
    /// The real time each code is ended after.
    wait: Duration,
    held: Mutex<Held>,
    made: AtomicUsize,
}

impl Store {
    pub fn new(clock: Arc<dyn Clock>) -> Store {
        Store::with_wait(clock, CODE_WAIT)
    }

    /// A store whose codes are ended after `wait` of real time.
    pub fn with_wait(clock: Arc<dyn Clock>, wait: Duration) -> Store {
        Store {
            clock,
            wait,
            held: Mutex::new(Held::default()),
            made: AtomicUsize::new(0),
        }
    }

    /// What is held, with every code out of date and session unused too long gone first, and
    /// every launch file still to remove tried again.
    fn held(&self) -> MutexGuard<'_, Held> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.clock.now();
        let (live, old): (Vec<Code>, Vec<Code>) = std::mem::take(&mut held.codes)
            .into_iter()
            .partition(|code| {
                let life = if code.secret.is_some() {
                    CODE_LIFE
                } else {
                    SPENT_KEPT
                };
                now.duration_since(code.made) < life
            });
        held.codes = live;
        for file in old.into_iter().filter_map(|code| code.file) {
            held.files.push(file);
        }
        held.retry();
        for session in &mut held.sessions {
            // A clock set back counts from the earlier time, so no session gains the difference.
            session.used = session.used.min(now);
        }
        held.sessions
            .retain(|s| now.duration_since(s.used) < SESSION_IDLE);
        held
    }

    /// A fresh launch code and its id. The id names it to `spent` and gives nothing of it. A timer
    /// ends the code once the store's wait has passed, if it is still unspent.
    pub fn code(self: &Arc<Self>) -> (String, String) {
        let code = random_hex(32);
        let id = random_hex(16);
        let made = self.clock.now();
        let mut held = self.held();
        // A dropped code gives no session; its timer then finds nothing to end.
        if held.codes.len() >= CODES
            && let Some(file) = held.codes.remove(0).file
        {
            held.remove(file);
        }
        held.codes.push(Code {
            secret: Some(code.clone()),
            id: id.clone(),
            made,
            file: None,
        });
        drop(held);
        self.made.fetch_add(1, Ordering::SeqCst);
        let (store, ending) = (Arc::clone(self), id.clone());
        let _ = std::thread::Builder::new()
            .name("launch code".into())
            .spawn(move || {
                std::thread::sleep(store.wait);
                store.end(&ending);
            });
        (code, id)
    }

    /// Ends the code named `id` and removes its file, if it is unspent, whatever the clock says.
    pub(super) fn end(&self, id: &str) {
        let mut held = self.held();
        let Some(at) = held
            .codes
            .iter()
            .position(|c| c.id == id && c.secret.is_some())
        else {
            return;
        };
        if let Some(file) = held.codes.remove(at).file {
            held.remove(file);
        }
    }

    /// The launch file that holds the code named `id`, removed with it.
    pub fn keep_file(&self, id: &str, file: PathBuf) {
        let mut held = self.held();
        match held
            .codes
            .iter_mut()
            .find(|c| c.id == id && c.secret.is_some())
        {
            Some(code) => code.file = Some(file),
            None => held.remove(file),
        }
    }

    /// Whether the code named `id` was spent. One that ran out unspent is not.
    pub fn spent(&self, id: &str) -> bool {
        self.held()
            .codes
            .iter()
            .any(|c| c.id == id && c.secret.is_none())
    }

    /// Spends `code` for a new session, its token and its proof, or gives nothing for a code that
    /// is unknown, spent or out of date. Found and spent under one lock, so of two requests with
    /// one code, one gets a session.
    pub fn session(&self, code: &str) -> Option<(String, String)> {
        let mut held = self.held();
        let found = held.codes.iter_mut().fold(None, |found, c| {
            if c.secret.as_deref().is_some_and(|secret| same(secret, code)) {
                Some(c)
            } else {
                found
            }
        })?;
        found.secret = None;
        if let Some(file) = found.file.take() {
            held.remove(file);
        }
        let session = Session {
            token: random_hex(32),
            proof: random_hex(32),
            used: self.clock.now(),
        };
        let given = (session.token.clone(), session.proof.clone());
        if held.sessions.len() >= SESSIONS {
            held.sessions.remove(0);
        }
        held.sessions.push(session);
        Some(given)
    }

    /// The proof of the live session whose token this is, marked as used now.
    pub fn check(&self, token: &str) -> Option<String> {
        let now = self.clock.now();
        let mut held = self.held();
        let session = held.sessions.iter_mut().fold(None, |found, s| {
            if same(&s.token, token) {
                Some(s)
            } else {
                found
            }
        })?;
        session.used = now;
        Some(session.proof.clone())
    }

    /// How many codes were ever made.
    pub fn codes_made(&self) -> usize {
        self.made.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::same;

    #[test]
    fn secrets_are_compared_whole() {
        assert!(same("abc", "abc"));
        for other in ["abd", "ab", "abcd", "", "xbc"] {
            assert!(!same("abc", other), "{other}");
        }
    }
}
