//! Adding a computer: the new computer commits, a member challenges, the new computer reveals,
//! the two people type each other's codes, and the new computer says whether it finished. The
//! relay only carries the messages and keeps their order; only the typed codes check them. This
//! module sends nothing but the exchange: no entry is posted or fetched, so a new computer pulls
//! nothing before its finish code, and adding it to the membership is the caller's, after
//! `Challenged::approve`.
//!
//! Messages: the commitment is `codes::commit`; the challenge is the reply key and the approver's
//! number; the reveal is the keys, number and names sealed to the reply key; `done` is one byte.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::Key;
use serde_json::{Value, json};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::codes::{JoinCode, check_name, commit, computer_name, join_codes, reveal_matches};
use crate::crypto::{open_from, random, seal_to};
use crate::relay::{JoinRow, Relay, RelayError};

/// A request waits this long for a member to answer, and this long more once answered. The relay
/// enforces the same; each computer checks it too.
const UNANSWERED_MS: u64 = 30 * 60 * 1000;
const ANSWERED_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, PartialEq, Eq)]
pub enum JoinError {
    Relay(RelayError),
    /// A typed code was not the code.
    Wrong,
    /// The request ran out of time.
    Expired,
    /// A member said no, or a wrong code ended it.
    Refused,
    /// Another computer already answered this request.
    Taken,
    /// The reveal does not hold the keys the commitment named, or not the key that signed.
    Swapped,
    /// A message that is not the format.
    Malformed,
    /// A name that is not a clean computer name, or an old person's name that is not a clean one.
    BadName,
    /// Asked before the other side had spoken.
    Early,
}

impl fmt::Display for JoinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            JoinError::Relay(e) => return fmt::Display::fmt(e, f),
            JoinError::Wrong => "that code is not the one",
            JoinError::Expired => "the request ran out of time",
            JoinError::Refused => "the request was refused",
            JoinError::Taken => "another computer already answered it",
            JoinError::Swapped => "the keys are not the ones that asked",
            JoinError::Malformed => "a message was not what was expected",
            JoinError::BadName => "a name is not one a space can hold",
            JoinError::Early => "the other computer has not answered yet",
        })
    }
}

impl std::error::Error for JoinError {}

impl From<RelayError> for JoinError {
    fn from(e: RelayError) -> JoinError {
        JoinError::Relay(e)
    }
}

type Result<T> = std::result::Result<T, JoinError>;

fn reveal_context(relay: &Relay, n: i64) -> Vec<u8> {
    let mut ctx = b"brain join reveal v1".to_vec();
    ctx.extend_from_slice(&relay.workspace().0);
    ctx.extend_from_slice(&n.to_be_bytes());
    ctx
}

fn valid_name(name: &str) -> bool {
    computer_name(name, &[]) == name
}

fn check_names(name: &str, old_me: Option<&str>) -> Result<()> {
    if !valid_name(name) || old_me.is_some_and(|m| check_name(m).is_err()) {
        return Err(JoinError::BadName);
    }
    Ok(())
}

/// A request that has ended is no longer a request.
fn live(row: &JoinRow) -> Result<()> {
    if row.refused {
        return Err(JoinError::Refused);
    }
    if row.expired {
        return Err(JoinError::Expired);
    }
    Ok(())
}

/// A request that ran out by this computer's own clock, whatever the relay says.
fn ran_out(row: &JoinRow, now: u64) -> bool {
    match row.challenged_at {
        Some(at) => now > at + ANSWERED_MS,
        None => now > row.committed_at + UNANSWERED_MS,
    }
}

/// The new computer's side.
pub struct Joining {
    relay: Relay,
    n: i64,
    wrap: PublicKey,
    name: String,
    old_me: Option<String>,
    nonce: [u8; 16],
    /// The approve code and the finish code, once the reveal is sent.
    codes: Option<(JoinCode, JoinCode)>,
}

impl Joining {
    /// Posts the commitment. `relay` is this computer's own key and ticket; `name` is the
    /// computer's name as the space will hold it, `old_me` the name this person went by here before.
    pub fn begin(
        relay: Relay,
        wrap: PublicKey,
        name: &str,
        old_me: Option<&str>,
    ) -> Result<Joining> {
        check_names(name, old_me)?;
        let nonce = random::<16>();
        let committed = commit(&relay.computer(), &wrap, name, &nonce);
        let n = relay.join_post(&committed)?;
        Ok(Joining {
            relay,
            n,
            wrap,
            name: name.into(),
            old_me: old_me.map(str::to_string),
            nonce,
            codes: None,
        })
    }

