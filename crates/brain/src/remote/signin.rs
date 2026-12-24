//! The sign-in: the smallest authorization server the connector specs ask for. Dynamic client
//! registration (RFC 7591) for the redirect addresses the person allows, and the authorization
//! code grant with PKCE S256 behind a pairing code `brain remote on` prints on the person's own
//! screen, so the address alone opens nothing and no secret is ever part of it. `/token` trades
//! a code for an access token (an hour) and a refresh token that rotates; both are held in this
//! process alone, as SHA-256 digests, so stopping it signs every app out.

use std::collections::HashMap;
use std::time::Instant;

use hyper::header::{self, HeaderValue};
use hyper::{Response, StatusCode};
use serde_json::{Value, json};

use super::auth::{Redeem, Time};
use super::{App, Body, json_reply, oauth_error, origin_of, reply, retry_after, too_many};

/// Calls a minute for each sign-in step, in all, and for the refreshes of each sign-in.
const SIGN_IN_PER_MINUTE: u32 = 20;

/// Said of a request that repeats a parameter (RFC 6749, 3.2): which value was meant is a guess.
const TWICE: &str = "This sign-in names a parameter twice.";

/// A resource as RFC 8707 compares it: scheme and host in lower case, no default port, no
/// trailing slash.
fn canonical(resource: &str) -> String {
    let (scheme, rest) = resource.split_once("://").unwrap_or(("", resource));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host);
    format!(
        "{}://{host}{}",
        scheme.to_ascii_lowercase(),
        path.strip_suffix('/').unwrap_or(path)
    )
}

/// A form's or a query's parameters; `None` when a name is given twice.
fn form(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let mut out = HashMap::new();
    for (k, v) in form_urlencoded::parse(bytes) {
        if out.insert(k.into_owned(), v.into_owned()).is_some() {
            return None;
        }
    }
    Some(out)
}

fn escape_html(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A character that shows as nothing, or turns what stands around it: a control, one of no width,
/// a filler or blank, a tag or a mark of direction.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
            | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{fff0}'..='\u{fff8}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// A sign-in page, which no other page can frame. Its form posts to this server, which answers
/// with a redirect to one of `to`, the allowed callbacks: Chromium holds that redirect to
/// `form-action` too, so each is named there.
fn page(status: StatusCode, inner: &str, to: &[String]) -> Response<Body> {
    let mut r = reply(
        status,
        "text/html; charset=utf-8",
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>brain</title></head><body style=\"font-family:system-ui;max-width:32em;margin:3em auto;padding:0 1em\">{inner}</body></html>"
        ),
    );
    let form_action = std::iter::once("'self'")
        .chain(to.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let h = r.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&format!(
            "default-src 'none'; style-src 'unsafe-inline'; form-action {form_action}; frame-ancestors 'none'; base-uri 'none'"
        ))
        .expect("an origin is ascii"),
    );
    // Not no-referrer: a browser then posts the form with `Origin: null`, which is refused.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    r
}

fn refused_page(said: &str) -> Response<Body> {
    page(
        StatusCode::BAD_REQUEST,
        &format!("<p>{}</p>", escape_html(said)),
        &[],
    )
}

fn short_of_a_parameter() -> Response<Body> {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "a parameter is missing",
    )
}

/// What an authorization request carries, checked against the registered app.
pub(super) struct Asked {
    pub(super) client: String,
    /// The app's name, read with the rest, so the page needs no second look for it.
    pub(super) name: String,
    pub(super) redirect: String,
    pub(super) state: Option<String>,
    pub(super) challenge: String,
    /// The resource it named, canonical, kept with the code.
    pub(super) resource: Option<String>,
}

impl App {
    /// The refusal when a sign-in step has been asked too often this minute.
    fn refused(&self, step: &str) -> Option<Response<Body>> {
        self.auth()
            .limits
            .take(step, SIGN_IN_PER_MINUTE, Instant::now())
            .err()
            .map(too_many)
    }

