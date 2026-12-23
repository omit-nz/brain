//! What takes the recovery kit besides an owner's computer: taking an owner's computer out, taking
//! an owner's role, replacing the kit, and making an owner again of a computer the relay lowered.
//! The kit is typed once and held in memory for the whole pass. A pass cut short leaves the relay
//! right and some logs behind, and the same call made again finishes them.

use std::collections::BTreeSet;

use brain_seal::codes::RecoveryCode;
use brain_seal::{DeviceSeed, Op, Proposable, Role, Team, TeamOp};
use brain_wire::{AccessState, Id, Owners, Right};
use zeroize::Zeroizing;

use crate::keys::{Access, Keys};
use crate::log::{self, Relay, Roster, SyncError, now_ms};
use crate::remove::{Removal, commit};
use crate::team::{
    KIT_NAME, Party, device, folder_pass, note_kept, note_waiting, owner_computer, read_team,
};

/// How many times `/owners` is sent again after another took its number.
const TRIES: usize = 5;

const BAD_INPUT: SyncError = SyncError::Refused(400);
const NOT_ALLOWED: SyncError = SyncError::Refused(403);

/// A recovery kit as it was typed or made. No `Debug`: it holds the kit's seed.
pub struct Kit {
    pub(crate) keys: Keys,
    pub(crate) access: Access,
    text: Zeroizing<String>,
}

impl Kit {
    /// The kit a person typed, or why it is not one.
    pub fn parse(typed: &str) -> Result<Kit, SyncError> {
        let code = RecoveryCode::parse(typed).map_err(|_| BAD_INPUT)?;
        Ok(Kit::of(&code))
    }

    /// A new kit for the team of `keys`, which nothing lists yet.
    pub fn new(keys: &Keys, ticket: &str) -> Kit {
        Kit::of(&RecoveryCode {
            seed: DeviceSeed::random(),
            org: keys.org.0,
            genesis: keys.genesis,
            relay: keys.relay.clone(),
            ticket: ticket.into(),
        })
    }

    fn of(code: &RecoveryCode) -> Kit {
        let seed = DeviceSeed::from_bytes(&code.seed.to_bytes());
        Kit {
            access: Access {
                key: seed.access(code.org),
                ticket: code.ticket.clone(),
            },
            keys: Keys {
                seed,
                org: Id(code.org),
                genesis: code.genesis,
                inviter: [0; 32],
                machine: [0; 32],
                relay: code.relay.clone(),
            },
            text: code.to_text(),
        }
    }

    /// The kit as the person copies it down. It is written nowhere.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn org(&self) -> Id {
        self.keys.org
    }

    pub fn relay(&self) -> &str {
        &self.keys.relay
    }

    /// The ticket the kit was made with, which may have run out since.
    pub fn ticket(&self) -> &str {
        &self.access.ticket
    }

    /// Goes past the relay with `ticket` in place of the kit's own.
    pub fn use_ticket(&mut self, ticket: &str) {
        self.access.ticket = ticket.into();
    }

    /// What the kit presents to the relay.
    pub fn access(&self) -> &Access {
        &self.access
    }

    pub(crate) fn key(&self) -> [u8; 32] {
        self.keys.access_key()
    }
}

/// What an owner changes with the kit. With nothing in it, the change makes the relay's owners the
/// team log's again and finishes what an earlier one left.
#[derive(Default)]
pub struct Change<'a> {
    /// Computers taken out of the team, an owner's or a member's.
    pub remove: &'a [Id],
    /// Partners taken out of one folder each: the folder's log and the computer.
    pub revoke: &'a [(Id, Id)],
    /// People who stop being owners and go on as members, who keep every folder.
    pub demote: &'a [Id],
    /// The kit that takes over, kept and proved by the person before this is called.
    pub kit: Option<&'a Kit>,
}

