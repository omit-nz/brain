//! What the sign-in gives out, held in the serving process alone: the registered apps, the pairing
//! code on the person's screen, authorization codes and how often each step was asked.

use std::collections::HashMap;
use std::io::Write as _;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// How long a pairing code works, and an authorization code after it.
const PAIRING_LIFE: Duration = Duration::from_secs(10 * 60);

pub(super) const CODE_LIFE: Duration = Duration::from_secs(60);

/// Wrong pairing codes before the code is replaced with a new one on the person's screen.
const WRONG_CODES: u8 = 5;

/// The most apps registered in a run; more is refused, so registering cannot fill memory.
const CLIENTS: usize = 32;

const MINUTE: Duration = Duration::from_secs(60);

fn random_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system's random source");
    bytes
}

pub(super) fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes())
}

/// What a token or code is kept as, so a copy of memory holds none that works.
pub(super) fn digest(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Letters and digits that cannot be read as one another.
const CODE_LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTVWXYZ23456789";

fn new_pairing_code() -> String {
    let mut code = String::new();
    while code.len() < 8 {
        for b in random_bytes() {
            // Below the largest multiple of the alphabet, so every letter is as likely.
            if (b as usize) < 256 - 256 % CODE_LETTERS.len() && code.len() < 8 {
                code.push(CODE_LETTERS[b as usize % CODE_LETTERS.len()] as char);
            }
        }
    }
    code
}

pub(super) fn show_code(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..])
}

/// What a person typed, as a code compares: case, spaces and the dash dropped.
fn typed_code(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Equal without saying, by its time, how much of it was.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub(super) struct Client {
    pub(super) name: String,
    pub(super) redirects: Vec<String>,
}

pub(super) struct Pairing {
    pub(super) code: String,
    until: Instant,
    wrong: u8,
}

/// An authorization code given out, kept by its digest until it is used or runs out.
pub(super) struct Code {
    pub(super) until: Instant,
}

/// Counts in fixed windows, per key.
#[derive(Default)]
pub(super) struct Limits(HashMap<String, (Instant, u32)>);

impl Limits {
    /// `Err` with the wait when `key` has had `most` in the window.
    pub(super) fn take(&mut self, key: &str, most: u32, now: Instant) -> Result<(), Duration> {
        if self.0.len() > 1_000 {
            self.0
                .retain(|_, (start, _)| now.duration_since(*start) < MINUTE);
        }
        let (start, used) = self.0.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(*start) >= MINUTE {
            *start = now;
            *used = 0;
        }
        if *used >= most {
            return Err(MINUTE.saturating_sub(now.duration_since(*start)));
        }
        *used += 1;
        Ok(())
    }
}

/// Every sign-in this process gave out.
pub(super) struct Auth {
    pub(super) clients: HashMap<String, Client>,
    pub(super) pairing: Pairing,
    pub(super) codes: HashMap<String, Code>,
    pub(super) limits: Limits,
}

impl Auth {
    pub(super) fn new(now: Instant) -> Auth {
        Auth {
            clients: HashMap::new(),
            pairing: Pairing {
                code: new_pairing_code(),
                until: now + PAIRING_LIFE,
                wrong: 0,
            },
            codes: HashMap::new(),
            limits: Limits::default(),
        }
    }

    /// A fresh pairing code, said on the person's screen, never anywhere else.
    fn next_code(&mut self, now: Instant) {
        self.pairing = Pairing {
            code: new_pairing_code(),
            until: now + PAIRING_LIFE,
            wrong: 0,
        };
        println!(
            "Pairing code for the next app: {}",
            show_code(&self.pairing.code)
        );
        let _ = std::io::stdout().flush();
    }

    /// Checks a typed pairing code. The right one is used up, and one past its life or too many
    /// wrong ones replace it.
    pub(super) fn pair(&mut self, typed: &str, now: Instant) -> bool {
        if now >= self.pairing.until {
            println!("The pairing code ran out.");
            self.next_code(now);
            return false;
        }
        if same(&typed_code(typed), &self.pairing.code) {
            self.next_code(now);
            return true;
        }
        self.pairing.wrong += 1;
        if self.pairing.wrong >= WRONG_CODES {
            println!("Too many wrong pairing codes; that one no longer works.");
            self.next_code(now);
        }
        false
    }

    /// Registers `client` under a new id, unless `CLIENTS` are already registered.
    pub(super) fn register(&mut self, client: Client) -> Option<String> {
        if self.clients.len() >= CLIENTS {
            return None;
        }
        let id = new_token();
        self.clients.insert(id.clone(), client);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::CLAUDE_CALLBACK;

    #[test]
    fn a_33rd_app_is_refused() {
        let mut auth = Auth::new(Instant::now());
        let app = || Client {
            name: "app".into(),
            redirects: vec![CLAUDE_CALLBACK.into()],
        };
        for _ in 0..CLIENTS {
            assert!(auth.register(app()).is_some());
        }
        assert!(auth.register(app()).is_none());
    }

    #[test]
    fn a_pairing_code_is_read_as_a_person_types_it() {
        let code = new_pairing_code();
        assert_eq!(code.len(), 8);
        assert!(code.bytes().all(|b| CODE_LETTERS.contains(&b)));
        let typed = format!(" {} ", show_code(&code).to_lowercase());
        assert_eq!(typed_code(&typed), code);
    }

    #[test]
    fn a_window_refuses_past_its_count_and_says_how_long_to_wait() {
        let mut limits = Limits::default();
        let now = Instant::now();
        for _ in 0..3 {
            assert!(limits.take("k", 3, now).is_ok());
        }
        let wait = limits
            .take("k", 3, now + Duration::from_secs(20))
            .unwrap_err();
        assert_eq!(wait, Duration::from_secs(40));
        assert!(limits.take("other", 3, now).is_ok());
        assert!(limits.take("k", 3, now + MINUTE).is_ok());
    }

    #[test]
    fn a_pairing_code_works_once_and_not_past_ten_minutes_or_five_wrong_tries() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let first = auth.pairing.code.clone();
        for _ in 0..WRONG_CODES - 1 {
            assert!(!auth.pair("AAAA-AAAA", start));
        }
        assert_eq!(auth.pairing.code, first);
        assert!(!auth.pair("AAAA-AAAA", start));
        assert_ne!(auth.pairing.code, first, "five wrong tries replace it");
        let now = auth.pairing.code.clone();
        assert!(auth.pair(&now, start));
        assert!(!auth.pair(&now, start), "a code pairs once");
        let late = auth.pairing.code.clone();
        assert!(!auth.pair(&late, start + PAIRING_LIFE));
        assert_ne!(auth.pairing.code, late, "a code past its life is replaced");
        let fresh = auth.pairing.code.clone();
        assert!(auth.pair(&fresh, start + PAIRING_LIFE));
    }
}
