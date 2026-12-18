//! What a computer keeps of its team in the system's secret store: one item, in one encoding.

use brain_seal::DeviceSeed;
use brain_sync::Keys;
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
    assert_eq!(keys(relay).encode().as_slice(), expected(relay.as_bytes()));
    assert_eq!(keys("").encode().as_slice(), expected(b""));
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
