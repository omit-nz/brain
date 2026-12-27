#![no_main]

use std::collections::HashMap;
use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{
    Computer, Device, Held, Id, Listing, Op, Person, Position, Proposable, Proposal, Removed, Role,
    Team, TeamOp,
};

#[path = "../pool.rs"]
mod pool;

use pool::{ORG, Pool, Steps, clear, pick};

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

/// A team of one owner and a member with things the kit may approve; one with a second owner too,
/// where changes wait for a second yes; and that one with things waiting. Made once for every input
/// to copy.
static STARTS: LazyLock<[Start; 3]> =
    LazyLock::new(|| [Start::asking(), Start::two_owners(), Start::waiting()]);

/// A team of one owner with all the computers an owner can add, a member's one of the pool's among
/// them, which can be removed. Another has been removed and its place filled.
static FULL: LazyLock<Start> = LazyLock::new(Start::full);

#[derive(Debug, Arbitrary)]
enum Change {
    /// A person, a computer, and one field of it taken from another computer.
    Add(u8, u8, Option<(u8, u8)>),
    Remove(u8),
    Role(u8, bool),
    Kit(u8, Option<(u8, u8)>),
}

#[derive(Debug, Arbitrary)]
enum Kind {
    Change(Change),
    /// Each of these names one change or proposal, and perhaps three more.
    Propose(Change, Vec<Change>),
    Approve(u8, Vec<u8>),
    Withdraw(u8, Vec<u8>),
    /// The next epoch unless given.
    NewEpoch(Option<u32>),
    Confirm(u8),
}

#[derive(Debug, Arbitrary)]
struct Step {
    by: u8,
    /// Whose access key sent it where `odd`. Else the one the operation asks for, and this says
    /// which owner's computer sends an approval of the kit's.
    author: Option<u8>,
    kind: Kind,
    /// The clear part, the one the operation asks for unless given.
    clear: Option<(u8, Option<u32>)>,
    /// Whether `author` and `clear` are given, which is seldom: most steps are shaped to be taken.
    odd: u8,
}

fn proposable(change: &Change, listed: &[Id]) -> Proposable {
    match *change {
        Change::Add(person, n, one) => Proposable::AddDevice {
            person: [person % 4; 16],
            name: n.to_string(),
            device: POOL.with_one(POOL.device(n), one),
        },
        Change::Remove(n) => Proposable::RemoveDevice {
            device: POOL.device(pick(n, listed)).id,
        },
        Change::Role(person, owner) => Proposable::SetRole {
            person: [person % 4; 16],
            role: if owner { Role::Owner } else { Role::Member },
        },
        Change::Kit(n, one) => Proposable::ReplaceRecovery {
            device: POOL.with_one(POOL.device(n), one),
        },
    }
}

fn position(seq: u64, epoch: u32) -> Position {
    Position {
        org: ORG,
        log: ORG,
        seq,
        prev: [seq.saturating_sub(1) as u8; 32],
        epoch,
    }
}

/// Where an input starts: a team, the number of its next entry, and what this target knows of it.
#[derive(Clone)]
struct Start {
    team: Team,
    next: u64,
    /// Who asked for each computer that waits to be confirmed.
    adders: HashMap<Id, Id>,
    /// The hashes a step can name.
    asked: Vec<[u8; 32]>,
}

impl Start {
    fn new() -> Start {
        let genesis = Op::Team(TeamOp::Genesis {
            person: [0; 16],
            name: String::new(),
            recovery: POOL.device(5),
            first: POOL.device(0),
        });
        let (at, first) = (position(1, 1), clear(2, None));
        let signed = POOL.sign(0, genesis, &at, &first);
        let author = POOL.device(0).access;
        let team = Team::from_genesis(&signed, &at, &first, [1; 32], author).unwrap();
        let roster = Roster {
            people: vec![Person {
                id: [0; 16],
                name: String::new(),
                role: Role::Owner,
            }],
            computers: vec![Computer {
                person: [0; 16],
                device: POOL.device(0),
                confirmed: true,
            }],
            kit: POOL.device(5),
            retired: Vec::new(),
            removed: Vec::new(),
        };
        let expected = roster.state(1, Vec::new(), Vec::new(), false);
        assert_eq!(state(&team), expected);
        Start {
            team,
            next: 2,
            adders: HashMap::new(),
            asked: Vec::new(),
        }
    }

