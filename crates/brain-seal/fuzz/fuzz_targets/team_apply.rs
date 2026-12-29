#![no_main]

use std::collections::HashMap;
use std::sync::LazyLock;

use arbitrary::Arbitrary;
use brain_seal::{
    Anchor, Clear, Computer, Device, Folder, FolderOp, Held, Id, Listing, Member, Op, Person,
    Position, Proposable, Proposal, Refused, Removed, Role, Team, TeamOp,
};

#[path = "../pool.rs"]
mod pool;

use pool::{
    ORG, Part, Pool, Steps, clear, epoch_of, hash, is_wrong, near, pick, position, sealable,
};

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

/// A team of one owner and a member with things the kit may approve; one with a second owner too,
/// where changes wait for a second yes; and that one with things waiting. Made once for every input
/// to copy.
static STARTS: LazyLock<[Start; 3]> =
    LazyLock::new(|| [Start::asking(), Start::two_owners(), Start::waiting()]);

/// A team of one owner with all the computers an owner can add, a member's one of the pool's among
/// them, which can be removed. Another has been removed and its place filled. And the same team
/// with all but one of the places that only the kit fills taken too.
static FULL: LazyLock<[Start; 2]> = LazyLock::new(|| [Start::full(0), Start::full(7)]);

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
    /// Each of these names one change or proposal, and perhaps three more. A `Propose` with 232 or
    /// more here has instead its first change none, 32 or 33 times over.
    Propose(Change, Vec<Change>, u8),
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
    /// The entry's epoch, the one the operation asks for unless given.
    epoch: Option<u32>,
    /// Which of `author`, `clear` and `epoch` are given. Seldom any: most steps are shaped to be
    /// taken.
    odd: u8,
}

