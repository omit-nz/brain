//! Every request and reply body, spelled once. What is sealed is opaque here.

use ed25519_dalek::{Signer, SigningKey};

use crate::{Entry, Head, Id, MOST_RECEIPT_BYTES, Reader, Refused, Right, Wire};

const SOCKET_DOMAIN: &[u8] = b"brain socket v1";
const OWNERS_DOMAIN: &[u8] = b"brain owners v1";

record! {
    /// One key of a log's access list.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Listed {
        pub key: [u8; 32],
        pub right: Right,
        pub not_after: Option<u64>,
    }
}

record! {
    /// The whole access list, replacing the version it names.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AccessWrite {
        pub replaces: u64,
        pub epoch: u32,
        pub keys: Vec<Listed>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Commit {
        pub entries: Vec<Entry>,
        pub access: Option<AccessWrite>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AccessState {
        pub version: u64,
        pub epoch: u32,
        pub keys: Vec<Listed>,
        /// Of the last `Owners` the team object took, 0 before the first.
        pub number: u64,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Page {
        pub entries: Vec<Entry>,
        pub more: bool,
    }
}

record! {
    /// The body of a 409 to a commit: where the log and its access list are now. Every other
    /// refusal's body is a `Code`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Conflicted {
        pub head: Head,
        pub version: u64,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Blobs {
        pub blobs: Vec<Vec<u8>>,
    }
}

record! {
    /// The reply to an upload of blobs.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Stored {
        pub hashes: Vec<[u8; 32]>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Want {
        pub hashes: Vec<[u8; 32]>,
    }
}

record! {
    /// The blobs sent, and the hashes of those that were not.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Got {
        pub blobs: Vec<Vec<u8>>,
        pub omitted: Vec<[u8; 32]>,
    }
}

/// What the team object pushes down a socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMsg {
    Challenge([u8; 32]),
    Heads(Vec<(Id, Head)>),
    Head(Id, Head),
    /// The team log's recovery. A started one moves no head, so it is pushed on its own.
    Recovery(RecoveryState),
}

impl Wire for ServerMsg {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            ServerMsg::Challenge(challenge) => {
                out.push(0);
                challenge.put(out);
            }
            ServerMsg::Heads(heads) => {
                out.push(1);
                heads.put(out);
            }
            ServerMsg::Head(log, head) => {
                out.push(2);
                log.put(out);
                head.put(out);
            }
            ServerMsg::Recovery(state) => {
                out.push(3);
                state.put(out);
            }
        }
    }

    fn take(r: &mut Reader<'_>) -> Result<ServerMsg, Refused> {
        Ok(match u8::take(r)? {
            0 => ServerMsg::Challenge(Wire::take(r)?),
            1 => ServerMsg::Heads(Wire::take(r)?),
            2 => ServerMsg::Head(Wire::take(r)?, Wire::take(r)?),
            3 => ServerMsg::Recovery(Wire::take(r)?),
            _ => return Err(Refused::Malformed),
        })
    }
}

record! {
    /// A computer's answer to a socket's challenge.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Prove {
        pub key: [u8; 32],
        pub signature: [u8; 64],
    }
}

fn answer(challenge: [u8; 32]) -> Vec<u8> {
    let mut out = Vec::new();
    SOCKET_DOMAIN.to_vec().put(&mut out);
    challenge.put(&mut out);
    out
}

impl Prove {
    pub fn sign(key: &SigningKey, challenge: [u8; 32]) -> Prove {
        Prove {
            key: key.verifying_key().to_bytes(),
            signature: key.sign(&answer(challenge)).to_bytes(),
        }
    }

    pub fn verify(&self, challenge: [u8; 32]) -> Result<(), Refused> {
        crate::verify_raw(&self.key, &answer(challenge), &self.signature)
    }
}

record! {
    /// What a log tells the team object: its head, and which keys may read it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Report {
        pub log: Id,
        pub head: Head,
        pub access_version: u64,
        pub readers: Vec<Listed>,
    }
}

record! {
    /// What the team object tells a log when a key leaves the team, or with `restore` when it is
    /// listed again. `version` is the team log's access version: a log ignores one older than the
    /// last it applied for the key.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Cut {
        pub key: [u8; 32],
        pub restore: bool,
        pub version: u64,
    }
}

/// A removed computer's sealed receipt, at most `MOST_RECEIPT_BYTES`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptBody {
    pub sealed: Vec<u8>,
}

impl Wire for ReceiptBody {
    fn put(&self, out: &mut Vec<u8>) {
        self.sealed.put(out);
    }

    fn take(r: &mut Reader<'_>) -> Result<ReceiptBody, Refused> {
        let n = u32::take(r)? as usize;
        if n > MOST_RECEIPT_BYTES {
            return Err(Refused::TooLarge);
        }
        let sealed = u8::take_items(r, n)?;
        Ok(ReceiptBody { sealed })
    }
}

record! {
    /// A removed key, the last entry it may read and a time on the relay's clock.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeyAt {
        pub key: [u8; 32],
        pub until_seq: u64,
        pub at_ms: u64,
    }
}

