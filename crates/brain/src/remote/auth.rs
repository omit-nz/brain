//! What the sign-in gives out, held in the serving process alone: the registered apps, the pairing
//! code on the person's screen, authorization codes and how often each step was asked.

use std::collections::HashMap;
use std::io::Write as _;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::signin::Asked;

/// How long a pairing code works, and an authorization code after it.
const PAIRING_LIFE: Duration = Duration::from_secs(10 * 60);
const CODE_LIFE: Duration = Duration::from_secs(60);

const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);

/// Refresh tokens kept at once, the oldest dropped past it.
const GRANTS: usize = 64;

/// Wrong pairing codes before the code is replaced with a new one on the person's screen.
const WRONG_CODES: u8 = 5;

/// The most apps registered at once, so registering cannot fill memory.
const CLIENTS: usize = 32;
const MINUTE: Duration = Duration::from_secs(60);

/// `PAIRING_LIFE`, which a test shortens.
fn pairing_life() -> Duration {
    crate::daemon::test_ms("BRAIN_TEST_REMOTE_PAIRING_MS").unwrap_or(PAIRING_LIFE)
}

/// To the person's screen, if there is one left: a closed terminal ends no sign-in.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn random_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system's random source");
    bytes
}

fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes())
}

/// What a token or code is kept as, so a copy of memory holds none that works.
fn digest(token: &str) -> String {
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
    registered: Instant,
    /// Whether it ever got a token, after which no other app takes its place.
    signed_in: bool,
}

pub(super) struct Pairing {
    pub(super) code: String,
    until: Instant,
    wrong: u8,
}

/// PKCE S256 (RFC 7636): the challenge is the base64url SHA-256 of the verifier.
fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
        && same(
            &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            challenge,
        )
}

/// An authorization code given out, kept by its digest until it is used or runs out, with what
/// the request that earns it must repeat.
struct Code {
    client: String,
    redirect: String,
    challenge: String,
    /// The resource the sign-in named, canonical; `None` when it named none.
    resource: Option<String>,
    until: Instant,
}

/// What a token request carries, as the token endpoint reads it.
pub(super) struct Redeem<'a> {
    pub(super) code: &'a str,
    pub(super) client: &'a str,
    pub(super) redirect: &'a str,
    pub(super) verifier: &'a str,
    pub(super) resource: Option<String>,
}

/// An access token's life and the sign-in it came from.
struct Access {
    until: Instant,
    family: String,
}

/// A refresh token's app, the sign-in it came from (its family) and when it was made.
struct Grant {
    client: String,
    family: String,
    made: Instant,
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
    codes: HashMap<String, Code>,
    access: HashMap<String, Access>,
    refresh: HashMap<String, Grant>,
    /// Refresh tokens already traded, by digest, with their family: one shown again is stolen
    /// or replayed, and ends the family.
    used: HashMap<String, (String, Instant)>,
    pub(super) limits: Limits,
}

impl Auth {
    pub(super) fn new(now: Instant) -> Auth {
        Auth {
            clients: HashMap::new(),
            pairing: Pairing {
                code: new_pairing_code(),
                until: now + pairing_life(),
                wrong: 0,
            },
            codes: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::new(),
            used: HashMap::new(),
            limits: Limits::default(),
        }
    }

    /// A fresh pairing code, said on the person's screen, never anywhere else.
    fn next_code(&mut self, now: Instant) {
        self.pairing = Pairing {
            code: new_pairing_code(),
            until: now + pairing_life(),
            wrong: 0,
        };
        say(&format!(
            "Pairing code for the next app: {}",
            show_code(&self.pairing.code)
        ));
    }

    /// Replaces a pairing code past its life, so the one on screen works; whether it did.
    pub(super) fn run_out(&mut self, now: Instant) -> bool {
        let ran_out = now >= self.pairing.until;
        if ran_out {
            say("The pairing code ran out.");
            self.next_code(now);
        }
        ran_out
    }

    /// Checks a typed pairing code. The right one is used up, and one past its life or too many
    /// wrong ones replace it.
    pub(super) fn pair(&mut self, typed: &str, now: Instant) -> bool {
        if self.run_out(now) {
            return false;
        }
        if same(&typed_code(typed), &self.pairing.code) {
            self.next_code(now);
            return true;
        }
        self.pairing.wrong += 1;
        if self.pairing.wrong >= WRONG_CODES {
            say("Too many wrong pairing codes; that one no longer works.");
            self.next_code(now);
        }
        false
    }

    /// A one-time code for the sign-in `asked`, kept with what its trade must repeat.
    pub(super) fn issue(&mut self, asked: &Asked, now: Instant) -> String {
        let code = new_token();
        self.codes.retain(|_, c| c.until > now);
        self.codes.insert(
            digest(&code),
            Code {
                client: asked.client.clone(),
                redirect: asked.redirect.clone(),
                challenge: asked.challenge.clone(),
                resource: asked.resource.clone(),
                until: now + CODE_LIFE,
            },
        );
        code
    }