fn proposable(change: &Change, listed: &[Id]) -> Proposable {
    match *change {
        Change::Add(person, n, one) => Proposable::AddDevice {
            person: [person % 4; 16],
            // A few ask for the name of the first person.
            name: (if person < 240 { n } else { 0 }).to_string(),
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

/// Where an input starts: a team, the number of its next entry, and what this target knows of it.
#[derive(Clone)]
struct Start {
    team: Team,
    next: u64,
    /// Who asked for each computer that waits to be confirmed.
    adders: HashMap<Id, Id>,
    /// The hashes a step can name.
    asked: Vec<[u8; 32]>,
    /// Each computer that was an owner's and confirmed after some entry, in the team still or not.
    owned: Vec<Device>,
}

impl Start {
    fn new() -> Start {
        let genesis = Op::Team(TeamOp::Genesis {
            person: [0; 16],
            name: 0.to_string(),
            recovery: POOL.device(5),
            first: POOL.device(0),
        });
        let (at, first) = (position(ORG, 1, 1), clear(2, None));
        let signed = POOL.sign(0, genesis, &at, &first);
        let author = POOL.device(0).access;
        let team = Team::from_genesis(&signed, &at, &first, hash(1), author).unwrap();
        let roster = Roster {
            people: vec![Person {
                id: [0; 16],
                name: 0.to_string(),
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
            adders: HashMap::new(),
        };
        let expected = roster.state(1, Vec::new(), Vec::new(), false);
        assert_eq!(state(&team), expected);
        Start {
            team,
            next: 2,
            adders: HashMap::new(),
            asked: Vec::new(),
            owned: vec![POOL.device(0)],
        }
    }

    /// Sends the next entry and holds the team to this target: both take it and leave the same
    /// state, or both refuse it and it changes nothing. Says whether it was taken.
    fn send(&mut self, n: u8, op: &TeamOp, author: [u8; 32], epoch: u32, part: &Clear) -> bool {
        let before = state(&self.team);
        let at = position(ORG, self.next, epoch);
        let judged = judge(&before, n, op, author, &at, part, &mut self.adders);
        let signed = POOL.sign(n, Op::Team(op.clone()), &at, part);
        let got = self.team.apply(&signed, &at, part, hash(self.next), author);
        let taken = got.is_ok();
        let why = (got.err(), judged.as_ref().err().copied());
        let expected = judged.map_or((false, before), |after| (true, after));
        assert_eq!((taken, state(&self.team)), expected, "{why:?}");
        if taken && matches!(op, TeamOp::Propose { .. }) {
            self.asked.push(hash(self.next));
        }
        let now = Roster::of(&state(&self.team));
        for c in now.computers.iter().filter(|c| now.owners_computer(c)) {
            if !self.owned.contains(&c.device) {
                self.owned.push(c.device.clone());
            }
        }
        self.next += 1;
        taken
    }

    /// A folder made by the pool's computer `n` is taken where that was ever an owner's, waits
    /// where no owner's computer had its id, and is refused where one had it with other keys.
    fn makes_a_folder(&self, n: u8) {
        let of = POOL.device(n);
        let member = Member {
            device: of.id,
            computer: String::new(),
            identity: of.identity.clone(),
            wrap: of.wrap.clone(),
            access: of.access,
            right: Held::Admin,
            not_after: None,
        };
        let create = Op::Folder(FolderOp::Create {
            name: String::new(),
            members: vec![member],
        });
        let (at, part) = (position([3; 16], 1, 1), clear(1, None));
        let signed = POOL.sign(n, create, &at, &part);
        let anchor = Anchor::Team(&self.team);
        let made = Folder::create(&signed, &at, &part, hash(1), of.access, &anchor).map(drop);
        if self.owned.contains(&of) {
            assert_eq!(made, Ok(()), "{n} was an owner's");
        } else if !self.owned.iter().any(|d| d.id == of.id) {
            assert_eq!(made, Err(Refused::NotYet), "{n} never was");
        } else {
            // Refused for good, not held until the team is read further.
            let refused = matches!(made, Err(Refused::Rule(_)));
            assert!(refused, "{n} has other keys than the owner's: {made:?}");
        }
    }

    /// Writes `op` by the pool's computer `n`, which is to be taken, and gives its hash.
    fn write(&mut self, n: u8, op: TeamOp) -> [u8; 32] {
        let before = state(&self.team);
        let (author, hash) = (sender(&before, n, &op, 0), hash(self.next));
        let taken = self.send(n, &op, author, before.epoch, &due(&before, &op));
        assert!(taken, "refused at a start");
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
            start.write(0, TeamOp::Propose { ops });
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
        start.write(0, ask(Change::Add(2, 4, None)));
        start.write(1, ask(Change::Role(2, true)));
        // Those that still wait come first.
        start.asked.rotate_left(2);
        start
    }

    fn full(by_kit: u16) -> Start {
        let mut start = Start::one_owner();
        let add = |person, tag| {
            TeamOp::Change(Proposable::AddDevice {
                person: [person; 16],
                name: person.to_string(),
                device: POOL.filler(tag),
            })
        };
        for tag in 0..198 {
            start.write(0, add(2, tag));
        }
        let left = POOL.filler(0);
        let remove = Proposable::RemoveDevice { device: left.id };
        start.write(0, TeamOp::Change(remove));
        start.write(0, add(2, 198));
        for tag in 199..199 + by_kit {
            start.write(5, add(0, tag));
        }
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

/// The epoch `op` starts, if it starts one.
fn starts(op: &TeamOp) -> Option<u32> {
    match op {
        TeamOp::NewEpoch { epoch } => Some(*epoch),
        _ => None,
    }
}

/// The clear part an entry of `op` has: one wrap for each new recipient, which for an `Approve` is
/// each computer and kit its proposals bring in, and on a new epoch alone a back link to the epoch
/// before.
fn due(before: &State, op: &TeamOp) -> Clear {
    let new = |change: &Proposable| {
        matches!(
            change,
            Proposable::AddDevice { .. } | Proposable::ReplaceRecovery { .. }
        )
    };
    let wraps = match op {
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
    };
    clear(wraps, starts(op).map(|_| before.epoch))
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
    /// Who asked for each computer that waits to be confirmed.
    adders: HashMap<Id, Id>,
}

impl Roster {
    fn of(state: &State) -> Roster {
        Roster {
            people: state.people.clone(),
            computers: state.computers.clone(),
            kit: state.kit.clone(),
            retired: state.retired.clone(),
            removed: Vec::new(),
            adders: HashMap::new(),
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

    /// Whether `by` may write `op` and `author` may send it. The recovery kit adds a computer to a
    /// person with the owner's role, replaces itself and approves, and nothing else. Any other
    /// writer is a confirmed owner's computer. Each sends its own, but an approval of the kit's is
    /// sent by a confirmed owner's computer.
    fn allows(&self, by: Id, author: [u8; 32], op: &TeamOp) -> Result<(), &'static str> {
        let (may, sent) = if by == self.kit.id {
            let owner = |c: &Computer| self.owners_computer(c) && c.device.access == author;
            match op {
                TeamOp::Approve { .. } => (true, self.computers.iter().any(owner)),
                TeamOp::Change(Proposable::AddDevice { person, .. }) => {
                    (self.has_role(*person), self.kit.access == author)
                }
                TeamOp::Change(Proposable::ReplaceRecovery { .. }) => {
                    (true, self.kit.access == author)
                }
                _ => (false, false),
            }
        } else {
            let signer = self.computer(by).ok_or("unlisted")?;
            (self.owners_computer(signer), signer.device.access == author)
        };
        if !may {
            return Err("may not write it");
        }
        sent.then_some(()).ok_or("sent by another")
    }

    /// Whether a change `by` writes waits for a second owner, where there are two: it adds a
    /// computer, replaces the kit, sets the role of owner or takes it from one who has it, or
    /// removes another owner's computer. An adder takes back its unconfirmed one.
    fn waits(&self, change: &Proposable, by: Id) -> bool {
        match change {
            Proposable::AddDevice { .. } | Proposable::ReplaceRecovery { .. } => true,
            Proposable::SetRole { person, role } => *role == Role::Owner || self.has_role(*person),
            Proposable::RemoveDevice { device } => self.computer(*device).is_some_and(|gone| {
                let own = self.computer(by).is_some_and(|c| c.person == gone.person);
                self.has_role(gone.person) && !own && self.adders.get(device) != Some(&by)
            }),
        }
    }

    /// Whether a proposal's computer is still an owner's and its changes can be made in order.
    fn could_make(&self, proposal: &Proposal) -> bool {
        let proposer = self.computer(proposal.by);
        let mut trial = self.clone();
        let made = |change| trial.make(change, Some(proposal.by)).is_ok();
        proposer.is_some_and(|c| self.has_role(c.person)) && proposal.ops.iter().all(made)
    }

    /// No id or key is listed twice or again, and one listed can be wrapped to.
    fn unlisted(&self, new: &Device) -> Result<(), &'static str> {
        let now = self.computers.iter().map(|c| &c.device);
        let mut ever = now.chain([&self.kit]).chain(&self.retired);
        let free = !ever.any(|old| shares(old, new)) && sealable(&new.wrap);
        free.then_some(()).ok_or("listed, or no wrap key")
    }

    /// Makes one change, or says why it cannot be made. `adder` is the computer that asked for it,
    /// none for what the recovery kit writes itself.
    fn make(&mut self, change: &Proposable, adder: Option<Id>) -> Result<(), &'static str> {
        match change {
            Proposable::AddDevice {
                person,
                name,
                device,
            } => {
                // 200 computers, and 8 more that only what the recovery kit writes itself adds.
                if self.computers.len() >= if adder.is_none() { 208 } else { 200 } {
                    return Err("full");
                }
                self.unlisted(device)?;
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
                    confirmed: adder.is_none(),
                });
                self.adders.extend(adder.map(|by| (device.id, by)));
            }
            Proposable::RemoveDevice { device } => {
                // The kit is not among the computers, so it is not removed either.
                let at = self.computers.iter().position(|c| c.device.id == *device);
                let left = self.computers.remove(at.ok_or("no such computer")?);
                self.adders.remove(device);
                self.retired.push(left.device.clone());
                self.removed.push(left);
            }
            Proposable::SetRole { person, role } => {
                let found = self.people.iter_mut().find(|p| p.id == *person);
                found.ok_or("no such person")?.role = *role;
            }
            Proposable::ReplaceRecovery { device } => {
                self.unlisted(device)?;
                let old = std::mem::replace(&mut self.kit, device.clone());
                self.retired.push(old);
            }
        }
        if self.owners().is_empty() {
            return Err("no owner left");
        }
        // No two people who have a computer have one name.
        let has_one = |p: &&Person| self.computers.iter().any(|c| c.person == p.id);
        let named = self.people.iter().filter(has_one).map(|p| p.name.as_str());
        let mut names: Vec<&str> = named.collect();
        names.sort_unstable();
        if names.windows(2).any(|two| two[0] == two[1]) {
            return Err("a name twice");
        }
        Ok(())
    }
}

/// The named proposals: at least one, each pending and named once.
fn named<'a>(before: &'a State, hashes: &[[u8; 32]]) -> Result<Vec<&'a Proposal>, &'static str> {
    if hashes.is_empty() {
        return Err("nothing named");
    }
    let found = |(at, hash): (usize, &[u8; 32])| {
        let proposal = before.pending.iter().find(|p| p.hash == *hash);
        let first = proposal.filter(|_| !hashes[..at].contains(hash));
        first.ok_or("not pending, or named twice")
    };
    hashes.iter().enumerate().map(found).collect()
}

/// What this target says of an entry: the state it leaves, or why it is refused. `n` is the pool's
/// computer that signed it, `author` the key that sent it, and `adders` who asked for each computer
/// that waits, changed only where the entry is taken.
fn judge(
    before: &State,
    n: u8,
    op: &TeamOp,
    author: [u8; 32],
    at: &Position,
    part: &Clear,
    adders: &mut HashMap<Id, Id>,
) -> Result<State, &'static str> {
    let mut roster = Roster {
        adders: adders.clone(),
        ..Roster::of(before)
    };
    let by = POOL.device(n).id;
    let by_kit = by == before.kit.id;
    roster.allows(by, author, op)?;
    // Its signature holds under the identity listed for its signer.
    let signer = roster.computer(by).cloned();
    let listed_as = signer.as_ref().map_or(&before.kit, |c| &c.device);
    if listed_as.identity != POOL.device(n).identity {
        return Err("signed by another");
    }
    let new = starts(op);
    if at.epoch != epoch_of(before.epoch, new)? {
        return Err("the entry's epoch");
    }
    if *part != due(before, op) {
        return Err("the clear part");
    }
    let mut pending = before.pending.clone();
    match op {
        // Not sent here: a plain test does.
        TeamOp::Genesis { .. } => return Err("a second genesis"),
        TeamOp::Change(change) => {
            if !by_kit && roster.owners().len() >= 2 && roster.waits(change, by) {
                return Err("waits for a second yes");
            }
            roster.make(change, (!by_kit).then_some(by))?;
        }
        TeamOp::Approve { proposals } => {
            // Each is judged when its turn comes, as if it had an entry of its own.
            for proposal in named(before, proposals)? {
                roster.allows(by, author, op)?;
                let proposer = roster.computer(proposal.by).map(|c| c.person);
                let proposer = proposer.filter(|p| roster.has_role(*p));
                let proposer = proposer.ok_or("its proposer lost the role")?;
                // Neither its proposer nor anyone one of its changes is about.
                let may = |person: Id| {
                    person != proposer && !proposal.ops.iter().any(|op| roster.about(op, person))
                };
                // The kit, which has no computer here, only where no owner may.
                let right = match roster.computer(by) {
                    Some(signer) => may(signer.person),
                    None => !roster.owners().into_iter().any(may),
                };
                if !right {
                    return Err("may not approve it");
                }
                for op in &proposal.ops {
                    roster.make(op, Some(proposal.by))?;
                }
            }
            pending.retain(|p| !proposals.contains(&p.hash));
        }
        TeamOp::Withdraw { proposals } => {
            // Its proposer, from whichever computer, or an owner none of its changes is about.
            let person = signer.ok_or("the kit withdraws nothing")?.person;
            for proposal in named(before, proposals)? {
                let proposer = roster.computer(proposal.by);
                let own = proposer.is_some_and(|c| c.person == person);
                if !own && proposal.ops.iter().any(|op| roster.about(op, person)) {
                    return Err("withdrawn by a subject");
                }
            }
            pending.retain(|p| !proposals.contains(&p.hash));
        }
        TeamOp::Confirm { device } => {
            let mut computers = roster.computers.iter_mut();
            // Never itself: whoever writes is confirmed already.
            let waiting = computers.find(|c| c.device.id == *device && !c.confirmed);
            waiting.ok_or("confirms none")?.confirmed = true;
            roster.adders.remove(device);
        }
        TeamOp::Propose { ops } => {
            let own = pending.iter().filter(|p| p.by == by).count();
            let proposal = Proposal {
                hash: hash(at.seq),
                by,
                ops: ops.clone(),
            };
            // One to 32 changes, each possible after those before it, and 8 pending a computer.
            if !(1..=32).contains(&ops.len()) || own >= 8 || !roster.could_make(&proposal) {
                return Err("proposal");
            }
            pending.push(proposal);
        }
        TeamOp::NewEpoch { .. } => {}
    }
    // A pending one lapses when its proposer is no longer an owner's computer, or one of its
    // changes can no longer be made.
    pending.retain(|p| roster.could_make(p));
    let mut removed = before.removed.clone();
    removed.extend(roster.removed.iter().map(|c| Removed {
        person: c.person,
        device: c.device.id,
        access: c.device.access,
        until_seq: at.seq,
    }));
    // A computer that left or a kit that was replaced holds the key until a new epoch.
    let left = roster.retired.len() > before.retired.len();
    let held = new.is_none() && (before.left_in_epoch || left);
    *adders = std::mem::take(&mut roster.adders);
    Ok(roster.state(new.unwrap_or(before.epoch), pending, removed, held))
}

libfuzzer_sys::fuzz_target!(|input: (u8, Steps<Step>)| {
    let (from, steps) = input;
    // Few start full, which is slow.
    let mut log = match from {
        252.. => FULL[usize::from(from) % 2].clone(),
        _ => STARTS[usize::from(from) % 3].clone(),
    };
    for step in steps.0 {
        let before = state(&log.team);
        let computers: Vec<Id> = before.computers.iter().map(|c| c.device.id).collect();
        let listed = [&computers[..], &[before.kit.id]].concat();
        // Below 32 any that was ever asked, 254 none, 255 one nobody asked, else one still pending.
        let chosen = |first: &u8, more: &[u8]| {
            let of = |pick: &u8| {
                match *pick {
                    254 => return None,
                    255 => return Some([255; 32]),
                    _ => {}
                }
                let at = usize::from(*pick);
                match before.pending.get(at % before.pending.len().max(1)) {
                    Some(pending) if at >= 32 => Some(pending.hash),
                    _ => log.asked.get(at % log.asked.len().max(1)).copied(),
                }
            };
            let picks = [first].into_iter().chain(more.iter().take(3));
            picks.filter_map(of).collect::<Vec<_>>()
        };
        let op = match &step.kind {
            Kind::Change(change) => TeamOp::Change(proposable(change, &computers)),
            Kind::Propose(first, more, times) => {
                let all = [first].into_iter().chain(more.iter().take(3));
                let mut ops: Vec<_> = all.map(|c| proposable(c, &computers)).collect();
                if let Some(size) = times.checked_sub(232) {
                    ops = vec![ops[0].clone(); [0, 32, 33][usize::from(size) % 3]];
                }
                TeamOp::Propose { ops }
            }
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
        let odd = |part| is_wrong(step.odd, part);
        let asked = starts(&op).unwrap_or(before.epoch);
        let epoch = step.epoch.filter(|_| odd(Part::Epoch)).unwrap_or(asked);
        let part = due(&before, &op);
        let wrong = step.clear.filter(|_| odd(Part::Clear));
        let part = wrong.map_or(part.clone(), |(wraps, from)| near(&part, wraps, from));
        let n = pick(step.by, &listed);
        let given = step
            .author
            .filter(|_| odd(Part::Author))
            .map(|n| POOL.device(n).access);
        let choice = step.author.unwrap_or(0);
        let author = given.unwrap_or_else(|| sender(&before, n, &op, choice));
        log.send(n, &op, author, epoch, &part);
    }
    // One is enough for an input, and signing is slow.
    log.makes_a_folder(((u64::from(from / 3) + log.next) % 16) as u8);
});
