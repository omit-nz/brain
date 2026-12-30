//! Making a team. Nothing here asks the person: the caller has had its yes before it calls.
//!
//! An input that names nothing usable (a ticket that does not read, an empty relay) is
//! `SyncError::Refused(400)` before any request is sent.

use brain_seal::codes::{RecoveryCode, check_name, computer_name};
use brain_seal::{
    Canonical, Clear, Device, DeviceSeed, EpochKey, Listing, Op, Payload, Position, Sealed,
    SignedOp, Team, TeamOp, seal_payload,
};
use brain_wire::{AccessWrite, Commit, Entry, Head, Id, Listed, Page, SUITE, Ticket};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{self, MOST, Relay, SyncError, position};
use crate::state::State;
use crate::transport::Transport;

/// The name the recovery kit's computer has in the team log.
const KIT_NAME: &str = "recovery-kit";
const BAD_INPUT: SyncError = SyncError::Refused(400);

/// A team made on this computer and not yet sent: its seed, its recovery kit and its first entry.
/// Nothing leaves the computer until `commit`. No `Debug`: it holds the seed and the kit.
pub struct Founding {
    seed: DeviceSeed,
    org: Id,
    relay: String,
    ticket: Zeroizing<String>,
    genesis: Entry,
    listed: Vec<Listed>,
    kit: Zeroizing<String>,
}

/// A new random id.
fn random_id() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system has randomness");
    id
}

fn device(seed: &DeviceSeed, org: Id, computer: String) -> Device {
    Device {
        id: random_id(),
        computer,
        identity: seed.identity(org.0).public(),
        wrap: seed.wrap_key(org.0).1,
        access: seed.access(org.0).verifying_key().to_bytes(),
    }
}

/// The first entry of a log: `op`, signed by `by`, sealed under `key` and framed by `access`.
fn first_entry(
    org: Id,
    log: Id,
    access: &SigningKey,
    key: &EpochKey,
    clear: Clear,
    sign: impl FnOnce(&Position, &Clear) -> SignedOp,
) -> Entry {
    let mut entry = Entry {
        suite: SUITE,
        org,
        log,
        seq: 1,
        prev: [0; 32],
        epoch: 1,
        author: access.verifying_key().to_bytes(),
        blobs: Vec::new(),
        payload: Vec::new(),
        signature: [0; 64],
    };
    let signed = sign(&position(&entry), &clear);
    let plain = Sealed::Op(signed).to_bytes();
    entry.payload = Payload {
        sealed: seal_payload(key, &entry.header_bytes(), &plain),
        clear,
    }
    .to_bytes();
    entry.sign(access);
    entry
}

/// The relay's list for a log's first commit, which removes no one yet.
fn first_list(list: Vec<Listing>) -> Result<Vec<Listed>, SyncError> {
    log::listed(list, |_| None)
}

/// Sends a log's first commit and keeps it as read: the entry, the head and the cursor past it.
fn send_first(
    state: &State,
    relay: &Relay<'_>,
    entry: Entry,
    keys: Vec<Listed>,
) -> Result<(), SyncError> {
    let head = Head {
        seq: entry.seq,
        hash: entry.hash(),
    };
    let commit = Commit {
        entries: vec![entry.clone()],
        access: Some(AccessWrite {
            replaces: 0,
            epoch: 1,
            keys,
        }),
    };
    if let Err(error) = relay.tell("entries", &commit) {
        // Only the reply may be lost: the entry is read back before this is called a failure.
        match landed(relay, &entry) {
            Some(true) => {}
            Some(false) => return Err(error),
            // Nothing says whether the team is there.
            None => return Err(SyncError::Offline),
        }
    }
    if !state.put_control(&entry).map_err(store)? {
        return Err(SyncError::Forked);
    }
    state.raise_high_water(relay.log, head).map_err(store)?;
    state.set_cursor(relay.log, head.seq).map_err(store)
}

