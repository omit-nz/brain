//! One log at the relay: each request signed with the access key, and each answer that is not a
//! success turned into the error a caller acts on.

use brain_platform::clock::{Clock, SystemClock};
use brain_wire::{Code, Id, Method, Request, SIGNATURE_HEADER, TICKET_HEADER, Wire, sign_request};

use super::SyncError;
use crate::keys::Access;
use crate::transport::Transport;

/// How many requests for blobs run side by side, going up and coming down.
pub(super) const PARALLEL: usize = 20;

/// The most one pull holds. The relay is not trusted to say a log has ended, nor a teammate to
/// write little.
#[derive(Debug, Clone, Copy)]
pub struct Most {
    /// Entries read in one batch, and the bytes of their payloads and blob lists.
    pub entries: usize,
    pub bytes: usize,
    /// Bytes of files fetched. The last request may go past it.
    pub bodies: usize,
    /// Entries, and the bytes of their payloads, that a computer a log does not list holds while
    /// it reads on to find what lists it.
    pub carried_entries: usize,
    pub carried_bytes: usize,
}

impl Most {
    /// Whether a batch of so many entries and bytes takes no further one.
    pub(super) fn is_full(&self, entries: usize, bytes: usize) -> bool {
        entries >= self.entries || bytes >= self.bytes
    }
}

pub const MOST: Most = Most {
    entries: 100_000,
    bytes: 256 * 1024 * 1024,
    bodies: 128 * 1024 * 1024,
    carried_entries: 100_000,
    carried_bytes: 256 * 1024 * 1024,
};

pub(crate) struct Relay<'a> {
    pub transport: &'a dyn Transport,
    pub access: &'a Access,
    pub org: Id,
    pub log: Id,
    pub most: Most,
}

/// This computer's time in milliseconds, which signs a request and dates a batch.
pub(crate) fn now_ms() -> u64 {
    u64::try_from(SystemClock.now().as_millisecond()).unwrap_or(0)
}

impl Relay<'_> {
    pub fn get<T: Wire>(&self, what: &str) -> Result<T, SyncError> {
        self.send(Method::Get, what, Vec::new())
    }

    pub fn post<T: Wire>(&self, what: &str, body: &impl Wire) -> Result<T, SyncError> {
        let reply = self.send_raw(Method::Post, what, body.to_bytes())?;
        read(&reply)
    }

    /// A post whose reply says nothing a caller reads.
    pub fn tell(&self, what: &str, body: &impl Wire) -> Result<(), SyncError> {
        self.send_raw(Method::Post, what, body.to_bytes()).map(drop)
    }

    fn send<T: Wire>(&self, method: Method, what: &str, body: Vec<u8>) -> Result<T, SyncError> {
        read(&self.send_raw(method, what, body)?)
    }

    fn send_raw(&self, method: Method, what: &str, body: Vec<u8>) -> Result<Vec<u8>, SyncError> {
        let mut request = Request {
            method,
            path: format!("/v1/o/{}/l/{}/{what}", self.org.hex(), self.log.hex()),
            headers: Vec::new(),
            body,
        };
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).expect("the system has randomness");
        let signature = sign_request(&self.access.key, &request, now_ms(), nonce);
        request.headers = vec![
            (SIGNATURE_HEADER.to_string(), signature),
            (TICKET_HEADER.to_string(), self.access.ticket.clone()),
        ];
        let reply = self
            .transport
            .send(request)
            .map_err(|_| SyncError::Offline)?;
        match reply.status {
            200..=299 => Ok(reply.body),
            401 => Err(match Code::from_bytes(&reply.body) {
                Ok(Code::Clock) => SyncError::ClockWrong,
                Ok(Code::Ticket) => SyncError::TicketExpired,
                _ => SyncError::Refused(401),
            }),
            409 => Err(SyncError::Conflict),
            500..=599 => Err(SyncError::Offline),
            status => Err(SyncError::Refused(status)),
        }
    }
}

/// A success whose body does not read is a relay that does not speak this protocol.
fn read<T: Wire>(body: &[u8]) -> Result<T, SyncError> {
    T::from_bytes(body).map_err(|_| SyncError::Refused(400))
}
