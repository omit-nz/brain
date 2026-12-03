//! The client of omit's relay: every request signed by this computer's key and carrying its
//! ticket, and each refusal read as what the computer does next. The wire is the doc comment at the
//! top of `brain-relay`; entries and join messages travel as unpadded base64url in JSON.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::{Entry, Key, WorkspaceId, request};
use brain_platform::clock::Clock;
use ed25519_dalek::SigningKey;
use reqwest::Method;
use reqwest::blocking::Client;
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Which of the ticket's limits a `413` named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Bytes,
    Computers,
    Request,
}

/// What a refusal means for the computer's standing; the plan's table, "Each relay answer".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// A clock off by more than five minutes, or ahead of the relay's.
    ClockWrong,
    /// Taken out of the space: stop, keep the notes, say so.
    Removed,
    /// The account no longer vouches for this computer.
    SignedOut,
    Full(Limit),
    /// The space was deleted: turn sync off.
    Deleted,
    /// No answer, or one that is no rule's: back off.
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayError {
    /// `stale-request`: this clock and the relay's differ by more than five minutes.
    StaleRequest,
    /// `clock-ahead`: an entry's clock is ahead of the relay's.
    ClockAhead,
    Removed,
    /// Renew the ticket and ask again.
    TicketExpired,
    Revoked,
    Full(Limit),
    /// `author-head`: a removal named a stale head, or this author's log forked; the relay's head
    /// entry of that author.
    AuthorHead(Vec<u8>),
    /// Another membership entry came first: pull and make this one again.
    MembershipHead,
    /// A removal came first: pull and seal the refused entries again.
    StaleEpoch,
    Deleted,
    /// Any other refusal: its status and code word.
    Refused {
        status: u16,
        code: String,
    },
    /// No answer, or one that is not the contract's.
    Offline,
}

impl RelayError {
    /// The standing the refusal puts the computer in, or `None` when the computer acts on the
    /// refusal itself: renew, pull, or look at the entry the relay sent back.
    pub fn state(&self) -> Option<State> {
        match self {
            RelayError::StaleRequest | RelayError::ClockAhead => Some(State::ClockWrong),
            RelayError::Removed => Some(State::Removed),
            RelayError::Revoked => Some(State::SignedOut),
            RelayError::Full(l) => Some(State::Full(*l)),
            RelayError::Deleted => Some(State::Deleted),
            RelayError::Refused { .. } | RelayError::Offline => Some(State::Offline),
            RelayError::TicketExpired
            | RelayError::AuthorHead(_)
            | RelayError::MembershipHead
            | RelayError::StaleEpoch => None,
        }
    }

    /// The code word of a refusal that is no rule's.
    pub fn code(&self) -> Option<&str> {
        match self {
            RelayError::Refused { code, .. } => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for RelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RelayError::Refused { status, code } => {
                write!(f, "the relay refused ({status}: {code})")
            }
            RelayError::Offline => write!(f, "the relay did not answer"),
            other => write!(f, "the relay refused ({other:?})"),
        }
    }
}

impl std::error::Error for RelayError {}

type Result<T> = std::result::Result<T, RelayError>;

fn refusal(status: u16, body: &[u8]) -> RelayError {
    let (code, rest) = match body.iter().position(|b| *b == b'\n') {
        Some(i) => (&body[..i], &body[i + 1..]),
        None => (body, &body[..0]),
    };
    let Ok(code) = std::str::from_utf8(code) else {
        return RelayError::Offline;
    };
    match (status, code) {
        (401, "stale-request") => RelayError::StaleRequest,
        (422, "clock-ahead") => RelayError::ClockAhead,
        (401, "removed") => RelayError::Removed,
        (401, "ticket-expired") => RelayError::TicketExpired,
        (403, "revoked") => RelayError::Revoked,
        (413, "over-limit") => match rest {
            b"bytes" => RelayError::Full(Limit::Bytes),
            b"computers" => RelayError::Full(Limit::Computers),
            b"request" => RelayError::Full(Limit::Request),
            _ => RelayError::Refused {
                status,
                code: code.into(),
            },
        },
        (409, "author-head") => RelayError::AuthorHead(rest.to_vec()),
        (409, "membership-head") => RelayError::MembershipHead,
        (412, "stale-epoch") => RelayError::StaleEpoch,
        (410, "deleted") => RelayError::Deleted,
        _ if (400..600).contains(&status)
            && !code.is_empty()
            && code.chars().all(|c| c.is_ascii_lowercase() || c == '-') =>
        {
            RelayError::Refused {
                status,
                code: code.into(),
            }
        }
        _ => RelayError::Offline,
    }
}