    /// The request's number on the relay.
    pub fn n(&self) -> i64 {
        self.n
    }

    /// One look at the request: `Some(code)` once a member has challenged and the reveal is
    /// sent, the code to show for the member to type; `None` while none has. Asked again after
    /// that, it gives the same code while the request lives and says so once it has ended.
    pub fn poll(&mut self) -> Result<Option<JoinCode>> {
        let row = self.relay.join_get(self.n)?;
        live(&row)?;
        if ran_out(&row, self.relay.now_ms()) {
            return Err(JoinError::Expired);
        }
        if let Some((approve, _)) = &self.codes {
            return Ok(Some(approve.clone()));
        }
        let Some(challenge) = row.challenge else {
            return Ok(None);
        };
        let challenge: [u8; 48] = challenge.try_into().map_err(|_| JoinError::Malformed)?;
        let (reply, nonce_approver) = (
            PublicKey::from(<[u8; 32]>::try_from(&challenge[..32]).expect("32 bytes")),
            <[u8; 16]>::try_from(&challenge[32..]).expect("16 bytes"),
        );
        let sign = self.relay.computer();
        let plain = json!({
            "sign": B64.encode(sign.0),
            "wrap": B64.encode(self.wrap.as_bytes()),
            "nonce": B64.encode(self.nonce),
            "name": self.name,
            "old_me": self.old_me,
        });
        let sealed = seal_to(
            &reply,
            &reveal_context(&self.relay, self.n),
            plain.to_string().as_bytes(),
        );
        self.relay.join_reveal(self.n, &sealed)?;
        let codes = join_codes(
            &self.relay.workspace(),
            &sign,
            &self.wrap,
            reply.as_bytes(),
            &self.nonce,
            &nonce_approver,
        );
        let approve = codes.0.clone();
        self.codes = Some(codes);
        Ok(Some(approve))
    }

    /// The person typed the code the approving computer shows. Either way the relay is told, so
    /// the approver can take the computer out again. A right code is the only thing that lets
    /// this computer pull or send.
    pub fn finish(&self, typed: &str) -> Result<()> {
        let (_, finish) = self.codes.as_ref().ok_or(JoinError::Early)?;
        let right = finish.matches(typed);
        // Nothing here may stop the person being told; a lost message is the approver's timeout.
        let _ = self.relay.join_done(self.n, &[u8::from(right)]);
        if right { Ok(()) } else { Err(JoinError::Wrong) }
    }
}

/// A request a member could answer. It carries no name: that arrives only after the member says
/// it is in front of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub n: i64,
    pub computer: Key,
    pub committed_at: u64,
}

/// The requests waiting for a member, oldest first.
pub fn waiting(relay: &Relay) -> Result<Vec<Waiting>> {
    let now = relay.now_ms();
    Ok(relay
        .joins()?
        .into_iter()
        .filter(|r| r.challenge.is_none() && !ran_out(r, now))
        .map(|r| Waiting {
            n: r.n,
            computer: r.computer,
            committed_at: r.committed_at,
        })
        .collect())
}

/// What the new computer revealed, checked against its commitment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revealed {
    pub sign: Key,
    pub wrap: PublicKey,
    pub name: String,
    pub old_me: Option<String>,
}

/// What a typed-right approval gives the caller: who to add, and the code to show them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    pub joiner: Revealed,
    pub finish: JoinCode,
}

impl fmt::Debug for Joining {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Joining")
            .field("n", &self.n)
            .finish_non_exhaustive()
    }
}

/// A member's side, once it has said it is in front of the computer.
pub struct Challenged {
    relay: Relay,
    n: i64,
    reply: StaticSecret,
    nonce: [u8; 16],
    challenged_at: u64,
    revealed: Option<(Revealed, JoinCode, JoinCode)>,
    ended: bool,
}

/// Answers a request with a number and a key to reply under; the relay takes one answer.
pub fn challenge(relay: &Relay, request: &Waiting) -> Result<Challenged> {
    let reply = StaticSecret::from(random::<32>());
    let nonce = random::<16>();
    let mut message = PublicKey::from(&reply).as_bytes().to_vec();
    message.extend_from_slice(&nonce);
    let challenged_at = relay.now_ms();
    match relay.join_challenge(request.n, &message) {
        Ok(()) => {}
        Err(e) if e.code() == Some("already-challenged") => return Err(JoinError::Taken),
        Err(e) => return Err(e.into()),
    }
    Ok(Challenged {
        relay: relay.clone(),
        n: request.n,
        reply,
        nonce,
        challenged_at,
        revealed: None,
        ended: false,
    })
}

