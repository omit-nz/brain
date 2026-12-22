//! Sessions. A launch code is made only for the control endpoint, spent once within a minute for
//! a session, and a session lives in this process alone: it ends when the daemon stops, after 8
//! hours unused, or as the oldest past 8. Codes, tokens and proofs are 32 bytes from the system's
//! generator, and every secret is compared in constant time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use brain_platform::clock::Clock;
use jiff::{SignedDuration, Timestamp};

/// How long a launch code is good for, once.
pub const CODE_LIFE: SignedDuration = SignedDuration::from_secs(60);
/// How long a session lives unused.
pub const SESSION_IDLE: SignedDuration = SignedDuration::from_hours(8);
/// The most live sessions; the oldest ends to make room.
pub const SESSIONS: usize = 8;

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
    secret: String,
    id: String,
    made: Timestamp,
    /// The launch file that holds it, removed once it is spent or out of date.
    file: Option<PathBuf>,
    spent: bool,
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
}

/// The launch codes and sessions of one daemon.
pub struct Store {
    clock: Arc<dyn Clock>,
    held: Mutex<Held>,
    made: AtomicUsize,
}

impl Store {
    pub fn new(clock: Arc<dyn Clock>) -> Store {
        Store {
            clock,
            held: Mutex::new(Held::default()),
            made: AtomicUsize::new(0),
        }
    }

    /// What is held, with every code out of date and session unused too long gone first.
    fn held(&self) -> MutexGuard<'_, Held> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.clock.now();
        held.codes.retain(|code| {
            let live = now.duration_since(code.made) < CODE_LIFE;
            if !live && let Some(file) = &code.file {
                let _ = brain_platform::fs::remove(file);
            }
            live
        });
        held.sessions
            .retain(|s| now.duration_since(s.used) < SESSION_IDLE);
        held
    }

    /// Takes away what is out of date, launch files included.
    pub fn sweep(&self) {
        drop(self.held());
    }

    /// A fresh launch code and its id. The id names it to `spent` and gives nothing of it.
    pub fn code(&self) -> (String, String) {
        let code = random_hex(32);
        let id = random_hex(16);
        let made = self.clock.now();
        self.held().codes.push(Code {
            secret: code.clone(),
            id: id.clone(),
            made,
            file: None,
            spent: false,
        });
        self.made.fetch_add(1, Ordering::SeqCst);
        (code, id)
    }

    /// The launch file that holds the code named `id`, removed with it.
    pub fn keep_file(&self, id: &str, file: PathBuf) {
        let mut held = self.held();
        match held.codes.iter_mut().find(|c| c.id == id && !c.spent) {
            Some(code) => code.file = Some(file),
            None => drop(brain_platform::fs::remove(&file)),
        }
    }

    /// Whether the code named `id` was spent. One out of date is not.
    pub fn spent(&self, id: &str) -> bool {
        self.held().codes.iter().any(|c| c.id == id && c.spent)
    }

    /// Spends `code` for a new session, its token and its proof, or gives nothing for a code that
    /// is unknown, spent or out of date. Found and spent under one lock, so of two requests with
    /// one code, one gets a session.
    pub fn session(&self, code: &str) -> Option<(String, String)> {
        let mut held = self.held();
        let found = held
            .codes
            .iter_mut()
            .filter(|c| !c.spent)
            .fold(None, |found, c| {
                if same(&c.secret, code) {
                    Some(c)
                } else {
                    found
                }
            })?;
        found.spent = true;
        found.secret.clear();
        if let Some(file) = found.file.take() {
            let _ = brain_platform::fs::remove(&file);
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
