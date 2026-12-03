//! What the account service signs and the relay checks: which space a computer may use, and how
//! much. The text form is base64url of its JSON, a dot, and base64url of the signature.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::{Key, Refused, WorkspaceId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    #[serde(with = "id")]
    pub workspace: WorkspaceId,
    pub computer: Key,
    pub max_bytes: u64,
    pub max_computers: u16,
    /// Unix seconds.
    pub expires: u64,
}

mod id {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::WorkspaceId;

    pub fn serialize<S: Serializer>(w: &WorkspaceId, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&w.0.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WorkspaceId, D::Error> {
        let t = String::deserialize(d)?;
        if t.len() != 32 || !t.is_ascii() {
            return Err(serde::de::Error::custom("not a workspace id"));
        }
        let mut out = [0u8; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = u8::from_str_radix(&t[2 * i..2 * i + 2], 16).map_err(serde::de::Error::custom)?;
        }
        Ok(WorkspaceId(out))
    }
}

fn signed(json: &[u8]) -> Vec<u8> {
    let mut m = b"brain ticket v1".to_vec();
    m.extend_from_slice(json);
    m
}

pub fn sign(key: &SigningKey, t: &Ticket) -> String {
    let json = serde_json::to_vec(t).expect("a ticket serialises");
    let sig = key.sign(&signed(&json));
    format!("{}.{}", B64.encode(&json), B64.encode(sig.to_bytes()))
}

/// The ticket, when `trusted` signed it and `now` (Unix seconds) is before its expiry.
pub fn verify(text: &str, trusted: &VerifyingKey, now: u64) -> Result<Ticket, Refused> {
    let (json, sig) = text.split_once('.').ok_or(Refused::BadTicket)?;
    let json = B64.decode(json).map_err(|_| Refused::BadTicket)?;
    let sig = B64.decode(sig).map_err(|_| Refused::BadTicket)?;
    let sig = Signature::from_slice(&sig).map_err(|_| Refused::BadTicket)?;
    trusted
        .verify_strict(&signed(&json), &sig)
        .map_err(|_| Refused::BadTicket)?;
    let t: Ticket = serde_json::from_slice(&json).map_err(|_| Refused::BadTicket)?;
    if now > t.expires {
        return Err(Refused::TicketExpired);
    }
    Ok(t)
}
