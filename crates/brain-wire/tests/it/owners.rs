//! The bodies the owner rules add, against the bytes DESIGN.md writes.

use std::fmt::Debug;

use brain_wire::*;

use crate::signer;

const ORG: Id = Id([0x22; 16]);

/// The value written in DESIGN.md, one `name = hex` to a line.
fn vector(name: &str) -> Vec<u8> {
    let hex = include_str!("../../DESIGN.md")
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "))
        .unwrap_or_else(|| panic!("DESIGN.md names no {name}"));
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

/// `value` is exactly the bytes of `name`, and reads back from them and from no more and no fewer.
fn one<T: Wire + PartialEq + Debug>(name: &str, value: &T) {
    let bytes = vector(name);
    assert_eq!(value.to_bytes(), bytes, "{name}");
    assert_eq!(T::from_bytes(&bytes).as_ref(), Ok(value), "{name}");
    let longer = [&bytes[..], &[0]].concat();
    assert_eq!(T::from_bytes(&longer), Err(Refused::Malformed), "{name}");
    for end in 0..bytes.len() {
        assert!(T::from_bytes(&bytes[..end]).is_err(), "{name} at {end}");
    }
}

fn owners() -> Owners {
    let unsigned = Owners {
        number: 3,
        admins: vec![[0xa1; 32], [0xa2; 32]],
        recovery: [0xc0; 32],
        at_ms: 123_456,
        kit_signature: [0; 64],
    };
    unsigned.sign(&signer(7), ORG)
}

#[test]
fn every_body_of_the_owner_rules_has_the_encoding_design_writes() {
    assert_eq!(
        signer(7).verifying_key().to_bytes()[..],
        vector("owners.kit")
    );
    // Ed25519 is deterministic, so this holds the signed bytes too.
    one("owners", &owners());
    one(
        "team_keys",
        &TeamKeys {
            number: 3,
            version: 9,
            admins: vec![[0xa1; 32], [0xa2; 32]],
            recovery: [0xc0; 32],
        },
    );
    one(
        "access_state",
        &AccessState {
            version: 9,
            epoch: 7,
            keys: vec![Listed {
                key: [0xa1; 32],
                right: Right::Admin,
                not_after: None,
            }],
            number: 3,
        },
    );
    let state = |release_ms| RecoveryState {
        release_ms,
        number: 3,
    };
    one("recovery_state.none", &state(None));
    one("recovery_state.waiting", &state(Some(123_456)));
    one("recovery_act.started", &RecoveryAct::Started);
}

#[test]
fn the_kits_signature_covers_the_organisation_and_every_field() {
    let kit = signer(7).verifying_key().to_bytes();
    let good = owners();
    assert_eq!(good.verify(&kit, ORG), Ok(()));
    let change = |edit: fn(&mut Owners)| {
        let mut changed = good.clone();
        edit(&mut changed);
        changed.verify(&kit, ORG)
    };
    let refused = [
        change(|o| o.number += 1),
        change(|o| o.admins.truncate(1)),
        change(|o| o.admins.reverse()),
        change(|o| o.recovery[0] ^= 1),
        change(|o| o.at_ms += 1),
        change(|o| o.kit_signature[0] ^= 1),
        good.verify(&kit, Id([0x23; 16])),
        good.verify(&signer(8).verifying_key().to_bytes(), ORG),
    ];
    assert_eq!(refused, [Err(Refused::BadSignature); 8]);
}