/// One entry as the relay holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub receipt: u64,
    pub received_at: u64,
    pub entry: Entry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The page was cut: ask again after the last receipt.
    pub more: bool,
    /// When the space is due to be released (Unix milliseconds), if it is.
    pub release: Option<u64>,
    pub entries: Vec<Received>,
}

/// One row of the approval exchange, as `GET /join/{n}` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRow {
    pub n: i64,
    /// The key that posted the commitment, as the relay saw it sign.
    pub computer: Key,
    pub commitment: Vec<u8>,
    pub committed_at: u64,
    pub challenge: Option<Vec<u8>>,
    pub challenged_at: Option<u64>,
    pub reveal: Option<Vec<u8>>,
    pub done: Option<Vec<u8>>,
    pub refused: bool,
    pub expired: bool,
}

#[derive(Clone)]
pub struct Relay {
    url: String,
    workspace: WorkspaceId,
    ticket: String,
    key: SigningKey,
    clock: Arc<dyn Clock>,
    client: Client,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn bytes(v: &Value, field: &str) -> Result<Vec<u8>> {
    let s = v[field].as_str().ok_or(RelayError::Offline)?;
    B64.decode(s).map_err(|_| RelayError::Offline)
}

fn optional(v: &Value, field: &str) -> Result<Option<Vec<u8>>> {
    match &v[field] {
        Value::Null => Ok(None),
        _ => bytes(v, field).map(Some),
    }
}

fn number(v: &Value, field: &str) -> Result<u64> {
    v[field].as_u64().ok_or(RelayError::Offline)
}

impl Relay {
    pub fn new(
        url: &str,
        workspace: WorkspaceId,
        ticket: String,
        key: SigningKey,
        clock: Arc<dyn Clock>,
    ) -> Relay {
        Relay {
            url: url.trim_end_matches('/').into(),
            workspace,
            ticket,
            key,
            clock,
            client: Client::builder()
                .timeout(TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("a client with a timeout builds"),
        }
    }

    pub fn workspace(&self) -> WorkspaceId {
        self.workspace
    }

    pub fn computer(&self) -> Key {
        Key(self.key.verifying_key().to_bytes())
    }

    pub fn now_ms(&self) -> u64 {
        u64::try_from(self.clock.now().as_millisecond()).unwrap_or(0)
    }

    pub fn set_ticket(&mut self, ticket: String) {
        self.ticket = ticket;
    }

    fn send(&self, method: Method, suffix: &str, body: Vec<u8>) -> Result<Vec<u8>> {
        let path = format!("/v1/w/{}{suffix}", hex(&self.workspace.0));
        let auth = request::sign(&self.key, method.as_str(), &path, &body, self.now_ms());
        let r = self
            .client
            .request(method, format!("{}{path}", self.url))
            .header("brain-ticket", &self.ticket)
            .header("brain-auth", auth)
            .body(body)
            .send()
            .map_err(|_| RelayError::Offline)?;
        let status = r.status().as_u16();
        let body = r.bytes().map_err(|_| RelayError::Offline)?;
        if (200..300).contains(&status) {
            Ok(body.to_vec())
        } else {
            Err(refusal(status, &body))
        }
    }

    fn json(&self, method: Method, suffix: &str, body: Vec<u8>) -> Result<Value> {
        serde_json::from_slice(&self.send(method, suffix, body)?).map_err(|_| RelayError::Offline)
    }

    /// Makes the space with its genesis entry.
    pub fn create(&self, genesis: &Entry) -> Result<()> {
        self.send(Method::PUT, "", genesis.to_bytes()).map(|_| ())
    }

    /// Sends entries; the relay takes the whole batch or none of it.
    pub fn post_entries(&self, entries: &[Entry]) -> Result<()> {
        let list: Vec<String> = entries.iter().map(|e| B64.encode(e.to_bytes())).collect();
        let body = serde_json::to_vec(&json!({ "entries": list })).expect("json serialises");
        self.send(Method::POST, "/entries", body).map(|_| ())
    }

    /// Everything the relay numbered after `after`, a page at a time.
    pub fn entries(&self, after: u64) -> Result<Page> {
        let v = self.json(Method::GET, &format!("/entries?after={after}"), Vec::new())?;
        let entries = v["entries"]
            .as_array()
            .ok_or(RelayError::Offline)?
            .iter()
            .map(|e| {
                Ok(Received {
                    receipt: number(e, "receipt")?,
                    received_at: number(e, "received_at")?,
                    entry: Entry::from_bytes(&bytes(e, "entry")?)
                        .map_err(|_| RelayError::Offline)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page {
            more: v["more"].as_bool().unwrap_or(false),
            release: v["release"].as_u64(),
            entries,
        })
    }

    /// Posts a join commitment; the request's number.
    pub fn join_post(&self, commitment: &[u8]) -> Result<i64> {
        let v = self.json(Method::POST, "/join", commitment.to_vec())?;
        v["n"].as_i64().ok_or(RelayError::Offline)
    }

    /// The open join requests, for a member.
    pub fn joins(&self) -> Result<Vec<JoinRow>> {
        let v = self.json(Method::GET, "/join", Vec::new())?;
        v["joins"]
            .as_array()
            .ok_or(RelayError::Offline)?
            .iter()
            .map(row)
            .collect()
    }

    pub fn join_get(&self, n: i64) -> Result<JoinRow> {
        row(&self.json(Method::GET, &format!("/join/{n}"), Vec::new())?)
    }

    pub fn join_challenge(&self, n: i64, message: &[u8]) -> Result<()> {
        self.send(
            Method::POST,
            &format!("/join/{n}/challenge"),
            message.to_vec(),
        )
        .map(|_| ())
    }

    pub fn join_reveal(&self, n: i64, message: &[u8]) -> Result<()> {
        self.send(Method::POST, &format!("/join/{n}/reveal"), message.to_vec())
            .map(|_| ())
    }

    pub fn join_done(&self, n: i64, message: &[u8]) -> Result<()> {
        self.send(Method::POST, &format!("/join/{n}/done"), message.to_vec())
            .map(|_| ())
    }

    pub fn join_refuse(&self, n: i64) -> Result<()> {
        self.send(Method::DELETE, &format!("/join/{n}"), Vec::new())
            .map(|_| ())
    }
}

fn row(v: &Value) -> Result<JoinRow> {
    let computer: [u8; 32] = v["computer"]
        .as_str()
        .filter(|s| s.len() == 64 && s.is_ascii())
        .and_then(|s| {
            let mut out = [0u8; 32];
            for (i, o) in out.iter_mut().enumerate() {
                *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
            }
            Some(out)
        })
        .ok_or(RelayError::Offline)?;
    Ok(JoinRow {
        n: v["n"].as_i64().ok_or(RelayError::Offline)?,
        computer: Key(computer),
        commitment: bytes(v, "commitment")?,
        committed_at: number(v, "committed_at")?,
        challenge: optional(v, "challenge")?,
        challenged_at: v["challenged_at"].as_u64(),
        reveal: optional(v, "reveal")?,
        done: optional(v, "done")?,
        refused: v["refused"].as_bool().unwrap_or(false),
        expired: v["expired"].as_bool().unwrap_or(false),
    })
}
