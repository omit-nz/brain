//! The one-time codes, and the tokens a code is traded for: an access token for an hour and a
//! refresh token that rotates, each kept as its digest. A sign-in is known by the digest of the
//! code that started it, and its refresh tokens carry that name, so any one already traded is
//! known for its sign-in however long ago it was.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Auth, Time, digest, new_token, same};
use crate::mcp::Signed;
use crate::remote::origin_of;
use crate::remote::signin::Asked;

const CODE_LIFE: Duration = Duration::from_secs(60);

const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);

/// Sign-ins that can refresh at once, the one that has gone longest without dropped past it.
const GRANTS: usize = 64;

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
pub(super) struct Code {
    pub(super) client: String,
    redirect: String,
    challenge: String,
    /// The resource the sign-in named, canonical; `None` when it named none.
    resource: Option<String>,
    until: Time,
}

/// What a token request carries, as the token endpoint reads it.
pub(in crate::remote) struct Redeem<'a> {
    pub(in crate::remote) code: &'a str,
    pub(in crate::remote) client: &'a str,
    pub(in crate::remote) redirect: &'a str,
    pub(in crate::remote) verifier: &'a str,
    pub(in crate::remote) resource: Option<String>,
}

/// An access token's life, its app and the sign-in it came from.
pub(super) struct Access {
    until: Time,
    app: Signed,
    family: String,
}

/// A sign-in that can refresh: its app, the digest of the one refresh token of it that still
/// works, and when that was made.
pub(super) struct Grant {
    app: Signed,
    current: String,
    made: Instant,
}

