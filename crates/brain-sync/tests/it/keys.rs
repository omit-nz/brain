//! What a computer keeps of its team in the system's secret store: one item, in one encoding.

use brain_seal::{DeviceSeed, Folder, Team};
use brain_sync::keys::{CopiedSeed, KEYS_ITEM, TICKET_ITEM};
use brain_sync::testing::MemorySecrets;
use brain_sync::{Keys, Secrets, SystemSecrets};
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

fn here(relay: &str) -> Keys {
    Keys {
        machine: brain_platform::secret::machine_hash(),
        ..keys(relay)
    }
}

#[test]
fn a_computer_in_no_team_holds_no_keys() {
    assert!(Keys::load(&MemorySecrets::default()).unwrap().is_none());
}

#[test]
fn saved_keys_load_as_they_were_and_are_forgotten_with_the_ticket() {
    let secrets = MemorySecrets::default();
    here("https://relay.example").save(&secrets).unwrap();
    secrets.store(TICKET_ITEM, b"ticket").unwrap();
    let back = Keys::load(&secrets).unwrap().expect("saved keys");
    assert_eq!(
        back.encode().unwrap(),
        here("https://relay.example").encode().unwrap()
    );
    Keys::forget(&secrets).unwrap();
    assert!(Keys::load(&secrets).unwrap().is_none());
    assert!(secrets.load(TICKET_ITEM).unwrap().is_none());
    Keys::forget(&secrets).unwrap();
}

/// A seed whose machine hash is another computer's was copied here, with a backup or a disk
/// image: it is refused, so sync pauses, and the error says to join again.
#[test]
fn a_copied_seed_pauses_sync() {
    let secrets = MemorySecrets::default();
    keys("https://relay.example").save(&secrets).unwrap();
    let err = Keys::load(&secrets).err().expect("a copied seed loaded");
    assert!(CopiedSeed::is(&err), "{err}");
    assert!(err.to_string().contains("join"), "{err}");
    // The item is left as it was: refusing it deletes nothing.
    assert!(secrets.load(KEYS_ITEM).unwrap().is_some());
}

#[test]
fn an_item_that_is_not_keys_is_an_error_and_not_none() {
    let secrets = MemorySecrets::default();
    secrets.store(KEYS_ITEM, b"not keys").unwrap();
    assert!(Keys::load(&secrets).is_err());
}

#[test]
fn memory_secrets_keep_one_item_a_name() {
    let secrets = MemorySecrets::default();
    secrets.store("a", b"1").unwrap();
    secrets.store("a", b"2").unwrap();
    assert_eq!(secrets.load("a").unwrap().unwrap().as_slice(), b"2");
    assert!(secrets.load("b").unwrap().is_none());
    secrets.forget("a").unwrap();
    secrets.forget("a").unwrap();
    assert!(secrets.load("a").unwrap().is_none());
}

/// The system's store, through `brain_platform::secret`, in the test store of a debug build.
#[test]
fn system_secrets_reach_the_platform_store() {
    // SAFETY: nextest runs each test in its own process, and this runs before any thread starts.
    unsafe { std::env::set_var(brain_platform::secret::TEST_SECRETS, "1") };
    let root = tempfile::tempdir().unwrap();
    let dirs = brain_platform::dirs::Dirs::from_home(root.path());
    let secrets = SystemSecrets(&dirs);
    here("https://relay.example").save(&secrets).unwrap();
    assert!(Keys::load(&secrets).unwrap().is_some());
    Keys::forget(&secrets).unwrap();
    assert!(Keys::load(&secrets).unwrap().is_none());
}