/// Whether the relay serves `entry` as the first of its log. None where it could not say.
fn landed(relay: &Relay<'_>, entry: &Entry) -> Option<bool> {
    let page: Result<Page, _> = relay.get("entries?after=0");
    match page {
        Ok(page) => Some(
            page.entries
                .first()
                .is_some_and(|e| e.hash() == entry.hash()),
        ),
        Err(SyncError::Offline | SyncError::Refused(429 | 500..)) => None,
        Err(_) => Some(false),
    }
}

fn store(error: anyhow::Error) -> SyncError {
    SyncError::Store(format!("{error:#}"))
}

/// Makes a team: a new seed, a recovery kit and the team log's first entry, all on this computer.
/// `computer` is this computer's name and `person` the creator's, both as the team will show them.
/// The organisation comes from the ticket, read but not verified, as only the relay can verify it.
pub fn found(
    relay: &str,
    ticket: &str,
    computer: &str,
    person: &str,
) -> Result<Founding, SyncError> {
    let org = Ticket::org_unverified(ticket).map_err(|_| BAD_INPUT)?;
    check_name(person).map_err(|_| BAD_INPUT)?;
    if relay.is_empty() {
        return Err(BAD_INPUT);
    }
    let seed = DeviceSeed::random();
    let kit_seed = DeviceSeed::random();
    let first = device(&seed, org, computer_name(computer, &[]));
    let recovery = device(&kit_seed, org, KIT_NAME.into());
    let key = EpochKey::random();
    let by = first.id;
    let op = Op::Team(TeamOp::Genesis {
        person: random_id(),
        name: person.into(),
        recovery,
        first,
    });
    let to = log::recipients(&op, None, None)?;
    let clear = Clear::new(org.0, org.0, 1, &key, None, &to).map_err(|_| BAD_INPUT)?;
    let identity = seed.identity(org.0);
    let access = seed.access(org.0);
    let mut signed = None;
    let genesis = first_entry(org, org, &access, &key, clear, |at, clear| {
        let op = SignedOp::new(op, by, &identity, at, clear);
        signed = Some((op.clone(), clear.clone()));
        op
    });
    let (op, clear) = signed.expect("the entry was signed");
    // Judged as every reader will judge it, before anything is shown.
    let team = Team::from_genesis(
        &op,
        &position(&genesis),
        &clear,
        genesis.hash(),
        genesis.author,
    )
    .map_err(|_| BAD_INPUT)?;
    let kit = RecoveryCode {
        seed: kit_seed,
        org: org.0,
        genesis: genesis.hash(),
        relay: relay.into(),
        ticket: ticket.into(),
    };
    Ok(Founding {
        seed,
        org,
        relay: relay.into(),
        ticket: Zeroizing::new(ticket.into()),
        listed: first_list(team.access_list())?,
        genesis,
        kit: kit.to_text(),
    })
}

impl Founding {
    /// The recovery kit as the person copies it down. It is written nowhere.
    pub fn kit(&self) -> &str {
        &self.kit
    }

    /// This computer's keys of the team. The caller sets `Keys::machine` from the system,
    /// which this crate does not read.
    pub fn keys(&self) -> Keys {
        Keys {
            inviter: self.seed.identity(self.org.0).public().hash(),
            seed: DeviceSeed::from_bytes(&self.seed.to_bytes()),
            org: self.org,
            genesis: self.genesis.hash(),
            machine: [0; 32],
            relay: self.relay.clone(),
        }
    }

    /// Sends the team log's first commit, and may be called again after a failure. The caller
    /// saves `keys` and the ticket before this, so that no team is left whose seed was lost.
    pub fn commit(&self, transport: &dyn Transport, state: &State) -> Result<(), SyncError> {
        let access = Access {
            key: self.seed.access(self.org.0),
            ticket: self.ticket.to_string(),
        };
        let relay = Relay {
            transport,
            access: &access,
            org: self.org,
            log: self.org,
            most: MOST,
        };
        send_first(state, &relay, self.genesis.clone(), self.listed.clone())
    }
}