    /// Writes `op` by the pool's computer `n`, which the team takes and leaves as this target says.
    fn write(&mut self, n: u8, op: TeamOp) -> [u8; 32] {
        let before = state(&self.team);
        let (at, part) = (position(self.next, 1), clear(wraps(&before, &op), None));
        let signed = POOL.sign(n, Op::Team(op.clone()), &at, &part);
        let (hash, author) = ([self.next as u8; 32], sender(&before, n, &op, 0));
        self.team.apply(&signed, &at, &part, hash, author).unwrap();
        let expected = judge(&before, &op, n, author, self.next, &mut self.adders);
        assert_eq!(state(&self.team), expected);
        self.next += 1;
        hash
    }

    /// Person 2 is a member, on the computer 2.
    fn one_owner() -> Start {
        let mut start = Start::new();
        start.join(2, 2);
        start
    }

    /// Adds computer `n` for `person` and confirms it, in a team with one owner.
    fn join(&mut self, person: u8, n: u8) {
        let add = proposable(&Change::Add(person, n, None), &[]);
        self.write(0, TeamOp::Change(add));
        let device = POOL.device(n).id;
        self.write(0, TeamOp::Confirm { device });
    }

    /// The owner has asked for two things the kit may approve, the first of which makes an owner
    /// who could approve the second.
    fn asking() -> Start {
        let mut start = Start::one_owner();
        for change in [Change::Role(2, true), Change::Kit(6, None)] {
            let ops = vec![proposable(&change, &[])];
            let hash = start.write(0, TeamOp::Propose { ops });
            start.asked.push(hash);
        }
        start
    }

    fn two_owners() -> Start {
        let mut start = Start::one_owner();
        start.join(1, 1);
        let promote = proposable(&Change::Role(1, true), &[]);
        start.write(0, TeamOp::Change(promote));
        start
    }

    /// The second owner has two computers that are not confirmed, one asked for by each owner, and
    /// each owner has asked for something.
    fn waiting() -> Start {
        let mut start = Start::two_owners();
        let ask = |change| TeamOp::Propose {
            ops: vec![proposable(&change, &[])],
        };
        let yes = |proposal| TeamOp::Approve {
            proposals: vec![proposal],
        };
        let new = start.write(1, ask(Change::Add(1, 3, None)));
        start.write(0, yes(new));
        // Its adder may take this one back. Only the kit can say yes to it.
        let new = start.write(0, ask(Change::Add(1, 7, None)));
        start.write(5, yes(new));
        let adds = start.write(0, ask(Change::Add(2, 4, None)));
        let promotes = start.write(1, ask(Change::Role(2, true)));
        start.asked = vec![adds, promotes];
        start
    }

    fn full() -> Start {
        let mut start = Start::one_owner();
        let add = |tag| {
            TeamOp::Change(Proposable::AddDevice {
                person: [2; 16],
                name: String::new(),
                device: POOL.filler(tag),
            })
        };
        for tag in 0..198 {
            start.write(0, add(tag));
        }
        let left = POOL.filler(0);
        let remove = Proposable::RemoveDevice { device: left.id };
        start.write(0, TeamOp::Change(remove));
        start.write(0, add(198));
        start
    }
}

/// All a reader can ask of a team: a refused entry changes none of it, and a taken one leaves what
/// this target says it leaves.
#[derive(Debug, PartialEq)]
struct State {
    org: Id,
    listed: Vec<Listing>,
    epoch: u32,
    pending: Vec<Proposal>,
    people: Vec<Person>,
    computers: Vec<Computer>,
    removed: Vec<Removed>,
    kit: Device,
    retired: Vec<Device>,
    left_in_epoch: bool,
}

/// The relay's list by key, since its order says nothing.
fn by_key(mut listed: Vec<Listing>) -> Vec<Listing> {
    listed.sort_by_key(|l| l.key);
    listed
}

fn state(team: &Team) -> State {
    State {
        org: team.org(),
        listed: by_key(team.access_list()),
        epoch: team.epoch(),
        pending: team.pending(),
        people: team.people(),
        computers: team.computers(),
        removed: team.removed(),
        kit: team.kit().clone(),
        retired: team.retired().to_vec(),
        left_in_epoch: team.left_in_epoch(),
    }
}

