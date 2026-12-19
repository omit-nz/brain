//! What the front Worker checks before it makes or wakes any object: the ticket, against the
//! organisation in the path. The rate limit by address is the shell's own.

use ed25519_dalek::VerifyingKey;

use brain_wire::{Refused, Request, TICKET_HEADER, Ticket};

use crate::route::{Route, What};

/// Whether the request's ticket is one the account service signed for the path's organisation. A
/// genuine ticket past its end still reads the team log, opens the socket and posts a receipt, so
/// a computer whose tickets stopped can still learn it was removed; the access list admits it.
pub fn admit(
    req: &Request,
    route: &Route,
    ticket_key: &VerifyingKey,
    now_ms: u64,
) -> Result<(), Refused> {
    let mut found = req
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(TICKET_HEADER));
    let (Some((_, text)), None) = (found.next(), found.next()) else {
        return Err(Refused::BadTicket);
    };
    let ticket = Ticket::verify(text, ticket_key)?;
    if ticket.org != route.org {
        return Err(Refused::BadTicket);
    }
    let still_taken = match route.what {
        What::GetEntries => route.log == route.org,
        What::Socket | What::PostRemoved => true,
        _ => false,
    };
    if ticket.ended(now_ms) && !still_taken {
        return Err(Refused::TicketExpired);
    }
    Ok(())
}