/// Makes `change` with `kits`, the current one among them, and with it whatever an earlier change
/// left undone; one cut short while it replaced the kit takes both kits.
///
/// (1) The relay is told who the owners are and which kit is the team's: from there on a computer
/// left out writes nothing. (2) One commit to the team log makes the change and rotates its key.
/// (3) Each folder held here follows, in one commit each. A log that did not answer is `waiting`.
pub fn change(p: &Party<'_>, kits: &[&Kit], change: &Change<'_>) -> Result<Removal, SyncError> {
    let team = read_team(p)?;
    let mine = owner_computer(&team, p.keys).ok_or(NOT_ALLOWED)?;
    if change.remove.iter().any(|gone| gone.0 == mine) || is_demoted(&team, change, mine) {
        return Err(BAD_INPUT);
    }
    // Only a partner is taken out of a folder alone here: the team log says who else is in one.
    let computers = team.computers();
    let of_team = |device: Id| computers.iter().any(|c| c.device.id == device.0);
    if change.revoke.iter().any(|(_, device)| of_team(*device)) {
        return Err(BAD_INPUT);
    }
    let team_log = relay(p, p.keys.org);
    let listed: AccessState = team_log.get("access")?;
    let at_relay = listed.keys.iter().find(|l| l.right == Right::Recover);
    let at_relay = at_relay.ok_or(SyncError::Conflict)?.key;
    // A replacement cut short before the team log heard of it goes on.
    let begun = kits.iter().find(|kit| {
        let replaced = team.retired().iter().any(|d| d.access == at_relay);
        kit.key() == at_relay && team.kit().access != at_relay && !replaced
    });
    let next = change.kit.or(begun.copied());
    let kit = next.map_or(team.kit().access, Kit::key);

    p.state.set_waits_for_kit(p.keys.org, true).map_err(store)?;
    set_owners(p, kits, &owner_keys(&team, change), kit)?;

    let typed: Vec<&Keys> = kits.iter().map(|kit| &kit.keys).collect();
    heal(p, kits, p.keys.org)?;
    let next = next.map(|kit| device(&kit.keys.seed, p.keys.org, KIT_NAME.into()));
    let ops = |roster: &Roster| {
        let Roster::Team(team) = roster else {
            return Vec::new();
        };
        let listed = |id: &&Id| team.computers().iter().any(|c| c.device.id == id.0);
        let owner = |id: &&Id| role(team, id.0) == Some(Role::Owner);
        let removes = change.remove.iter().filter(listed);
        let removes = removes.map(|gone| Proposable::RemoveDevice { device: gone.0 });
        let demotes = change
            .demote
            .iter()
            .filter(owner)
            .map(|p| Proposable::SetRole {
                person: p.0,
                role: Role::Member,
            });
        let kit = next.iter().filter(|new| new.access != team.kit().access);
        let kit = kit.map(|new| Proposable::ReplaceRecovery {
            device: new.clone(),
        });
        // The kit last: each of the others takes the word of the one there is.
        removes
            .chain(demotes)
            .chain(kit)
            .map(|change| Op::Team(TeamOp::Change(change)))
            .collect()
    };
    let mut done = Removal {
        done: Vec::new(),
        waiting: Vec::new(),
    };
    if !commit(p, p.keys.org, &typed, &ops) {
        done.waiting.push(p.keys.org);
        return Ok(done);
    }
    p.state
        .set_waits_for_kit(p.keys.org, false)
        .map_err(store)?;
    done.done.push(p.keys.org);
    for log in p.state.logs().map_err(store)? {
        if log == p.keys.org {
            continue;
        }
        let of_log = change.revoke.iter().filter(|(of, _)| *of == log);
        let gone: Vec<_> = of_log.map(|(_, device)| device.0).collect();
        let passed = heal(p, kits, log).and_then(|()| folder_pass(p, log, &typed, &gone));
        let behind = note_waiting(p, log)?;
        match passed.is_ok() && !behind {
            true => done.done.push(log),
            false => done.waiting.push(log),
        }
    }
    // The change is made either way, and the next owner pass reads them back too.
    let _ = note_kept(p);
    Ok(done)
}

