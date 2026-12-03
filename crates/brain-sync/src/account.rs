//! The client of omit's account service: the RFC 8628 sign-in, tickets, and the calls that free
//! or end a space. The service builds to the contract in the spec's table; ids and keys travel as
//! unpadded base64url, times as Unix seconds, the token as `Authorization: Bearer`, and a refusal
//! is `{"error": code}`. The token is a secret: it is never formatted into an error or a log, and
//! it is kept in an owner-only file.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::{Key, Ticket, WorkspaceId};
use brain_platform::fs::{Privacy, write_atomic};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(15);
/// RFC 8628: a `slow_down` adds this many seconds to the polling interval.
const SLOW_DOWN: u64 = 5;
/// A ticket lives seven days and is renewed daily, so a service outage of a few days stops nothing.
const RENEW_BELOW: u64 = 6 * 86_400;

#[derive(Debug, PartialEq, Eq)]
pub enum AccountError {
    /// The service answered with a refusal: its status and its error code.
    Refused { status: u16, code: String },
    /// The person said no on the account page.
    Denied,
    /// The code was not entered in time.
    Expired,
    /// No answer, or an answer that was not the contract's.
    Offline,
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AccountError::Refused { status, code } => {
                write!(f, "the account service refused ({status}: {code})")
            }
            AccountError::Denied => write!(f, "the sign-in was refused on the account page"),
            AccountError::Expired => write!(f, "the sign-in code ran out"),
            AccountError::Offline => write!(f, "the account service did not answer"),
        }
    }
}

impl std::error::Error for AccountError {}

type Result<T> = std::result::Result<T, AccountError>;

fn client() -> Result<Client> {
    Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AccountError::Offline)
}

/// A reply's JSON, or the refusal it is.
fn answer(r: RequestBuilder) -> Result<Value> {
    let r = r.send().map_err(|_| AccountError::Offline)?;
    let status = r.status().as_u16();
    let body: Value = r
        .bytes()
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(body);
    }
    match body["error"].as_str() {
        Some(code) => Err(AccountError::Refused {
            status,
            code: code.into(),
        }),
        None => Err(AccountError::Offline),
    }
}

fn with_json(r: RequestBuilder, v: Value) -> RequestBuilder {
    r.header("content-type", "application/json")
        .body(v.to_string())
}

fn text<'a>(v: &'a Value, field: &str) -> Result<&'a str> {
    v[field].as_str().ok_or(AccountError::Offline)
}

/// A sign-in in progress: the code to show and the page to open, polled until the person has
/// typed the code there.
pub struct SignIn {
    pub user_code: String,
    pub verify_url: String,
    /// Seconds to wait between polls; the service can raise it with `slow_down`.
    pub interval: u64,
    /// Seconds the code lives.
    pub expires_in: u64,
    url: String,
    device_code: String,
    client: Client,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("user_code", &self.user_code)
            .finish_non_exhaustive()
    }
}

