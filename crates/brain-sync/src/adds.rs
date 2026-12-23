//! What a computer added to the team, and what that added in turn, read from who signed the logs'
//! entries: what an owner looks through when a computer was stolen.

use std::collections::{HashMap, HashSet};

use brain_seal::{Folder, Held, Role, Team};
use brain_wire::{Arrival, Arrivals, Id};

use crate::State;
use crate::kit::{Kit, relay, role, store};
use crate::log::{self, SyncError};
use crate::team::{Party, folder_of};
use crate::transport::Transport;

/// A computer someone added: to the team, or to one folder alone as a partner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub device: Id,
    /// The log and name of the folder a partner is in; none for a computer of the team.
    pub folder: Option<(Id, String)>,
    pub name: String,
    /// Whose computer it is; empty for a partner, whom the team log does not name.
    pub person: String,
    /// Whether it is an owner's.
    pub owner: bool,
    /// Whether it is this computer.
    pub here: bool,
    /// Whether it was taken out since.
    pub gone: bool,
    /// When the relay took the list that let it in, by the relay's clock: 0 for a time before the
    /// relay kept any, none where it does not say.
    pub at_ms: Option<u64>,
    /// How many steps from the computer asked about, 0 for what that added itself.
    pub depth: usize,
}

/// What the computers `from` added, each followed by what it added in turn, and each once.
///
/// A folder that did not answer is read as it was last held here.
pub fn added_by(p: &Party<'_>, from: &[Id]) -> Result<Vec<Added>, SyncError> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let read = Read::of(p)?;
    for by in from {
        read.follow(*by, 0, &mut seen, &mut found);
    }
    let mut arrivals: HashMap<Id, Vec<Arrival>> = HashMap::new();
    let mut shown = Vec::new();
    for (mut added, seq) in found {
        let log = added.folder.as_ref().map_or(p.keys.org, |(log, _)| *log);
        let of_log = match arrivals.entry(log) {
            std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
            std::collections::hash_map::Entry::Vacant(new) => new.insert(arrivals_of(p, log)?),
        };
        // An entry that came with no list let nobody in: the next list did.
        let at = of_log.partition_point(|arrival| arrival.last < seq);
        added.at_ms = of_log.get(at).map(|arrival| arrival.at_ms);
        shown.push(added);
    }
    Ok(shown)
}

/// The same as far as the kit alone reads it, which is the team log and no folder.
pub fn added_by_kit(
    transport: &dyn Transport,
    state: &State,
    kit: &Kit,
    from: &[Id],
) -> Result<Vec<Added>, SyncError> {
    added_by(&of_kit(transport, state, kit), from)
}

pub(crate) fn of_kit<'a>(
    transport: &'a dyn Transport,
    state: &'a State,
    kit: &'a Kit,
) -> Party<'a> {
    Party {
        transport,
        state,
        access: &kit.access,
        keys: &kit.keys,
    }
}

/// The logs, and every computer they list with who added it, the team's first and in log order.
pub(crate) struct Read {
    pub(crate) team: Team,
    nodes: Vec<Node>,
}

struct Node {
    by: Id,
    seq: u64,
    added: Added,
}

impl Read {
    pub(crate) fn of(p: &Party<'_>) -> Result<Read, SyncError> {
        let org = p.keys.org;
        log::pull_control(p.state, p.transport, p.access, org, p.keys)?;
        let team = log::team(p.state, p.keys)?.ok_or(SyncError::Conflict)?;
        let mut folders = Vec::new();
        for log in p.state.logs().map_err(store)? {
            if log == org {
                continue;
            }
            let _ = log::pull_control(p.state, p.transport, p.access, log, p.keys);
            folders.extend(folder_of(p.state, p.keys, Some(&team), log));
        }
        let mut nodes = of_team(&team, p.keys.access_key());
        let known: HashSet<Id> = nodes.iter().map(|n| n.added.device).collect();
        for folder in &folders {
            nodes.extend(partners(folder, &known));
        }
        Ok(Read { team, nodes })
    }