impl fmt::Debug for Challenged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Challenged")
            .field("n", &self.n)
            .finish_non_exhaustive()
    }
}

impl Challenged {
    pub fn n(&self) -> i64 {
        self.n
    }

    /// One look for the reveal: the new computer's name and keys once it has sent them, `None`
    /// while it has not. A reveal that is not what the commitment named is `Swapped`.
    pub fn reveal(&mut self) -> Result<Option<&Revealed>> {
        if self.ended {
            return Err(JoinError::Refused);
        }
        if self.relay.now_ms() > self.challenged_at + ANSWERED_MS {
            return Err(JoinError::Expired);
        }
        let row = self.relay.join_get(self.n)?;
        live(&row)?;
        if self.revealed.is_none() {
            let Some(sealed) = row.reveal.as_deref() else {
                return Ok(None);
            };
            self.revealed = Some(self.open(sealed, &row)?);
        }
        Ok(self.revealed.as_ref().map(|(r, _, _)| r))
    }

    fn open(&self, sealed: &[u8], row: &JoinRow) -> Result<(Revealed, JoinCode, JoinCode)> {
        let plain = open_from(sealed, &self.reply, &reveal_context(&self.relay, self.n))
            .ok_or(JoinError::Swapped)?;
        let v: Value = serde_json::from_slice(&plain).map_err(|_| JoinError::Malformed)?;
        let field = |name: &str| -> Result<Vec<u8>> {
            B64.decode(v[name].as_str().ok_or(JoinError::Malformed)?)
                .map_err(|_| JoinError::Malformed)
        };
        let array = |name: &str| -> Result<[u8; 32]> {
            field(name)?.try_into().map_err(|_| JoinError::Malformed)
        };
        let sign = Key(array("sign")?);
        let wrap = PublicKey::from(array("wrap")?);
        let nonce: [u8; 16] = field("nonce")?
            .try_into()
            .map_err(|_| JoinError::Malformed)?;
        let name = v["name"].as_str().ok_or(JoinError::Malformed)?.to_string();
        let old_me = v["old_me"].as_str().map(str::to_string);
        check_names(&name, old_me.as_deref())?;
        let committed: [u8; 32] = row
            .commitment
            .clone()
            .try_into()
            .map_err(|_| JoinError::Swapped)?;
        if !reveal_matches(&committed, &sign, &wrap, &name, &nonce) || sign != row.computer {
            return Err(JoinError::Swapped);
        }
        let reply_pk = PublicKey::from(&self.reply);
        let (approve, finish) = join_codes(
            &self.relay.workspace(),
            &sign,
            &wrap,
            reply_pk.as_bytes(),
            &nonce,
            &self.nonce,
        );
        Ok((
            Revealed {
                sign,
                wrap,
                name,
                old_me,
            },
            approve,
            finish,
        ))
    }

    /// The person typed the code the new computer shows. A right one gives who to add and the
    /// code to show them; a wrong one ends the request, and nothing is added.
    pub fn approve(&mut self, typed: &str) -> Result<Approved> {
        self.reveal()?.ok_or(JoinError::Early)?;
        let (joiner, approve, finish) = self.revealed.clone().ok_or(JoinError::Early)?;
        if !approve.matches(typed) {
            // Ended here whether or not the relay hears it; unheard, its own clock ends it.
            self.ended = true;
            let _ = self.relay.join_refuse(self.n);
            return Err(JoinError::Wrong);
        }
        Ok(Approved { joiner, finish })
    }

    /// Says no without a code.
    pub fn refuse(&mut self) -> Result<()> {
        self.ended = true;
        self.relay.join_refuse(self.n).map_err(JoinError::from)
    }
}

/// What the added computer has said about the exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// Nothing yet.
    Waiting,
    Finished,
    /// It typed a wrong finish code: it is in a space that is not its own.
    NotFinished,
}

/// Reads what the added computer said, for the approver; it may be read after the request ran out.
pub fn finished(relay: &Relay, n: i64) -> Result<Finish> {
    Ok(match relay.join_get(n)?.done.as_deref() {
        None => Finish::Waiting,
        Some([1]) => Finish::Finished,
        Some(_) => Finish::NotFinished,
    })
}