/// The signed-in account. Its token is bound to this computer's key.
pub struct Account {
    url: String,
    token: String,
    client: Client,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl Account {
    /// Begins the device flow for a computer, named as the account page shows it.
    pub fn start(url: &str, computer_name: &str, computer: &Key) -> Result<SignIn> {
        let client = client()?;
        let url = url.trim_end_matches('/').to_string();
        let v = answer(with_json(
            client.post(format!("{url}/v1/device")),
            json!({"name": computer_name, "key": B64.encode(computer.0)}),
        ))?;
        Ok(SignIn {
            user_code: text(&v, "user_code")?.into(),
            verify_url: text(&v, "verify_url")?.into(),
            interval: v["interval"].as_u64().unwrap_or(5),
            expires_in: v["expires_in"].as_u64().unwrap_or(600),
            device_code: text(&v, "device_code")?.into(),
            url,
            client,
        })
    }

    /// An account from a token kept earlier.
    pub fn load(url: &str, dir: &Path, rel: &Path) -> std::io::Result<Account> {
        let token = std::fs::read_to_string(dir.join(rel))?;
        Ok(Account {
            url: url.trim_end_matches('/').into(),
            token: token.trim().into(),
            client: client().map_err(std::io::Error::other)?,
        })
    }

    /// Keeps the token owner-only.
    pub fn save(&self, dir: &Path, rel: &Path) -> std::io::Result<()> {
        write_atomic(dir, rel, self.token.as_bytes(), Privacy::Private)
    }

    fn call(&self, method: reqwest::Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(&self.token)
    }

    /// The account's space ids and its email.
    pub fn spaces(&self) -> Result<(Vec<WorkspaceId>, String)> {
        let v = answer(self.call(reqwest::Method::GET, "/v1/spaces"))?;
        let ids = v["spaces"]
            .as_array()
            .ok_or(AccountError::Offline)?
            .iter()
            .map(|s| s.as_str().and_then(workspace))
            .collect::<Option<Vec<_>>>()
            .ok_or(AccountError::Offline)?;
        Ok((ids, text(&v, "email")?.into()))
    }

    /// Makes the space the account's. Refused if another account holds it or this one has one.
    pub fn claim(&self, space: &WorkspaceId) -> Result<()> {
        answer(with_json(
            self.call(reqwest::Method::POST, "/v1/spaces"),
            json!({"space": B64.encode(space.0)}),
        ))
        .map(|_| ())
    }

    /// A ticket for this computer and the space. Refused for a revoked computer.
    pub fn ticket(&self, space: &WorkspaceId) -> Result<String> {
        let v = answer(with_json(
            self.call(reqwest::Method::POST, "/v1/tickets"),
            json!({"space": B64.encode(space.0)}),
        ))?;
        Ok(text(&v, "ticket")?.into())
    }

    /// Kills that computer's token and tickets; the service tells the relay.
    pub fn revoke(&self, computer: &Key) -> Result<()> {
        answer(self.call(
            reqwest::Method::DELETE,
            &format!("/v1/computers/{}", B64.encode(computer.0)),
        ))
        .map(|_| ())
    }

    /// Asks for the account's space to be released in seven days.
    pub fn release(&self) -> Result<()> {
        answer(self.call(reqwest::Method::POST, "/v1/release")).map(|_| ())
    }

    /// Frees the space for the account; refused until the relay holds its tombstone.
    pub fn free(&self, space: &WorkspaceId) -> Result<()> {
        answer(self.call(
            reqwest::Method::DELETE,
            &format!("/v1/spaces/{}", B64.encode(space.0)),
        ))
        .map(|_| ())
    }

    /// Ends the account; refused while it holds a space.
    pub fn delete(&self) -> Result<()> {
        answer(self.call(reqwest::Method::DELETE, "/v1/account")).map(|_| ())
    }
}

impl SignIn {
    /// One poll: `Some` once the person has typed the code on the account page, `None` while
    /// they have not. The caller waits `interval` seconds between polls.
    pub fn poll(&mut self) -> Result<Option<Account>> {
        let r = with_json(
            self.client.post(format!("{}/v1/token", self.url)),
            json!({"device_code": self.device_code}),
        )
        .send()
        .map_err(|_| AccountError::Offline)?;
        let status = r.status().as_u16();
        let body: Value = r
            .bytes()
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(Some(Account {
                token: text(&body, "token")?.into(),
                url: self.url.clone(),
                client: self.client.clone(),
            }));
        }
        match body["error"].as_str() {
            Some("authorization_pending") => Ok(None),
            Some("slow_down") => {
                self.interval += SLOW_DOWN;
                Ok(None)
            }
            Some("access_denied") => Err(AccountError::Denied),
            Some("expired_token") => Err(AccountError::Expired),
            Some(code) => Err(AccountError::Refused {
                status,
                code: code.into(),
            }),
            None => Err(AccountError::Offline),
        }
    }
}

fn workspace(s: &str) -> Option<WorkspaceId> {
    B64.decode(s).ok()?.try_into().ok().map(WorkspaceId)
}

/// Whether a ticket kept earlier is due for renewal at `now` (Unix seconds): less than six of its
/// seven days left, or not a ticket at all. Reads the expiry without checking the signature, which
/// only the relay can.
pub fn renewal_due(ticket: &str, now: u64) -> bool {
    let expires = ticket
        .split_once('.')
        .and_then(|(json, _)| B64.decode(json).ok())
        .and_then(|json| serde_json::from_slice::<Ticket>(&json).ok())
        .map(|t| t.expires);
    expires.is_none_or(|e| e.saturating_sub(now) < RENEW_BELOW)
}