pub(crate) fn relay<'a>(p: &Party<'a>, log: Id) -> Relay<'a> {
    Relay {
        transport: p.transport,
        access: p.access,
        org: p.keys.org,
        log,
    }
}

pub(crate) fn store(error: anyhow::Error) -> SyncError {
    SyncError::Store(format!("{error:#}"))
}

pub(crate) fn role(team: &Team, person: brain_seal::Id) -> Option<Role> {
    let people = team.people();
    people.iter().find(|p| p.id == person).map(|p| p.role)
}

fn is_demoted(team: &Team, change: &Change<'_>, device: brain_seal::Id) -> bool {
    let computers = team.computers();
    let found = computers.iter().find(|c| c.device.id == device);
    found.is_some_and(|c| change.demote.iter().any(|person| person.0 == c.person))
}

/// The access key of every confirmed computer of an owner that `change` leaves.
fn owner_keys(team: &Team, change: &Change<'_>) -> BTreeSet<[u8; 32]> {
    let stays = |c: &brain_seal::Computer| {
        c.confirmed
            && role(team, c.person) == Some(Role::Owner)
            && !change.demote.iter().any(|person| person.0 == c.person)
            && !change.remove.iter().any(|gone| gone.0 == c.device.id)
    };
    let computers = team.computers().into_iter();
    computers.filter(stays).map(|c| c.device.access).collect()
}

/// Tells the relay that `admins` and `kit` are the team's, unless it says so already. The kit it
/// lists now must be among `kits`.
fn set_owners(
    p: &Party<'_>,
    kits: &[&Kit],
    admins: &BTreeSet<[u8; 32]>,
    kit: [u8; 32],
) -> Result<(), SyncError> {
    let relay = relay(p, p.keys.org);
    let mut tries = 0;
    loop {
        let listed: AccessState = relay.get("access")?;
        let of = |right| listed.keys.iter().filter(move |l| l.right == right);
        let now = of(Right::Recover).next().ok_or(SyncError::Conflict)?.key;
        if now == kit && of(Right::Admin).map(|l| l.key).eq(admins.iter().copied()) {
            return Ok(());
        }
        let current = kits.iter().find(|kit| kit.key() == now);
        let current = current.ok_or(NOT_ALLOWED)?;
        let owners = Owners {
            number: listed.number + 1,
            admins: admins.iter().copied().collect(),
            recovery: kit,
            at_ms: now_ms(),
            kit_signature: [0; 64],
        };
        tries += 1;
        match relay.tell("owners", &owners.sign(&current.access.key, p.keys.org)) {
            Err(SyncError::Conflict) if tries < TRIES => {}
            told => return told,
        }
    }
}

/// Brings `log` back where a rotation shut this computer or its kit out: the kit's own `NewEpoch`,
/// which voids what the kit cannot follow and otherwise gives everyone the key the log has.
fn heal(p: &Party<'_>, kits: &[&Kit], log: Id) -> Result<(), SyncError> {
    let relay = relay(p, log);
    if log::lost(p.state, &relay, p.keys)?.is_none() {
        return Ok(());
    }
    for kit in kits {
        match with_kit(p, kit, log) {
            Ok(()) => {
                // Read again from the start, since what this computer skipped now opens to it.
                return log::pull(p.state, p.transport, p.access, log, p.keys).map(drop);
            }
            // Not the kit this log lists.
            Err(SyncError::Removed) => {}
            error => return error,
        }
    }
    Err(NOT_ALLOWED)
}

/// The kit's own `NewEpoch` on `log`, voiding from the first rotation the kit cannot follow.
pub(crate) fn with_kit(p: &Party<'_>, kit: &Kit, log: Id) -> Result<(), SyncError> {
    let relay = relay(p, log);
    let from = log::lost(p.state, &relay, &kit.keys)?;
    log::rotate(p.state, &relay, &kit.keys, from)?;
    log::pull_control(p.state, p.transport, p.access, log, &kit.keys).map(drop)
}
