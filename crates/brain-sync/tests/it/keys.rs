//! What a computer keeps of its team in the system's secret store: one item, in one encoding.

use brain_seal::{
    Clear, Device, DeviceSeed, Folder, Op, Position, Proposable, SignedOp, Team, TeamOp,
};
use brain_sync::{
    Keys, Secrets,
    keys::{KEYS_ITEM, TICKET_ITEM},
    testing::MemorySecrets,
};
use brain_wire::Id;

fn keys(relay: &str) -> Keys {
    Keys {
        seed: DeviceSeed::from_bytes(&[1; 32]),
        org: Id([2; 16]),
        genesis: [3; 32],
        inviter: [4; 32],
        machine: [5; 32],
        relay: relay.into(),
    }
}

/// Written by hand from the plan's order: seed, org, genesis, inviter, machine, each raw, then the
/// relay after a u32 big endian length.
fn expected(relay: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[1; 32]);
    out.extend_from_slice(&[2; 16]);
    out.extend_from_slice(&[3; 32]);
    out.extend_from_slice(&[4; 32]);
    out.extend_from_slice(&[5; 32]);
    out.extend_from_slice(&(relay.len() as u32).to_be_bytes());
    out.extend_from_slice(relay);
    out
}

#[test]
fn the_keys_are_one_item_in_the_plans_order() {
    let relay = "https://relay.example";
    assert_eq!(
        keys(relay).encode().unwrap().as_slice(),
        expected(relay.as_bytes())
    );
}

/// What cannot be read back is not written: the item holds the seed, so one that decode refuses
/// would lose the computer its team.
#[test]
fn keys_with_no_relay_are_not_written() {
    assert!(keys("").encode().is_err());
}

#[test]
fn keys_with_no_relay_are_refused() {
    assert!(Keys::decode(&expected(b"")).is_err());
}

#[test]
fn a_computer_finds_its_own_device_by_its_access_key_and_stores_none() {
    let me = keys("https://relay.example");
    let mine = me.seed.access(me.org.0).verifying_key().to_bytes();
    let listed = [([9; 16], [1; 32]), ([8; 16], mine), ([7; 16], [2; 32])];
    assert_eq!(me.device_among(listed), Some([8; 16]));
    assert_eq!(me.device_among(listed[..1].iter().copied()), None);
    let other_team = Keys {
        org: Id([6; 16]),
        ..keys("r")
    };
    assert_eq!(
        other_team.device_among(listed),
        None,
        "an access key is one team's"
    );
}

#[test]
fn a_device_is_found_in_a_team_or_a_folder() {
    let _: fn(&Keys, &Team) -> Option<brain_seal::Id> = Keys::device_in_team;
    let _: fn(&Keys, &Folder) -> Option<brain_seal::Id> = Keys::device_in_folder;
}

#[test]
fn the_keys_come_back_as_they_went() {
    let back = Keys::decode(&expected(b"https://relay.example")).unwrap();
    assert_eq!(back.seed.to_bytes().as_slice(), &[1; 32]);
    assert_eq!(back.org, Id([2; 16]));
    assert_eq!(back.genesis, [3; 32]);
    assert_eq!(back.inviter, [4; 32]);
    assert_eq!(back.machine, [5; 32]);
    assert_eq!(back.relay, "https://relay.example");
}

#[test]
fn bytes_that_are_not_keys_are_refused() {
    let good = expected(b"r");
    assert!(
        Keys::decode(&good[..good.len() - 1]).is_err(),
        "short relay"
    );
    let mut long = good.clone();
    long.push(b'x');
    assert!(Keys::decode(&long).is_err(), "a byte left over");
    assert!(Keys::decode(&good[..143]).is_err(), "no length");
    assert!(Keys::decode(&[]).is_err());
    let mut lying = good.clone();
    lying[147] = 9;
    assert!(Keys::decode(&lying).is_err(), "a length past the bytes");
    assert!(Keys::decode(&expected(&[0xff, 0xfe])).is_err(), "not UTF-8");
}

/// Keys as a join on this computer writes them.
fn keys_of_this_computer() -> Keys {
    Keys {
        machine: brain_platform::secret::machine_hash(),
        ..keys("https://relay.example")
    }
}