    fn follow(
        &self,
        by: Id,
        depth: usize,
        seen: &mut HashSet<(Option<Id>, Id)>,
        found: &mut Vec<(Added, u64)>,
    ) {
        for node in self.nodes.iter().filter(|n| n.by == by) {
            let folder = node.added.folder.as_ref().map(|(log, _)| *log);
            if node.added.device == by || !seen.insert((folder, node.added.device)) {
                continue;
            }
            let added = Added {
                depth,
                ..node.added.clone()
            };
            found.push((added, node.seq));
            self.follow(node.added.device, depth + 1, seen, found);
        }
    }

    /// The computers of the team, gone or not an owner's, that added one that is still there.
    pub(crate) fn others_who_added(&self) -> Vec<&Added> {
        let still = |of: Id| {
            let mut theirs = self.nodes.iter().filter(|n| n.by == of);
            theirs.any(|n| n.added.device != of && !n.added.gone)
        };
        let of_team = self.nodes.iter().map(|n| &n.added);
        of_team
            .filter(|a| a.folder.is_none() && (a.gone || !a.owner) && still(a.device))
            .collect()
    }
}

fn of_team(team: &Team, mine: [u8; 32]) -> Vec<Node> {
    let (computers, people) = (team.computers(), team.people());
    let node = |added: brain_seal::Added| {
        let held = computers.iter().find(|c| c.device.id == added.device);
        let (person, name) = added.person.unwrap_or_default();
        // Whoever added the computer wrote the name too: the team's own comes first.
        let known = people.iter().find(|p| p.id == person);
        let name = known.map_or(name, |p| p.name.clone());
        Node {
            by: Id(added.by),
            seq: added.seq,
            added: Added {
                device: Id(added.device),
                folder: None,
                name: added.computer,
                person: name,
                owner: role(team, person) == Some(Role::Owner),
                here: held.is_some_and(|c| c.device.access == mine),
                gone: held.is_none(),
                at_ms: None,
                depth: 0,
            },
        }
    };
    team.added().into_iter().map(node).collect()
}

/// The computers `folder` listed that the team never did.
fn partners(folder: &Folder, of_team: &HashSet<Id>) -> Vec<Node> {
    let members = folder.members();
    let node = |added: brain_seal::Added| {
        let held = members.iter().find(|m| m.device == added.device);
        Node {
            by: Id(added.by),
            seq: added.seq,
            added: Added {
                device: Id(added.device),
                folder: Some((Id(folder.log()), folder.name().into())),
                name: added.computer,
                person: String::new(),
                owner: false,
                here: false,
                gone: held.is_none_or(|m| matches!(m.right, Held::Removed { .. })),
                at_ms: None,
                depth: 0,
            },
        }
    };
    let added = folder.added().into_iter();
    added
        .filter(|a| !of_team.contains(&Id(a.device)))
        .map(node)
        .collect()
}

/// When each list of `log` came, in log order. None of them where the relay is one that kept no
/// times.
fn arrivals_of(p: &Party<'_>, log: Id) -> Result<Vec<Arrival>, SyncError> {
    let relay = relay(p, log);
    let mut all: Vec<Arrival> = Vec::new();
    loop {
        let after = all.last().map_or(0, |arrival| arrival.last);
        let page: Arrivals = match relay.get(&format!("arrivals?after={after}")) {
            Err(SyncError::Refused(404)) => return Ok(Vec::new()),
            page => page?,
        };
        // A reply out of order, or with more and nothing in it, would be asked for without end.
        let mut last = after;
        for arrival in &page.arrivals {
            if arrival.first <= last || arrival.last < arrival.first {
                return Err(SyncError::Refused(400));
            }
            last = arrival.last;
        }
        if page.more && page.arrivals.is_empty() {
            return Err(SyncError::Refused(400));
        }
        all.extend(page.arrivals);
        if !page.more {
            return Ok(all);
        }
    }
}