/// The wraps an operation asks for: one for each new recipient.
fn wraps(before: &State, op: &TeamOp) -> usize {
    let new = |change: &Proposable| {
        matches!(
            change,
            Proposable::AddDevice { .. } | Proposable::ReplaceRecovery { .. }
        )
    };
    match op {
        TeamOp::Change(change) => usize::from(new(change)),
        TeamOp::NewEpoch { .. } => before.computers.len() + 1,
        TeamOp::Approve { proposals } => {
            let named = before
                .pending
                .iter()
                .filter(|p| proposals.contains(&p.hash));
            named.flat_map(|p| &p.ops).filter(|op| new(op)).count()
        }
        _ => 0,
    }
}

/// The access key that sends `op` of the pool's computer `n`: its own, but for an approval of the
/// kit's that of a confirmed owner's computer, `choice` saying which.
fn sender(before: &State, n: u8, op: &TeamOp, choice: u8) -> [u8; 32] {
    let by = POOL.device(n).id;
    let roster = Roster::of(before);
    let own = if by != before.kit.id {
        roster.computer(by).map(|c| c.device.access)
    } else if matches!(op, TeamOp::Approve { .. }) {
        let computers = before.computers.iter();
        let owners: Vec<_> = computers.filter(|c| roster.owners_computer(c)).collect();
        let chosen = owners.get(usize::from(choice) % owners.len().max(1));
        chosen.map(|c| c.device.access)
    } else {
        Some(before.kit.access)
    };
    own.unwrap_or(POOL.device(n).access)
}

/// Whether two records share an id or a key.
fn shares(a: &Device, b: &Device) -> bool {
    a.id == b.id || a.identity == b.identity || a.wrap == b.wrap || a.access == b.access
}

/// Who is in the team as this target writes it down itself, from the rules of `DESIGN.md`.
#[derive(Clone)]
struct Roster {
    people: Vec<Person>,
    computers: Vec<Computer>,
    kit: Device,
    /// Every computer removed and kit replaced, in the order they left.
    retired: Vec<Device>,
    /// The computers removed since this roster was read. One added and removed by the same entry
    /// is here too.
    removed: Vec<Computer>,
}

impl Roster {
    fn of(state: &State) -> Roster {
        Roster {
            people: state.people.clone(),
            computers: state.computers.clone(),
            kit: state.kit.clone(),
            retired: state.retired.clone(),
            removed: Vec::new(),
        }
    }

    /// The state of a team with this roster.
    fn state(
        self,
        epoch: u32,
        pending: Vec<Proposal>,
        removed: Vec<Removed>,
        left_in_epoch: bool,
    ) -> State {
        // The relay's list: Admin to a confirmed owner computer and Read to every other one, the
        // kit to recover, and each removed one up to the entry that removed it.
        let listing = |key, right| Listing {
            key,
            right,
            not_after: None,
        };
        let computers = self.computers.iter().map(|c| {
            let admin = self.owners_computer(c);
            listing(
                c.device.access,
                if admin { Held::Admin } else { Held::Read },
            )
        });
        let gone = removed.iter().map(|r| {
            let until_seq = r.until_seq;
            listing(r.access, Held::Removed { until_seq })
        });
        let kit = listing(self.kit.access, Held::Recover);
        let listed = computers.chain([kit]).chain(gone).collect();
        State {
            org: ORG,
            listed: by_key(listed),
            epoch,
            pending,
            people: self.people,
            computers: self.computers,
            removed,
            kit: self.kit,
            retired: self.retired,
            left_in_epoch,
        }
    }

    fn computer(&self, device: Id) -> Option<&Computer> {
        self.computers.iter().find(|c| c.device.id == device)
    }

    fn has_role(&self, person: Id) -> bool {
        let owner = |p: &Person| p.id == person && p.role == Role::Owner;
        self.people.iter().any(owner)
    }

    /// A computer that may write and vouch: confirmed, and of a person with the role.
    fn owners_computer(&self, c: &Computer) -> bool {
        c.confirmed && self.has_role(c.person)
    }

    /// The owners: people with the role and a confirmed computer to use it from.
    fn owners(&self) -> Vec<Id> {
        let owns = |p: &&Person| {
            let used = |c: &Computer| c.person == p.id && self.owners_computer(c);
            self.computers.iter().any(used)
        };
        self.people.iter().filter(owns).map(|p| p.id).collect()
    }