record! {
    /// Each receipt with when it arrived; each removal with when the relay recorded it; and each
    /// removed key with when the relay first refused it. Times are in milliseconds on the relay's
    /// clock.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Receipts {
        /// `(arrived_ms, receipt)`.
        pub receipts: Vec<(u64, ReceiptBody)>,
        pub removed: Vec<KeyAt>,
        pub first_refused: Vec<KeyAt>,
    }
}

record! {
    /// The entries `first` to `last` came in one commit with an access list, at `at_ms` on the
    /// relay's clock.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Arrival {
        pub first: u64,
        pub last: u64,
        pub at_ms: u64,
    }
}

record! {
    /// `GET /arrivals`: in log order. With `more`, the rest is asked for after the last `last`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Arrivals {
        pub arrivals: Vec<Arrival>,
        pub more: bool,
    }
}

record! {
    /// A computer asking to join: its commitment to what it will reveal, and the one-use key the
    /// challenge is sealed to, which the commitment covers.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinRequest {
        pub commitment: [u8; 32],
        pub reply: Vec<u8>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinChallenge {
        pub sealed: Vec<u8>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinReveal {
        pub sealed: Vec<u8>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinWelcome {
        pub sealed: Vec<u8>,
    }
}

record! {
    /// The new computer's proof that the finish code was typed right. The approver checks it;
    /// empty, or anything that does not check, is not finished.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinDone {
        pub proof: Vec<u8>,
    }
}

/// A body with no bytes: the request's path says it all.
macro_rules! empty {
    ($(#[$meta:meta])* pub struct $name:ident;) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name;

        impl Wire for $name {
            fn put(&self, _: &mut Vec<u8>) {}

            fn take(_: &mut Reader<'_>) -> Result<$name, Refused> {
                Ok($name)
            }
        }
    };
}

empty! {
    /// An approver ending a request.
    pub struct JoinRefuse;
}

record! {
    /// The number the relay gave a join request.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinOpened {
        pub n: u64,
    }
}

record! {
    /// A challenge as the relay took it: the key that sent it and when.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Challenged {
        pub by: [u8; 32],
        pub at_ms: u64,
        pub challenge: JoinChallenge,
    }
}

record! {
    /// One join request as the relay holds it, with the key that opened it. The times are the
    /// relay's own.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct JoinState {
        pub n: u64,
        pub key: [u8; 32],
        pub request: JoinRequest,
        pub opened_ms: u64,
        /// At this time the request has ended.
        pub expires_ms: u64,
        pub refused: bool,
        pub challenged: Option<Challenged>,
        pub reveal: Option<JoinReveal>,
        pub welcome: Option<JoinWelcome>,
        pub done: Option<JoinDone>,
    }
}

record! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Joins {
        pub open: Vec<JoinState>,
    }
}

tagged! {
    /// What a recovery key asks of a recovery. Its release is an `Owners` once the delay is over.
    pub enum RecoveryAct {
        Started = 0,
    }
}

record! {
    /// Whether a recovery waits: when the relay will first take its release, by its own clock.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RecoveryState {
        pub release_ms: Option<u64>,
        /// Of the last `Owners` the team object took, which a new computer cannot otherwise learn.
        pub number: u64,
    }
}

record! {
    /// `POST /owners`: which keys are `Admin` and which one is `Recover` on the team log, and through
    /// it on every folder log. `number` is one above the last one taken and `at_ms` is on the
    /// relay's clock, so a signature is used once.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Owners {
        pub number: u64,
        pub admins: Vec<[u8; 32]>,
        pub recovery: [u8; 32],
        pub at_ms: u64,
        /// By the access key listed as `Recover` when it is sent, not the one it sets.
        pub kit_signature: [u8; 64],
    }
}

impl Owners {
    /// The body with `kit_signature` made by `kit` over the other fields, whatever it held.
    pub fn sign(self, kit: &SigningKey, org: Id) -> Owners {
        let kit_signature = kit.sign(&self.message(org)).to_bytes();
        Owners {
            kit_signature,
            ..self
        }
    }

    pub fn verify(&self, kit: &[u8; 32], org: Id) -> Result<(), Refused> {
        crate::verify_raw(kit, &self.message(org), &self.kit_signature)
    }

    fn message(&self, org: Id) -> Vec<u8> {
        let mut out = Vec::new();
        OWNERS_DOMAIN.to_vec().put(&mut out);
        org.put(&mut out);
        self.number.put(&mut out);
        self.admins.put(&mut out);
        self.recovery.put(&mut out);
        self.at_ms.put(&mut out);
        out
    }
}

record! {
    /// What the team object tells a folder object: the keys that are `Admin` and `Recover` on the
    /// team log. `number` is of the last `Owners` it took and `version` is the team log's access
    /// version: a folder ignores one older in either than what it holds.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TeamKeys {
        pub number: u64,
        pub version: u64,
        pub admins: Vec<[u8; 32]>,
        pub recovery: [u8; 32],
    }
}