    /// Tokens for a code, which is used up whatever the answer: only for the same app, redirect
    /// and resource, with the verifier of its challenge, within its life.
    pub(super) fn redeem(&mut self, r: &Redeem<'_>, now: Instant) -> Option<Value> {
        let code = self.codes.remove(&digest(r.code))?;
        let good = code.until > now
            && code.client == r.client
            && code.redirect == r.redirect
            && code.resource == r.resource
            && pkce_matches(r.verifier, &code.challenge);
        if !good {
            return None;
        }
        self.clients.get_mut(r.client)?.signed_in = true;
        Some(self.tokens(r.client, &new_token(), now))
    }

    /// The sign-in a refresh token not yet used came from.
    pub(super) fn family(&self, refresh: &str) -> Option<String> {
        let grant = self.refresh.get(&digest(refresh))?;
        Some(grant.family.clone())
    }

    /// New tokens for `refresh`, which is used up: only for its own app. A token traded before
    /// ends its whole family, every refresh and access token of that sign-in.
    pub(super) fn rotate(&mut self, refresh: &str, client: &str, now: Instant) -> Option<Value> {
        let key = digest(refresh);
        if let Some((family, _)) = self.used.get(&key).cloned() {
            self.refresh.retain(|_, g| g.family != family);
            self.access.retain(|_, a| a.family != family);
            return None;
        }
        if self.refresh.get(&key)?.client != client {
            return None;
        }
        let grant = self.refresh.remove(&key)?;
        if self.used.len() >= 4 * GRANTS
            && let Some(oldest) = (self.used.iter())
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
        {
            self.used.remove(&oldest);
        }
        self.used.insert(key, (grant.family.clone(), now));
        Some(self.tokens(client, &grant.family, now))
    }