    /// Whether a change is about `person`.
    fn about(&self, change: &Proposable, person: Id) -> bool {
        match change {
            Proposable::AddDevice { person: of, .. } | Proposable::SetRole { person: of, .. } => {
                *of == person
            }
            Proposable::RemoveDevice { device } => {
                self.computer(*device).is_some_and(|c| c.person == person)
            }
            Proposable::ReplaceRecovery { .. } => false,
        }
    }

    /// Whether an id or a key of `new`'s is listed, or was and is not now.
    fn listed(&self, new: &Device) -> bool {
        let now = self.computers.iter().map(|c| &c.device);
        now.chain([&self.kit])
            .chain(&self.retired)
            .any(|old| shares(old, new))
    }

    /// Whether a proposal's computer is still an owner's and its changes can be made in order.
    fn could_make(&self, proposal: &Proposal) -> bool {
        let proposer = self.computer(proposal.by);
        let mut trial = self.clone();
        let made = |change| trial.make(change, false).is_ok();
        proposer.is_some_and(|c| self.has_role(c.person)) && proposal.ops.iter().all(made)
    }

    /// Makes one change, or says why it cannot be made. `kits_own` is whether the recovery kit
    /// writes it itself.
    fn make(&mut self, change: &Proposable, kits_own: bool) -> Result<(), &'static str> {
        match change {
            Proposable::AddDevice {
                person,
                name,
                device,
            } => {
                // 200 computers, and 8 more that only what the recovery kit writes itself adds.
                if self.computers.len() >= if kits_own { 208 } else { 200 } {
                    return Err("full");
                }
                if self.listed(device) {
                    return Err("listed");
                }
                if !self.people.iter().any(|p| p.id == *person) {
                    self.people.push(Person {
                        id: *person,
                        name: name.clone(),
                        role: Role::Member,
                    });
                }
                self.computers.push(Computer {
                    person: *person,
                    device: device.clone(),
                    // What the kit adds is born confirmed.
                    confirmed: kits_own,
                });
            }
            Proposable::RemoveDevice { device } => {
                // The kit is not among the computers, so it is not removed either.
                let at = self.computers.iter().position(|c| c.device.id == *device);
                let left = self.computers.remove(at.ok_or("no such computer")?);
                self.retired.push(left.device.clone());
                self.removed.push(left);
            }
            Proposable::SetRole { person, role } => {
                let found = self.people.iter_mut().find(|p| p.id == *person);
                found.ok_or("no such person")?.role = *role;
            }
            Proposable::ReplaceRecovery { device } => {
                if self.listed(device) {
                    return Err("listed");
                }
                let old = std::mem::replace(&mut self.kit, device.clone());
                self.retired.push(old);
            }
        }
        if self.owners().is_empty() {
            return Err("no owner left");
        }
        Ok(())
    }
}

/// The named proposals, which are pending ones, each named once.
fn named<'a>(before: &'a State, hashes: &[[u8; 32]]) -> Vec<&'a Proposal> {
    assert!(!hashes.is_empty(), "nothing named");
    let found = |(at, hash): (usize, &[u8; 32])| {
        assert!(!hashes[..at].contains(hash), "named twice");
        let proposal = before.pending.iter().find(|p| p.hash == *hash);
        proposal.expect("only a pending one is named")
    };
    hashes.iter().enumerate().map(found).collect()
}

