//! The one-time codes, and the tokens a code is traded for: an access token for an hour and a
//! refresh token that rotates, each kept as its digest.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Auth, digest, new_token, same};
use crate::mcp::Signed;
use crate::remote::origin_of;
use crate::remote::signin::Asked;

const CODE_LIFE: Duration = Duration::from_secs(60);

const ACCESS_LIFE: Duration = Duration::from_secs(60 * 60);

/// Refresh tokens kept at once, the oldest dropped past it.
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
    until: Instant,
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
    until: Instant,
    app: Signed,
    family: String,
}

/// A refresh token's app, the sign-in it came from (its family) and when it was made.
pub(super) struct Grant {
    app: Signed,
    family: String,
    made: Instant,
}

impl Auth {
    /// A one-time code for the sign-in `asked`, kept with what its trade must repeat.
    pub(in crate::remote) fn issue(&mut self, asked: &Asked, now: Instant) -> String {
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
    pub(in crate::remote) fn redeem(&mut self, r: &Redeem<'_>, now: Instant) -> Option<Value> {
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
        let app = Signed {
            client: code.client,
            origin: origin_of(&code.redirect)?,
        };
        Some(self.tokens(app, &new_token(), now))
    }

    /// The sign-in a refresh token not yet used came from.
    pub(in crate::remote) fn family(&self, refresh: &str) -> Option<String> {
        let grant = self.refresh.get(&digest(refresh))?;
        Some(grant.family.clone())
    }

    /// New tokens for `refresh`, which is used up: only for its own app. A token traded before
    /// ends its whole family, every refresh and access token of that sign-in.
    pub(in crate::remote) fn rotate(
        &mut self,
        refresh: &str,
        client: &str,
        now: Instant,
    ) -> Option<Value> {
        let key = digest(refresh);
        if let Some((family, _)) = self.used.get(&key).cloned() {
            self.refresh.retain(|_, g| g.family != family);
            self.access.retain(|_, a| a.family != family);
            return None;
        }
        if self.refresh.get(&key)?.app.client != client {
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
        Some(self.tokens(grant.app, &grant.family, now))
    }

    /// The app `token` was given to, while it is a live access token.
    pub(in crate::remote) fn admits(&self, token: &str, now: Instant) -> Option<Signed> {
        (self.access.get(&digest(token)))
            .filter(|a| a.until > now)
            .map(|a| a.app.clone())
    }

    fn tokens(&mut self, app: Signed, family: &str, now: Instant) -> Value {
        let access = new_token();
        let refresh = new_token();
        self.access.retain(|_, a| a.until > now);
        self.access.insert(
            digest(&access),
            Access {
                until: now + ACCESS_LIFE,
                app: app.clone(),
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
                app,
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
}

#[cfg(test)]
mod tests {
    use super::super::{CLIENTS, Client};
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
        let first = auth.tokens(app(), "f", start);
        let (access, refresh) = (&first["access_token"], &first["refresh_token"]);
        assert!(!auth.access.contains_key(access.as_str().unwrap()));
        assert!(!auth.refresh.contains_key(refresh.as_str().unwrap()));
        for n in 1..=GRANTS as u64 {
            auth.tokens(app(), "f", start + Duration::from_millis(n));
        }
        assert_eq!(auth.refresh.len(), GRANTS);
        assert!(
            !auth
                .refresh
                .contains_key(&digest(refresh.as_str().unwrap()))
        );
    }

    #[test]
    fn an_access_token_lets_its_app_in_for_an_hour() {
        let now = Instant::now();
        let mut auth = Auth::new(now);
        let tokens = auth.tokens(app(), "f", now);
        let access = tokens["access_token"].as_str().unwrap();
        assert_eq!(auth.admits(access, now), Some(app()));
        assert_eq!(auth.admits(access, now + ACCESS_LIFE), None);
        assert_eq!(auth.admits("not-a-token", now), None);
    }
}