    pub(super) fn register(&self, body: &[u8]) -> Response<Body> {
        if let Some(r) = self.refused("register") {
            return r;
        }
        let Ok(asked @ Value::Object(_)) = serde_json::from_slice::<Value>(body) else {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "the registration is not a JSON object",
            );
        };
        let mut redirects: Vec<String> =
            serde_json::from_value(asked["redirect_uris"].clone()).unwrap_or_default();
        if redirects.is_empty() || !redirects.iter().all(|r| self.redirects.contains(r)) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_redirect_uri",
                "brain sends a sign-in back only to an app the person allowed with brain remote on",
            );
        }
        redirects.sort();
        redirects.dedup();
        let method = &asked["token_endpoint_auth_method"];
        if !method.is_null() && method != "none" {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_client_metadata",
                "brain registers public clients only (token_endpoint_auth_method none)",
            );
        }
        let given = asked["client_name"].as_str().unwrap_or_default();
        let name: String = (given.chars().filter(|c| !unseen(*c)))
            .skip_while(|c| c.is_whitespace())
            .take(60)
            .collect();
        let name = match name.trim() {
            "" => "an app",
            name => name,
        }
        .to_string();
        let registered = (self.auth()).register(name.clone(), redirects.clone(), Instant::now());
        let Some(id) = registered else {
            return oauth_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable",
                "too many apps registered; restart brain remote to clear them",
            );
        };
        json_reply(
            StatusCode::CREATED,
            &json!({
                "client_id": id,
                "client_name": name,
                "redirect_uris": redirects,
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }),
        )
    }

    /// The parts of an authorization request every step checks; an error here is shown on the
    /// page, never sent to a redirect that is not the app's own.
    fn asked(&self, q: &HashMap<String, String>) -> Result<Asked, String> {
        let get = |k: &str| q.get(k).map(String::as_str).unwrap_or_default();
        let (client, redirect) = (get("client_id"), get("redirect_uri"));
        let auth = self.auth();
        let Some(c) = auth.clients.get(client) else {
            return Err(
                "This app is not registered with brain. Remove the connector and add it again."
                    .into(),
            );
        };
        if !c.redirects.iter().any(|r| r == redirect) {
            return Err("This sign-in names an address that is not the app's own.".into());
        }
        if get("response_type") != "code" {
            return Err("brain answers only the authorization code flow.".into());
        }
        let base64url = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
        let challenge = get("code_challenge");
        if get("code_challenge_method") != "S256"
            || challenge.len() != 43
            || !challenge.bytes().all(base64url)
        {
            return Err("brain needs PKCE with S256.".into());
        }
        let resource = get("resource");
        if !resource.is_empty() && canonical(resource) != canonical(&self.resource) {
            return Err("This sign-in is for another address.".into());
        }
        // A form sends a line break back changed (RFC 6749, A.5, has a state printable).
        // Bytes that are no UTF-8 have been read as the replacement character by now.
        if get("state")
            .chars()
            .any(|c| c.is_control() || c == char::REPLACEMENT_CHARACTER)
        {
            return Err(
                "brain cannot send back a state with control characters or bytes that are not UTF-8 in it."
                    .into(),
            );
        }
        Ok(Asked {
            client: client.to_string(),
            name: c.name.clone(),
            redirect: redirect.to_string(),
            state: q.get("state").cloned(),
            challenge: challenge.to_string(),
            resource: (!resource.is_empty()).then(|| canonical(resource)),
        })
    }

    fn pairing_page(
        &self,
        q: &HashMap<String, String>,
        asked: &Asked,
        wrong: Option<&str>,
    ) -> Response<Body> {
        let to = origin_of(&asked.redirect).unwrap_or_default();
        let mut hidden = String::new();
        for k in [
            "client_id",
            "redirect_uri",
            "response_type",
            "code_challenge",
            "code_challenge_method",
            "state",
            "resource",
            "scope",
        ] {
            if let Some(v) = q.get(k) {
                hidden.push_str(&format!(
                    "<input type=\"hidden\" name=\"{k}\" value=\"{}\">",
                    escape_html(v)
                ));
            }
        }
        let wrong = wrong
            .map(|w| format!("<p><strong>{}</strong></p>", escape_html(w)))
            .unwrap_or_default();
        page(
            StatusCode::OK,
            &format!(
                "<h1>Let {} reach your brain?</h1><p>It signs in for {}. It may {}. Your notes stay on your computer; what it searches for and the notes it is shown go to that app.</p>{wrong}<form method=\"post\" action=\"/authorize\">{hidden}<p><label>Pairing code from <code>brain remote on</code><br><input name=\"pairing_code\" autocomplete=\"off\" autofocus required size=\"12\"></label></p><p><button name=\"answer\" value=\"allow\">Allow</button> <button name=\"answer\" value=\"deny\" formnovalidate>Deny</button></p></form>",
                escape_html(&asked.name),
                escape_html(&to),
                if self.writes {
                    "search your notes, list what is due, save new notes and correct them"
                } else {
                    "search your notes and list what is due. It cannot change anything"
                },
            ),
            &self.redirects,
        )
    }

    /// The redirect back to the app, with `pairs`, its state and this server as the issuer.
    fn back_to(&self, asked: &Asked, pairs: &[(&str, &str)]) -> Response<Body> {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            query.append_pair(k, v);
        }
        if let Some(state) = &asked.state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", &self.base);
        let mut r = reply(StatusCode::SEE_OTHER, "text/plain", "");
        r.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(&format!("{}?{}", asked.redirect, query.finish()))
                .expect("an encoded address"),
        );
        r
    }

    /// The sign-in page an app sends the person's browser to with `query`.
    pub(super) fn authorize_page(&self, query: &str) -> Response<Body> {
        let Some(q) = form(query.as_bytes()) else {
            return refused_page(TWICE);
        };
        match self.asked(&q) {
            Ok(asked) => self.pairing_page(&q, &asked, None),
            Err(said) => refused_page(&said),
        }
    }

    pub(super) fn authorize(&self, body: &[u8]) -> Response<Body> {
        let taken = (self.auth().limits).take("authorize", SIGN_IN_PER_MINUTE, Instant::now());
        if let Err(wait) = taken {
            // A person's browser shows this one, so it is a page.
            let mut r = page(
                StatusCode::TOO_MANY_REQUESTS,
                "<p>Too many sign-ins; wait a minute and try again.</p>",
                &[],
            );
            r.headers_mut()
                .insert(header::RETRY_AFTER, retry_after(wait));
            return r;
        }
        let Some(f) = &form(body) else {
            return refused_page(TWICE);
        };
        let asked = match self.asked(f) {
            Ok(asked) => asked,
            Err(said) => return refused_page(&said),
        };
        if f.get("answer").map(String::as_str) != Some("allow") {
            return self.back_to(&asked, &[("error", "access_denied")]);
        }
        let typed = f
            .get("pairing_code")
            .map(String::as_str)
            .unwrap_or_default();
        let now = Time::now();
        if !self.auth().pair(typed, now) {
            return self.pairing_page(
                f,
                &asked,
                Some("That is not the pairing code brain remote on shows. Look again on your computer."),
            );
        }
        let code = self.auth().issue(&asked, now);
        self.back_to(&asked, &[("code", &code)])
    }

    pub(super) fn token(&self, body: &[u8]) -> Response<Body> {
        let Some(f) = &form(body) else {
            return self
                .refused("token")
                .unwrap_or_else(|| oauth_error(StatusCode::BAD_REQUEST, "invalid_request", TWICE));
        };
        let get = |k: &str| f.get(k).map(String::as_str).unwrap_or_default();
        if !get("code").is_empty() {
            self.auth().replayed(get("code"));
        }
        // A live refresh token is counted by its sign-in alone and a live code by itself, so
        // nothing sent by those who hold neither can use up an app's.
        let own = match get("grant_type") {
            "refresh_token" => (self.auth())
                .family(get("refresh_token"))
                .map(|family| format!("token {family}")),
            "authorization_code" => (self.auth())
                .live_code(get("code"), Time::now())
                .map(|code| format!("code {code}")),
            _ => None,
        };
        let step = own.unwrap_or_else(|| "token".to_string());
        if let Some(r) = self.refused(&step) {
            return r;
        }
        let resource = get("resource");
        if !resource.is_empty() && canonical(resource) != canonical(&self.resource) {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_target",
                "brain serves only its own address",
            );
        }
        let now = Time::now();
        // `needs` is what the grant cannot be without (RFC 6749, 5.2). A request short of one
        // is still tried, so it uses up the code it names.
        let (needs, given): (&[&str], _) = match get("grant_type") {
            "authorization_code" => (
                &["code", "client_id", "redirect_uri", "code_verifier"],
                self.auth().redeem(
                    &Redeem {
                        code: get("code"),
                        client: get("client_id"),
                        redirect: get("redirect_uri"),
                        verifier: get("code_verifier"),
                        resource: (!resource.is_empty()).then(|| canonical(resource)),
                    },
                    now,
                ),
            ),
            "refresh_token" => (
                &["refresh_token", "client_id"],
                (self.auth()).rotate(get("refresh_token"), get("client_id"), now),
            ),
            "" => return short_of_a_parameter(),
            _ => {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "unsupported_grant_type",
                    "brain takes authorization_code and refresh_token",
                );
            }
        };
        match given {
            Some(tokens) => {
                let mut r = json_reply(StatusCode::OK, &tokens);
                (r.headers_mut()).insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
                r
            }
            None if needs.iter().any(|k| get(k).is_empty()) => short_of_a_parameter(),
            None => oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_grant",
                "the code or refresh token is unknown, used, expired or not this app's; sign in again",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use brain_platform::clock::SystemClock;
    use brain_platform::dirs::Dirs;
    use sha2::{Digest as _, Sha256};

    use super::super::auth::{Auth, Time};
    use super::*;
    use crate::mcp;
    use crate::remote::CLAUDE_CALLBACK;

    #[test]
    fn a_resource_compares_as_rfc_8707_canonical() {
        assert_eq!(
            canonical("HTTPS://Brain.Example:443/mcp/"),
            "https://brain.example/mcp"
        );
        assert_ne!(
            canonical("https://brain.example/other"),
            canonical("https://brain.example/mcp")
        );
        assert_ne!(
            canonical("https://brain.example/mcp//"),
            canonical("https://brain.example/mcp")
        );
    }

    #[test]
    fn html_is_escaped_on_the_pairing_page() {
        assert_eq!(
            escape_html("<b a=\"x\">'&\u{7}"),
            "&lt;b a=&quot;x&quot;&gt;&#39;&amp;"
        );
    }

    /// The folder comes back too: `App` holds paths into it.
    fn app() -> (App, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs {
            config: home.path().join("config"),
            data: home.path().join("data"),
            models: home.path().join("models"),
            bin: home.path().join("bin"),
        };
        crate::usage::make(&dirs.data);
        let clock = Box::new(SystemClock);
        let mcp = mcp::Remote::new(&dirs, clock, false, Vec::new(), Vec::new()).unwrap();
        let app = App {
            base: "https://brain.example".into(),
            resource: "https://brain.example/mcp".into(),
            hosts: Vec::new(),
            origins: Vec::new(),
            redirects: vec![CLAUDE_CALLBACK.into()],
            writes: false,
            auth: Mutex::new(Auth::new(Time::now())),
            mcp,
        };
        (app, home)
    }

    /// The page is written from what `asked` read, so a registration that takes the app's place
    /// between the two cannot break it.
    #[test]
    fn a_page_for_an_app_pushed_out_since_it_was_checked_is_still_written() {
        let (app, _home) = app();
        let id = (app.auth())
            .register("Claude".into(), app.redirects.clone(), Instant::now())
            .unwrap();
        let q: HashMap<String, String> = [
            ("client_id", id.as_str()),
            ("redirect_uri", CLAUDE_CALLBACK),
            ("response_type", "code"),
            ("code_challenge", &"a".repeat(43)),
            ("code_challenge_method", "S256"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let asked = app.asked(&q).ok().unwrap();
        app.auth().clients.clear();
        assert_eq!(app.pairing_page(&q, &asked, None).status(), StatusCode::OK);
    }

    /// Where every place is held by an app that signed in, the next is told so as a full server,
    /// not as bad metadata.
    #[test]
    fn a_registration_past_a_full_table_of_signed_in_apps_is_unavailable() {
        let (app, _home) = app();
        let body = json!({"redirect_uris": [CLAUDE_CALLBACK]}).to_string();
        let verifier = "v".repeat(43);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut auth = app.auth();
        while let Some(client) = auth.register("a".into(), app.redirects.clone(), Instant::now()) {
            let asked = Asked {
                name: "a".into(),
                client: client.clone(),
                redirect: CLAUDE_CALLBACK.into(),
                challenge: challenge.clone(),
                resource: None,
                state: None,
            };
            let code = auth.issue(&asked, Time::now());
            let traded = auth.redeem(
                &Redeem {
                    code: &code,
                    client: &client,
                    redirect: CLAUDE_CALLBACK,
                    verifier: &verifier,
                    resource: None,
                },
                Time::now(),
            );
            assert!(traded.is_some());
        }
        drop(auth);
        let r = app.register(body.as_bytes());
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn a_form_that_gives_a_name_twice_is_refused() {
        assert_eq!(form(b"code=a&code=b&state=s"), None);
        assert_eq!(form(b"code=a&state=s").unwrap()["state"], "s");
    }
}