/// Holds a taken entry to who may write it and what it may do, and gives the state it leaves. `n`
/// is the pool's computer that signed it, `author` the key that sent it, and `adders` who asked for
/// each computer.
fn judge(
    before: &State,
    op: &TeamOp,
    n: u8,
    author: [u8; 32],
    seq: u64,
    adders: &mut HashMap<Id, Id>,
) -> State {
    let mut roster = Roster::of(before);
    let by = POOL.device(n).id;
    let by_kit = by == before.kit.id;
    // A member writes nothing, nor does a computer nobody has confirmed.
    let signer = roster.computer(by).cloned();
    let listed_as = match &signer {
        _ if by_kit => &before.kit,
        Some(c) => {
            let writes = roster.owners_computer(c);
            assert!(writes, "written by no confirmed owner computer");
            &c.device
        }
        None => panic!("written by a computer not listed"),
    };
    // Its signature holds under the identity listed for its signer.
    assert_eq!(
        listed_as.identity,
        POOL.device(n).identity,
        "signed by another"
    );
    // It is sent by its signer, but an approval of the kit's by a confirmed owner's computer.
    let sent_for_the_kit = by_kit && matches!(op, TeamOp::Approve { .. });
    assert!(
        sent_for_the_kit || author == listed_as.access,
        "sent by another"
    );
    // The recovery kit adds a computer to a person with the owner's role, replaces itself and
    // approves, and nothing else.
    if by_kit {
        let allowed = match op {
            TeamOp::Change(Proposable::AddDevice { person, .. }) => roster.has_role(*person),
            TeamOp::Change(Proposable::ReplaceRecovery { .. }) | TeamOp::Approve { .. } => true,
            _ => false,
        };
        assert!(allowed, "the recovery kit wrote {op:?}");
    }
    let mut epoch = before.epoch;
    let mut pending = before.pending.clone();
    match op {
        TeamOp::Genesis { .. } => panic!("a second genesis"),
        TeamOp::Change(change) => {
            let mut after = roster.clone();
            let made = after.make(change, by_kit);
            made.expect("taken, yet it cannot be made");
            // With two owners, none alone adds a computer, replaces the kit, sets the role of
            // owner or takes it from one who has it, or removes another owner's computer. An adder
            // takes back its unconfirmed one.
            if let Some(signer) = &signer
                && roster.owners().len() >= 2
            {
                let added = after.computers.len() > roster.computers.len();
                assert!(!added, "a computer added alone");
                assert_eq!(after.kit, roster.kit, "a new kit alone");
                if let Proposable::SetRole { person, role } = change {
                    let stays = *role == Role::Member && !roster.has_role(*person);
                    assert!(stays, "a role alone");
                }
                for gone in &roster.computers {
                    let id = gone.device.id;
                    let taken_back = !gone.confirmed && adders.get(&id) == Some(&by);
                    let may =
                        !roster.has_role(gone.person) || gone.person == signer.person || taken_back;
                    assert!(
                        may || after.computer(id).is_some(),
                        "another owner's computer removed alone"
                    );
                }
            }
            if let Proposable::AddDevice { device, .. } = change {
                adders.insert(device.id, by);
            }
            roster = after;
        }
        TeamOp::Approve { proposals } => {
            // Each is judged when its turn comes, as if it had an entry of its own.
            for proposal in named(before, proposals) {
                let proposer = roster.computer(proposal.by).expect("its proposer is gone");
                let proposer = proposer.person;
                assert!(roster.has_role(proposer), "its proposer lost the role");
                // Neither its proposer nor anyone one of its changes is about.
                let may = |person: Id| {
                    person != proposer && !proposal.ops.iter().any(|op| roster.about(op, person))
                };
                if by_kit {
                    assert_eq!(by, roster.kit.id, "by a kit since replaced");
                    let sender =
                        |c: &Computer| roster.owners_computer(c) && c.device.access == author;
                    assert!(roster.computers.iter().any(sender), "sent by no owner");
                    let another = roster.owners().into_iter().any(may);
                    assert!(!another, "the kit approved where an owner could");
                } else {
                    let signer = roster.computer(by).expect("its approver is gone");
                    assert!(roster.owners_computer(signer), "approved without the right");
                    assert!(may(signer.person), "approved by its proposer or a subject");
                }
                for op in &proposal.ops {
                    if let Proposable::AddDevice { device, .. } = op {
                        adders.insert(device.id, proposal.by);
                    }
                    let made = roster.make(op, false);
                    made.expect("approved, yet it cannot be made");
                }
            }
            pending.retain(|p| !proposals.contains(&p.hash));
        }
        TeamOp::Withdraw { proposals } => {
            // Its proposer, or an owner none of its changes is about.
            let person = signer.expect("the kit withdraws nothing").person;
            for proposal in named(before, proposals) {
                let proposer = roster.computer(proposal.by);
                let own = proposer.is_some_and(|c| c.person == person);
                let about = proposal.ops.iter().any(|op| roster.about(op, person));
                assert!(own || !about, "withdrawn by a subject");
            }
            pending.retain(|p| !proposals.contains(&p.hash));
        }
        TeamOp::Confirm { device } => {
            assert_ne!(*device, by, "confirmed itself");
            let found = roster.computers.iter_mut().find(|c| c.device.id == *device);
            let computer = found.expect("confirmed an unlisted computer");
            assert!(!computer.confirmed, "confirmed twice");
            computer.confirmed = true;
        }
        TeamOp::Propose { ops } => {
            let own = pending.iter().filter(|p| p.by == by);
            assert!(own.count() < 8, "more than 8 pending");
            let hash = [seq as u8; 32];
            let ops = ops.clone();
            pending.push(Proposal { hash, by, ops });
        }
        // Only a new epoch moves the epoch, up and leaving room for later ones.
        TeamOp::NewEpoch { epoch: new } => {
            assert!(*new > before.epoch);
            assert!(*new <= 2_147_483_647 || new - before.epoch <= 64);
            epoch = *new;
        }
    }
    // A pending one lapses when its proposer is no longer an owner's computer, or one of its
    // changes can no longer be made.
    pending.retain(|p| roster.could_make(p));
    let mut removed = before.removed.clone();
    removed.extend(roster.removed.iter().map(|c| Removed {
        person: c.person,
        device: c.device.id,
        access: c.device.access,
        until_seq: seq,
    }));
    // A computer that left or a kit that was replaced holds the key until a new epoch.
    let left = roster.retired.len() > before.retired.len();
    let new_epoch = matches!(op, TeamOp::NewEpoch { .. });
    let held = !new_epoch && (before.left_in_epoch || left);
    roster.state(epoch, pending, removed, held)
}