    fn tokens(&mut self, client: &str, family: &str, now: Instant) -> Value {
        let access = new_token();
        let refresh = new_token();
        self.access.retain(|_, a| a.until > now);
        self.access.insert(
            digest(&access),
            Access {
                until: now + ACCESS_LIFE,
                family: family.to_string(),
            },
        );
        if self.refresh.len() >= GRANTS
            && let Some(oldest) = (self.refresh.iter())
                .min_by_key(|(_, g)| g.made)
                .map(|(k, _)| k.clone())
        {
            self.refresh.remove(&oldest);
        }
        self.refresh.insert(
            digest(&refresh),
            Grant {
                client: client.to_string(),
                family: family.to_string(),
                made: now,
            },
        );
        json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_LIFE.as_secs(),
            "refresh_token": refresh,
        })
    }

    /// Registers an app under a new id. Past `CLIENTS` it takes the place of the oldest that
    /// never got a token, and is refused when every one has.
    pub(super) fn register(
        &mut self,
        name: String,
        redirects: Vec<String>,
        now: Instant,
    ) -> Option<String> {
        if self.clients.len() >= CLIENTS {
            let oldest = (self.clients.iter())
                .filter(|(_, c)| !c.signed_in)
                .min_by_key(|(_, c)| c.registered)
                .map(|(id, _)| id.clone())?;
            self.clients.remove(&oldest);
            self.codes.retain(|_, c| c.client != oldest);
        }
        let id = new_token();
        let client = Client {
            name,
            redirects,
            registered: now,
            signed_in: false,
        };
        self.clients.insert(id.clone(), client);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::CLAUDE_CALLBACK;

    /// Registering cannot fill memory, nor lock out the person's own app: a waiting one makes
    /// room, and one that signed in does not.
    #[test]
    fn a_33rd_app_takes_the_place_of_the_oldest_that_never_signed_in() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let register = |auth: &mut Auth, n: u64| {
            let redirects = vec![CLAUDE_CALLBACK.to_string()];
            auth.register("app".into(), redirects, start + Duration::from_millis(n))
        };
        let ids: Vec<String> = (0..CLIENTS as u64)
            .map(|n| register(&mut auth, n).unwrap())
            .collect();
        let sign_in = |auth: &mut Auth, id: &str| {
            let code = signed_in(auth, id, start);
            auth.redeem(&redeem(&code, id), start)
        };
        assert!(sign_in(&mut auth, &ids[0]).is_some());
        let waiting = signed_in(&mut auth, &ids[1], start);
        let next = register(&mut auth, 100).unwrap();
        assert_eq!(auth.clients.len(), CLIENTS);
        assert!(auth.clients.contains_key(&ids[0]), "one that signed in");
        assert!(!auth.clients.contains_key(&ids[1]), "the oldest waiting");
        assert!(auth.clients.contains_key(&ids[2]) && auth.clients.contains_key(&next));
        // The code it was given goes with it.
        assert!(auth.redeem(&redeem(&waiting, &ids[1]), start).is_none());
        for id in ids[2..].iter().chain([&next]) {
            assert!(sign_in(&mut auth, id).is_some());
        }
        assert!(register(&mut auth, 101).is_none(), "all have a token");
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

    /// Each sign-in adds keys of its own, so the windows gone by are dropped once many are held.
    #[test]
    fn a_window_gone_by_is_dropped_once_many_are_held() {
        let mut limits = Limits::default();
        let now = Instant::now();
        for n in 0..1_000 {
            assert!(limits.take(&format!("token {n}"), 1, now).is_ok());
        }
        assert!(limits.take("live", 1, now + MINUTE / 2).is_ok());
        assert!(limits.take("next", 1, now + MINUTE).is_ok());
        assert_eq!(limits.0.len(), 2, "the two of this minute");
        assert!(limits.take("live", 1, now + MINUTE).is_err());
    }

    /// RFC 7636, appendix B.
    #[test]
    fn pkce_takes_the_rfc_example_and_refuses_a_plain_challenge() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches(verifier, verifier));
        assert!(!pkce_matches("short", challenge));
    }

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

    fn signed_in(auth: &mut Auth, client: &str, now: Instant) -> String {
        auth.clients.entry(client.into()).or_insert(Client {
            name: "app".into(),
            redirects: vec![CLAUDE_CALLBACK.into()],
            registered: now,
            signed_in: false,
        });
        let asked = Asked {
            client: client.into(),
            redirect: CLAUDE_CALLBACK.into(),
            state: None,
            challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            resource: Some("https://brain.example/mcp".into()),
        };
        auth.issue(&asked, now)
    }

    fn redeem<'a>(code: &'a str, client: &'a str) -> Redeem<'a> {
        Redeem {
            code,
            client,
            redirect: CLAUDE_CALLBACK,
            verifier: VERIFIER,
            resource: Some("https://brain.example/mcp".into()),
        }
    }

    #[test]
    fn a_code_is_used_once_by_its_own_sign_in_within_a_minute() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        assert!(auth.redeem(&redeem(&code, "c"), now).is_some());
        assert!(auth.redeem(&redeem(&code, "c"), now).is_none(), "used once");
        let late = signed_in(&mut auth, "c", now);
        assert!(auth.redeem(&redeem(&late, "c"), now + CODE_LIFE).is_none());
        let wrongs: [fn(&mut Redeem<'_>); 5] = [
            |r| r.client = "another",
            |r| r.redirect = "https://claude.ai/api/mcp/auth_callback/",
            |r| r.resource = None,
            |r| r.resource = Some("https://elsewhere.example/mcp".into()),
            |r| r.verifier = "another-verifier-of-forty-three-characters-x",
        ];
        for wrong in wrongs {
            let code = signed_in(&mut auth, "c", now);
            let mut r = redeem(&code, "c");
            wrong(&mut r);
            assert!(auth.redeem(&r, now).is_none());
            // A wrong try uses the code up.
            assert!(auth.redeem(&redeem(&code, "c"), now).is_none());
        }
    }

    #[test]
    fn a_refresh_token_is_its_apps_once_and_a_second_use_ends_its_family() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        let first = auth.redeem(&redeem(&code, "c"), now).unwrap();
        assert_eq!(first["expires_in"], 3600);
        let old = first["refresh_token"].as_str().unwrap();
        assert!(
            auth.rotate(old, "another", now).is_none(),
            "not another app's"
        );
        let next = auth.rotate(old, "c", now).unwrap();
        let second = signed_in(&mut auth, "c", now);
        let other = auth.redeem(&redeem(&second, "c"), now);
        assert_eq!(auth.access.len(), 3);
        // The old one again: the family that holds it is ended, and no other.
        assert!(auth.rotate(old, "c", now).is_none());
        let newest = next["refresh_token"].as_str().unwrap();
        assert!(auth.rotate(newest, "c", now).is_none());
        assert_eq!(auth.access.len(), 1);
        let kept = other.unwrap();
        assert!(
            auth.rotate(kept["refresh_token"].as_str().unwrap(), "c", now)
                .is_some()
        );
    }

    #[test]
    fn tokens_are_kept_as_digests_and_the_newest_refresh_tokens_alone() {
        let start = Instant::now();
        let mut auth = Auth::new(start);
        let first = auth.tokens("c", "f", start);
        let (access, refresh) = (&first["access_token"], &first["refresh_token"]);
        assert!(!auth.access.contains_key(access.as_str().unwrap()));
        assert!(!auth.refresh.contains_key(refresh.as_str().unwrap()));
        for n in 1..=GRANTS as u64 {
            auth.tokens("c", "f", start + Duration::from_millis(n));
        }
        assert_eq!(auth.refresh.len(), GRANTS);
        assert!(
            !auth
                .refresh
                .contains_key(&digest(refresh.as_str().unwrap()))
        );
    }
}