impl Auth {
    /// A one-time code for the sign-in `asked`, kept with what its trade must repeat.
    pub(in crate::remote) fn issue(&mut self, asked: &Asked, now: Time) -> String {
        let code = new_token();
        self.codes.retain(|_, c| !now.reached(c.until));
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
    /// and resource, with the verifier of its challenge, within its life. A code shown again
    /// ends what it was traded for (RFC 6749, 4.1.2).
    pub(in crate::remote) fn redeem(&mut self, r: &Redeem<'_>, now: Time) -> Option<Value> {
        self.replayed(r.code);
        let family = digest(r.code);
        let code = self.codes.remove(&family)?;
        let good = !now.reached(code.until)
            && code.client == r.client
            && code.redirect == r.redirect
            && code.resource == r.resource
            && pkce_matches(r.verifier, &code.challenge);
        if !good {
            return None;
        }
        self.clients.get_mut(r.client)?.signed_in = true;
        let app = Signed {
            client: code.client,
            origin: origin_of(&code.redirect)?,
        };
        Some(self.tokens(app, &family, now))
    }

    /// The digest of `code`, while it is one that can still be traded.
    pub(in crate::remote) fn live_code(&self, code: &str, now: Time) -> Option<String> {
        let digest = digest(code);
        let kept = self.codes.get(&digest)?;
        (!now.reached(kept.until)).then_some(digest)
    }

    /// Ends what `code` was traded for, which only a code already used has. Like a traded refresh
    /// token, one shown again is ended ahead of any limit.
    pub(in crate::remote) fn replayed(&mut self, code: &str) {
        self.end(&digest(code));
    }

    /// The sign-in `refresh` is the working token of. One already traded ends its sign-in here,
    /// every refresh and access token of it. This is asked ahead of any limit, so no flood of
    /// requests keeps a stolen sign-in alive.
    pub(in crate::remote) fn family(&mut self, refresh: &str) -> Option<String> {
        let (family, _) = refresh.split_once('.')?;
        if self.grants.get(family)?.current != digest(refresh) {
            self.end(family);
            return None;
        }
        Some(family.to_string())
    }

    /// New tokens for `refresh`, which is used up: only for its own app.
    pub(in crate::remote) fn rotate(
        &mut self,
        refresh: &str,
        client: &str,
        now: Time,
    ) -> Option<Value> {
        let family = self.family(refresh)?;
        if self.grants.get(&family)?.app.client != client {
            return None;
        }
        let app = self.grants.get(&family)?.app.clone();
        Some(self.tokens(app, &family, now))
    }

    fn end(&mut self, family: &str) {
        if self.grants.remove(family).is_some() {
            self.access.retain(|_, a| a.family != family);
        }
    }

    /// The app `token` was given to and the sign-in it came from, while it is a live access
    /// token.
    pub(in crate::remote) fn admits(&self, token: &str, now: Time) -> Option<(Signed, String)> {
        (self.access.get(&digest(token)))
            .filter(|a| !now.reached(a.until))
            .map(|a| (a.app.clone(), a.family.clone()))
    }

    fn tokens(&mut self, app: Signed, family: &str, now: Time) -> Value {
        let access = new_token();
        let refresh = format!("{family}.{}", new_token());
        let newest = (self.access.iter())
            .filter(|(_, a)| a.family == family)
            .max_by_key(|(_, a)| a.until.mono)
            .map(|(k, _)| k.clone());
        self.access.retain(|k, a| {
            !now.reached(a.until) && (a.family != family || Some(k) == newest.as_ref())
        });
        self.access.insert(
            digest(&access),
            Access {
                until: now + ACCESS_LIFE,
                app: app.clone(),
                family: family.to_string(),
            },
        );
        if !self.grants.contains_key(family)
            && self.grants.len() >= GRANTS
            && let Some(oldest) = (self.grants.iter())
                .min_by_key(|(_, g)| g.made)
                .map(|(k, _)| k.clone())
        {
            self.end(&oldest);
        }
        self.grants.insert(
            family.to_string(),
            Grant {
                app,
                current: digest(&refresh),
                made: now.mono,
            },
        );
        json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": ACCESS_LIFE.as_secs(),
            "refresh_token": refresh,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CLIENTS, Client, PAIRING_LIFE};
    use super::*;
    use crate::remote::CLAUDE_CALLBACK;

    /// Registering cannot fill memory, nor lock out the person's own app: a waiting one makes
    /// room, and one that signed in does not.
    #[test]
    fn a_33rd_app_takes_the_place_of_the_oldest_that_never_signed_in() {
        let start = Time::now();
        let mut auth = Auth::new(start);
        let register = |auth: &mut Auth, n: u64| {
            let redirects = vec![CLAUDE_CALLBACK.to_string()];
            auth.register(
                "app".into(),
                redirects,
                start.mono + Duration::from_millis(n),
            )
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

    fn app() -> Signed {
        Signed {
            client: "c".into(),
            origin: "https://claude.ai".into(),
        }
    }

    fn signed_in(auth: &mut Auth, client: &str, now: Time) -> String {
        auth.clients.entry(client.into()).or_insert(Client {
            name: "app".into(),
            redirects: vec![CLAUDE_CALLBACK.into()],
            registered: now.mono,
            signed_in: false,
        });
        let asked = Asked {
            client: client.into(),
            name: "Claude".into(),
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

    /// A computer asleep stops the monotonic clock and not the wall one, and a wall clock set
    /// back leaves only the monotonic one. Either ends a lifetime.
    #[test]
    fn a_lifetime_ends_by_whichever_clock_gets_there_first() {
        let now = Time::now();
        let slept = |life| Time {
            mono: now.mono,
            ..now + life
        };
        let set_back = |life| Time {
            mono: now.mono + life,
            ..now
        };
        for late in [slept(PAIRING_LIFE), set_back(PAIRING_LIFE)] {
            let mut auth = Auth::new(now);
            let code = auth.pairing.code.clone();
            assert!(!auth.pair(&code, late));
        }
        let mut auth = Auth::new(now);
        for late in [slept(CODE_LIFE), set_back(CODE_LIFE)] {
            let code = signed_in(&mut auth, "c", now);
            assert!(auth.redeem(&redeem(&code, "c"), late).is_none());
        }
        for late in [slept(ACCESS_LIFE), set_back(ACCESS_LIFE)] {
            auth.access.clear();
            let tokens = auth.tokens(app(), "f", now);
            let access = tokens["access_token"].as_str().unwrap();
            assert_eq!(auth.admits(access, late), None);
            auth.tokens(app(), "f", late);
            assert_eq!(auth.access.len(), 1, "the one past its hour is dropped");
        }
    }

    #[test]
    fn a_code_is_used_once_by_its_own_sign_in_within_a_minute() {
        let now = Time::now();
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
        let now = Time::now();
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

    /// However often a thief has traded since, the app's own copy still ends the sign-in.
    #[test]
    fn a_token_traded_long_ago_still_ends_its_sign_in() {
        let now = Time::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        let tokens = auth.redeem(&redeem(&code, "c"), now).unwrap();
        let stolen = tokens["refresh_token"].as_str().unwrap().to_string();
        let mut newest = stolen.clone();
        for n in 1..=4 * GRANTS as u64 + 1 {
            let at = now + Duration::from_millis(n);
            let next = auth.rotate(&newest, "c", at).unwrap();
            newest = next["refresh_token"].as_str().unwrap().to_string();
        }
        assert_eq!(auth.access.len(), 2, "the newest and the one before it");
        assert!(auth.rotate(&stolen, "c", now).is_none());
        assert!(auth.rotate(&newest, "c", now).is_none());
        assert!(auth.access.is_empty());
    }

    #[test]
    fn a_code_shown_again_ends_the_sign_in_it_started() {
        let now = Time::now();
        let mut auth = Auth::new(now);
        let code = signed_in(&mut auth, "c", now);
        let tokens = auth.redeem(&redeem(&code, "c"), now).unwrap();
        let second = signed_in(&mut auth, "c", now);
        let other = auth.redeem(&redeem(&second, "c"), now).unwrap();
        assert!(auth.redeem(&redeem(&code, "c"), now).is_none());
        let refresh = tokens["refresh_token"].as_str().unwrap();
        assert!(auth.rotate(refresh, "c", now).is_none());
        assert_eq!(auth.access.len(), 1);
        let refresh = other["refresh_token"].as_str().unwrap();
        assert!(auth.rotate(refresh, "c", now).is_some());
    }

    #[test]
    fn tokens_are_kept_as_digests_and_the_newest_refresh_tokens_alone() {
        let start = Time::now();
        let mut auth = Auth::new(start);
        let first = auth.tokens(app(), "f", start);
        let (access, refresh) = (&first["access_token"], &first["refresh_token"]);
        assert!(!auth.access.contains_key(access.as_str().unwrap()));
        assert_eq!(auth.grants["f"].current, digest(refresh.as_str().unwrap()));
        for n in 1..GRANTS as u64 {
            auth.tokens(app(), &format!("f{n}"), start + Duration::from_millis(n));
        }
        assert_eq!(auth.grants.len(), GRANTS);
        // A refresh replaces its own token, so it pushes nobody out.
        auth.tokens(app(), "f1", start + Duration::from_secs(1));
        assert_eq!(auth.grants.len(), GRANTS);
        assert!(auth.grants.contains_key("f"));
        auth.tokens(app(), "new", start + Duration::from_secs(1));
        assert_eq!(auth.grants.len(), GRANTS);
        assert!(!auth.grants.contains_key("f"), "the oldest");
        assert!(
            auth.access.values().all(|a| a.family != "f"),
            "and its access tokens with it"
        );
    }

    #[test]
    fn an_access_token_lets_its_app_in_for_an_hour() {
        let now = Time::now();
        let mut auth = Auth::new(now);
        let tokens = auth.tokens(app(), "f", now);
        let access = tokens["access_token"].as_str().unwrap();
        assert_eq!(auth.admits(access, now), Some((app(), "f".into())));
        assert_eq!(auth.admits(access, now + ACCESS_LIFE), None);
        assert_eq!(auth.admits("not-a-token", now), None);
    }
}
