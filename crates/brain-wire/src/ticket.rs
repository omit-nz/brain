//! What the account service signs and the relay checks: an organisation may use it until a time.
//! The text is the ticket and its signature, each in unpadded base64url, with a dot between.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::{Id, Refused, Wire};

/// The header that carries a ticket; its name matches in any case.
pub const TICKET_HEADER: &str = "brain-ticket";

const DOMAIN: &[u8] = b"brain ticket v1";

record! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ticket {
        pub org: Id,
        /// Unix milliseconds; at this time the ticket has ended.
        pub not_after_ms: u64,
    }
}

fn message(ticket: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    DOMAIN.to_vec().put(&mut out);
    out.extend_from_slice(ticket);
    out
}

/// The ticket's bytes and its signature, each whole: a ticket cut short has neither.
fn parts(text: &str) -> Result<(Vec<u8>, Signature), Refused> {
    let (ticket, signature) = text.split_once('.').ok_or(Refused::BadTicket)?;
    let ticket = B64.decode(ticket).map_err(|_| Refused::BadTicket)?;
    let signature = B64.decode(signature).map_err(|_| Refused::BadTicket)?;
    let signature = Signature::from_slice(&signature).map_err(|_| Refused::BadTicket)?;
    Ok((ticket, signature))
}

impl Ticket {
    pub fn sign(&self, key: &SigningKey) -> String {
        let ticket = self.to_bytes();
        let signature = key.sign(&message(&ticket));
        format!(
            "{}.{}",
            B64.encode(ticket),
            B64.encode(signature.to_bytes())
        )
    }

    /// The ticket, when `trusted` signed it. Whether it has ended is the caller's to ask: an
    /// ended one may still read the team log.
    pub fn verify(text: &str, trusted: &VerifyingKey) -> Result<Ticket, Refused> {
        let (ticket, signature) = parts(text)?;
        trusted
            .verify_strict(&message(&ticket), &signature)
            .map_err(|_| Refused::BadTicket)?;
        Ticket::from_bytes(&ticket).map_err(|_| Refused::BadTicket)
    }

    pub fn ended(&self, now_ms: u64) -> bool {
        now_ms >= self.not_after_ms
    }

    /// The organisation a ticket names, for a client, which holds no ticket key. It proves
    /// nothing.
    pub fn org_unverified(text: &str) -> Result<Id, Refused> {
        let (ticket, _) = parts(text)?;
        Ticket::from_bytes(&ticket)
            .map(|t| t.org)
            .map_err(|_| Refused::BadTicket)
    }
}