libfuzzer_sys::fuzz_target!(|input: (u8, Steps<Step>)| {
    let (from, steps) = input;
    // Few start full, which is slow.
    let Start {
        mut team,
        next,
        mut adders,
        mut asked,
    } = match from {
        252.. => FULL.clone(),
        _ => STARTS[usize::from(from) % 3].clone(),
    };
    for (seq, step) in (next..).zip(steps.0) {
        let before = state(&team);
        let computers: Vec<Id> = before.computers.iter().map(|c| c.device.id).collect();
        let listed = [&computers[..], &[before.kit.id]].concat();
        // Below 32 any that was ever asked, else one still pending.
        let chosen = |first: &u8, more: &[u8]| {
            let of = |pick: &u8| {
                let at = usize::from(*pick);
                match before.pending.get(at % before.pending.len().max(1)) {
                    Some(pending) if at >= 32 => Some(pending.hash),
                    _ => asked.get(at % asked.len().max(1)).copied(),
                }
            };
            let picks = [first].into_iter().chain(more.iter().take(3));
            picks.filter_map(of).collect::<Vec<_>>()
        };
        let op = match &step.kind {
            Kind::Change(change) => TeamOp::Change(proposable(change, &computers)),
            Kind::Propose(first, more) => TeamOp::Propose {
                ops: [first]
                    .into_iter()
                    .chain(more.iter().take(3))
                    .map(|change| proposable(change, &computers))
                    .collect(),
            },
            Kind::Approve(first, more) => TeamOp::Approve {
                proposals: chosen(first, more),
            },
            Kind::Withdraw(first, more) => TeamOp::Withdraw {
                proposals: chosen(first, more),
            },
            Kind::NewEpoch(epoch) => TeamOp::NewEpoch {
                epoch: epoch.unwrap_or(before.epoch.saturating_add(1)),
            },
            Kind::Confirm(n) => TeamOp::Confirm {
                device: POOL.device(pick(*n, &computers)).id,
            },
        };
        let epoch = match op {
            TeamOp::NewEpoch { epoch } => epoch,
            _ => before.epoch,
        };
        let odd = step.odd >= 224;
        // One wrap for each new recipient, and a back link from the epoch before on a new epoch
        // alone.
        let from = matches!(op, TeamOp::NewEpoch { .. }).then_some(before.epoch);
        let due = clear(wraps(&before, &op), from);
        let part = match step.clear.filter(|_| odd) {
            Some((wraps, from)) => clear(usize::from(wraps % 16), from),
            None => due.clone(),
        };
        let at = position(seq, epoch);
        let n = pick(step.by, &listed);
        let signed = POOL.sign(n, Op::Team(op.clone()), &at, &part);
        let given = step.author.filter(|_| odd).map(|n| POOL.device(n).access);
        let choice = step.author.unwrap_or(0);
        let author = given.unwrap_or_else(|| sender(&before, n, &op, choice));
        let hash = [seq as u8; 32];
        if team.apply(&signed, &at, &part, hash, author).is_err() {
            assert_eq!(before, state(&team));
            continue;
        }
        assert_eq!(part, due, "the clear part");
        let expected = judge(&before, &op, n, author, seq, &mut adders);
        assert_eq!(state(&team), expected);
        if matches!(op, TeamOp::Propose { .. }) {
            asked.push(hash);
        }
    }
});
