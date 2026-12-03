//! What the relay and a computer both check, and neither of them decrypts: signed entries in
//! per-computer logs, the chain of membership that says who may write, tickets that say what a
//! computer may store, and signed requests. It links no cipher.

mod entry;
mod membership;
pub mod request;
pub mod ticket;

pub use entry::{
    Entry, Heads, Key, MEMBERSHIP, NOTE, REMOVAL, Receipts, WorkspaceId, clock_ahead, next_clock,
};
pub use membership::{Members, Membership, Op};
pub use ticket::Ticket;

/// Why an entry, a request or a ticket was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    NotMember,
    Removed,
    StaleEpoch,
    BadSignature,
    /// A signed request whose time is more than five minutes from the relay's own.
    StaleRequest,
    BadChain,
    ClockAhead,
    MembershipHead,
    StaleRemoval,
    TicketExpired,
    BadTicket,
}