#[test]
fn saved_keys_come_back_and_are_forgotten_with_the_ticket() {
    let secrets = MemorySecrets::default();
    assert!(Keys::load(&secrets).unwrap().is_none());
    let mine = keys_of_this_computer();
    mine.save(&secrets).unwrap();
    secrets.store(TICKET_ITEM, b"a ticket").unwrap();
    let held = Keys::load(&secrets).unwrap().expect("what was saved");
    assert_eq!(*held.encode().unwrap(), *mine.encode().unwrap());

    Keys::forget(&secrets).unwrap();
    assert!(secrets.load(KEYS_ITEM).unwrap().is_none());
    assert!(secrets.load(TICKET_ITEM).unwrap().is_none());
    Keys::forget(&secrets).unwrap();
}

#[test]
fn a_copied_seed_pauses_sync() {
    let secrets = MemorySecrets::default();
    keys("https://relay.example").save(&secrets).unwrap();
    let err = Keys::load(&secrets)
        .err()
        .expect("keys of another computer");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("join again"), "{err}");
    assert!(
        secrets.load(KEYS_ITEM).unwrap().is_some(),
        "nothing is lost"
    );
}

/// A test binary has no keychain entitlement, so what shows `SystemSecrets` reaches the keychain
/// is that all three are refused.
#[cfg(target_os = "macos")]
#[test]
fn the_system_secrets_of_an_unentitled_binary_are_refused() {
    let home = tempfile::tempdir().unwrap();
    let dirs = brain_platform::dirs::Dirs::from_home(home.path());
    let secrets = brain_sync::keys::SystemSecrets(&dirs);
    assert!(secrets.store(KEYS_ITEM, b"not kept").is_err());
    assert!(secrets.load(KEYS_ITEM).is_err());
    assert!(secrets.forget(KEYS_ITEM).is_err());
}

/// A store that will not forget the ticket.
struct TicketStays(MemorySecrets);

impl Secrets for TicketStays {
    fn store(&self, name: &str, secret: &[u8]) -> std::io::Result<()> {
        self.0.store(name, secret)
    }

    fn load(&self, name: &str) -> std::io::Result<Option<zeroize::Zeroizing<Vec<u8>>>> {
        self.0.load(name)
    }

    fn forget(&self, name: &str) -> std::io::Result<()> {
        if name == TICKET_ITEM {
            return Err(std::io::Error::other("the ticket stays"));
        }
        self.0.forget(name)
    }
}

#[test]
fn a_forget_that_cannot_drop_the_ticket_keeps_the_seed() {
    let secrets = TicketStays(MemorySecrets::default());
    keys_of_this_computer().save(&secrets).unwrap();
    assert!(Keys::forget(&secrets).is_err());
    assert!(secrets.load(KEYS_ITEM).unwrap().is_some());
}

/// A computer the team removed still signs its receipt, so it still finds its own id.
#[test]
fn a_removed_computer_still_finds_its_id_in_the_team() {
    let mine = keys("https://relay.example");
    let org = mine.org.0;
    let owner = DeviceSeed::from_bytes(&[7; 32]);
    let device = |seed: &DeviceSeed, n: u8| Device {
        id: [n; 16],
        computer: "desk".into(),
        identity: seed.identity(org).public(),
        wrap: seed.wrap_key(org).1,
        access: seed.access(org).verifying_key().to_bytes(),
    };
    let entry = |seq: u64, op: TeamOp, wraps: usize| {
        let position = Position {
            org,
            log: org,
            seq,
            prev: [seq as u8 - 1; 32],
            epoch: 1,
        };
        let clear = Clear {
            wraps: vec![Vec::new(); wraps],
            back: None,
        };
        let key = owner.identity(org);
        let signed = SignedOp::new(Op::Team(op), [1; 16], &key, &position, &clear);
        (signed, position, clear, [seq as u8; 32])
    };
    let author = owner.access(org).verifying_key().to_bytes();
    let (op, position, clear, hash) = entry(
        1,
        TeamOp::Genesis {
            person: [9; 16],
            name: "Ada".into(),
            recovery: device(&DeviceSeed::from_bytes(&[8; 32]), 8),
            first: device(&owner, 1),
        },
        2,
    );
    let mut team = Team::from_genesis(&op, &position, &clear, hash, author).unwrap();
    let add = Proposable::AddDevice {
        person: [6; 16],
        name: "Bo".into(),
        device: device(&mine.seed, 2),
    };
    let remove = Proposable::RemoveDevice { device: [2; 16] };
    for (seq, change, wraps) in [(2, add, 1), (3, remove, 0)] {
        let (op, position, clear, hash) = entry(seq, TeamOp::Change(change), wraps);
        team.apply(&op, &position, &clear, hash, author).unwrap();
        assert_eq!(mine.device_in_team(&team), Some([2; 16]));
    }
}
