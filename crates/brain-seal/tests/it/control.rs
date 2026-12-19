//! The encoding of every control operation, against the bytes DESIGN.md writes.

use brain_seal::{
    ActorKind, Canonical, Device, Error, FolderOp, Held, IdentityPublic, Member, Op, Proposable,
    Role, TeamOp, WrapPublic,
};
use sha2::{Digest, Sha256};

use crate::support::{hex, vector};

fn identity(first: u8) -> IdentityPublic {
    IdentityPublic {
        ed25519: [first; 32],
        ml_dsa: Box::new([first + 1; 1952]),
    }
}

pub fn device(id: u8, computer: &str, key: u8, wrap: u8, access: u8) -> Device {
    Device {
        id: [id; 16],
        computer: computer.into(),
        identity: identity(key),
        wrap: WrapPublic(Box::new([wrap; 1216])),
        access: [access; 32],
    }
}

pub fn member() -> Member {
    Member {
        device: [0x61; 16],
        computer: "desk".into(),
        identity: identity(0x62),
        wrap: WrapPublic(Box::new([0x64; 1216])),
        access: [0x65; 32],
        right: Held::Removed { until_seq: 9 },
        not_after: Some(1000),
    }
}

/// What DESIGN.md writes of a long encoding: its length, its first 64 bytes and its SHA-256.
pub fn assert_summary(name: &str, bytes: &[u8]) {
    assert_eq!(bytes[..64], vector(&format!("{name}.start"))[..]);
    assert_hash(name, bytes);
}

/// What DESIGN.md writes of an encoding a tag deep inside is held by: its length and its SHA-256.
fn assert_hash(name: &str, bytes: &[u8]) {
    let length = vector(&format!("{name}.length"));
    assert_eq!(
        bytes.len() as u64,
        u64::from_str_radix(&hex(&length), 16).unwrap()
    );
    assert_eq!(
        Sha256::digest(bytes).to_vec(),
        vector(&format!("{name}.sha256"))
    );
}

fn team_propose() -> Op {
    Op::Team(TeamOp::Propose {
        ops: vec![
            Proposable::SetRole {
                person: [0x71; 16],
                role: Role::Owner,
            },
            Proposable::RemoveDevice { device: [0x51; 16] },
        ],
    })
}

fn genesis() -> Op {
    Op::Team(TeamOp::Genesis {
        person: [0x71; 16],
        name: "Ada".into(),
        recovery: device(0x56, "recovery", 0x57, 0x59, 0x5a),
        first: device(0x51, "laptop", 0x52, 0x54, 0x55),
    })
}

fn folder_create() -> Op {
    Op::Folder(FolderOp::Create {
        name: "notes".into(),
        members: vec![member()],
    })
}

#[test]
fn every_operation_has_the_encoding_design_writes() {
    assert_eq!(team_propose().to_bytes(), vector("op.team"));
    assert_summary("op.genesis", &genesis().to_bytes());
    assert_summary("op.folder", &folder_create().to_bytes());
}

fn grant(right: Held) -> Op {
    Op::Folder(FolderOp::Grant {
        member: Member {
            right,
            not_after: None,
            ..member()
        },
    })
}

/// One operation of every tag, in the bytes a separate program wrote, so a tag that moves fails.
#[test]
fn every_tag_has_the_encoding_design_writes() {
    let laptop = device(0x51, "laptop", 0x52, 0x54, 0x55);
    let recovery = device(0x56, "recovery", 0x57, 0x59, 0x5a);
    let change = |proposable| Op::Team(TeamOp::Change(proposable));
    let team = |op| Op::Team(op);
    let folder = |op| Op::Folder(op);
    let whole = [
        (
            "op.role.member",
            change(Proposable::SetRole {
                person: [0x71; 16],
                role: Role::Member,
            }),
        ),
        (
            "op.approve",
            team(TeamOp::Approve {
                proposals: vec![[0x81; 32], [0x82; 32]],
            }),
        ),
        (
            "op.withdraw",
            team(TeamOp::Withdraw {
                proposals: vec![[0x83; 32]],
            }),
        ),
        ("op.epoch.team", team(TeamOp::NewEpoch { epoch: 7 })),
        ("op.confirm", team(TeamOp::Confirm { device: [0x51; 16] })),
        ("op.revoke", folder(FolderOp::Revoke { device: [0x61; 16] })),
        ("op.epoch.folder", folder(FolderOp::NewEpoch { epoch: 7 })),
    ];
    for (name, op) in whole {
        assert_eq!(op.to_bytes(), vector(name), "{name}");
    }
    let long = [
        (
            "op.change",
            change(Proposable::AddDevice {
                person: [0x71; 16],
                name: "Bo".into(),
                device: laptop,
            }),
        ),
        (
            "op.recovery",
            change(Proposable::ReplaceRecovery { device: recovery }),
        ),
        ("op.grant.read", grant(Held::Read)),
        ("op.grant.write", grant(Held::Write)),
        ("op.grant.admin", grant(Held::Admin)),
        ("op.grant.recover", grant(Held::Recover)),
    ];
    for (name, op) in long {
        assert_hash(name, &op.to_bytes());
    }
}

fn every_variant() -> Vec<Op> {
    let (a, b) = (device(1, "a", 2, 3, 4), member());
    let proposals = [
        Proposable::AddDevice {
            person: [5; 16],
            name: "Bo".into(),
            device: a.clone(),
        },
        Proposable::RemoveDevice { device: [6; 16] },
        Proposable::SetRole {
            person: [7; 16],
            role: Role::Member,
        },
        Proposable::ReplaceRecovery { device: a },
    ];
    let team = [
        TeamOp::Change(proposals[0].clone()),
        TeamOp::Propose {
            ops: proposals.to_vec(),
        },
        TeamOp::Approve {
            proposals: vec![[8; 32], [9; 32]],
        },
        TeamOp::Withdraw { proposals: vec![] },
        TeamOp::NewEpoch { epoch: u32::MAX },
        TeamOp::Confirm { device: [10; 16] },
    ];
    let rights = [
        Held::Read,
        Held::Write,
        Held::Admin,
        Held::Recover,
        Held::Removed { until_seq: 3 },
    ];
    let folder = rights.map(|right| FolderOp::Grant {
        member: Member {
            right,
            not_after: None,
            ..b.clone()
        },
    });
    [genesis(), folder_create()]
        .into_iter()
        .chain(team.into_iter().map(Op::Team))
        .chain(folder.into_iter().map(Op::Folder))
        .chain([
            Op::Folder(FolderOp::Revoke { device: [11; 16] }),
            Op::Folder(FolderOp::NewEpoch { epoch: 2 }),
        ])
        .collect()
}

#[test]
fn every_variant_reads_back_as_it_was_written() {
    for op in every_variant() {
        assert_eq!(Op::from_bytes(&op.to_bytes()), Ok(op));
    }
    for role in [Role::Owner, Role::Member] {
        assert_eq!(Role::from_bytes(&role.to_bytes()), Ok(role));
    }
    for actor in [ActorKind::Agent, ActorKind::Unrecorded] {
        assert_eq!(ActorKind::from_bytes(&actor.to_bytes()), Ok(actor));
    }
}

#[test]
fn a_cut_short_or_trailing_encoding_is_refused() {
    for op in every_variant() {
        let bytes = op.to_bytes();
        let cuts = (0..bytes.len().min(200)).chain([bytes.len() - 1]);
        for cut in cuts {
            assert_eq!(
                Op::from_bytes(&bytes[..cut]).map(drop),
                Err(Error::Malformed)
            );
        }
        assert_eq!(
            Op::from_bytes(&[bytes, vec![0]].concat()).map(drop),
            Err(Error::Malformed)
        );
    }
}

#[test]
fn an_unknown_tag_a_false_count_and_a_bad_string_are_refused() {
    let bad = |bytes: &[u8]| Op::from_bytes(bytes).map(drop);
    assert_eq!(bad(&[2]), Err(Error::Malformed));
    assert_eq!(bad(&[0, 7]), Err(Error::Malformed));
    assert_eq!(bad(&[1, 4]), Err(Error::Malformed));
    // A `Propose` that promises 4 billion proposals in the bytes it has.
    assert_eq!(
        bad(&[0, 2, 0xff, 0xff, 0xff, 0xff, 0]),
        Err(Error::Malformed)
    );
    // A `Create` whose name is 4 billion bytes long, then one that is not UTF-8.
    assert_eq!(bad(&[1, 0, 0xff, 0xff, 0xff, 0xff]), Err(Error::Malformed));
    assert_eq!(
        bad(&[1, 0, 0, 0, 0, 1, 0xff, 0, 0, 0, 0]),
        Err(Error::Malformed)
    );
    let mut held = member().to_bytes();
    // The tag of `Held`, ahead of its 8 bytes and the 9 of `not_after`.
    let at = held.len() - 18;
    held[at] = 9;
    assert_eq!(Member::from_bytes(&held).map(drop), Err(Error::Malformed));
    // The option of `not_after` is 0 or 1, and 2 is no value either.
    let mut option = member().to_bytes();
    let at = option.len() - 9;
    option[at] = 2;
    option.truncate(at + 1);
    assert_eq!(Member::from_bytes(&option).map(drop), Err(Error::Malformed));
}

/// The cap `AddDevice` enforces is the one of computers in a team, at the number the plan states.
#[test]
fn a_team_holds_at_most_two_hundred_computers() {
    assert_eq!(brain_seal::MOST_DEVICES, 200);
}

/// One encoded `Member`, without the clear wrap its `Create` is sealed with: 16 for the device, 4
/// and 4 for "desk", 1984 for the identity (32 and 1952), 1216 for the wrap, 32 for the access
/// key, 9 for the right (tag and 8) and 9 for not_after (tag and 8), 3274 in all for this fixture
/// (a Read, Write, Admin or Recover right is 1 byte and no not_after is 1 byte, so a member is
/// 3254 plus the bytes of its name at the least, 3258 for "desk", and 3274 here). Sealing a
/// `Create` adds one clear wrap a member, 1173 bytes, so the real ceiling of a `Create` is below
/// the entry limit (`MOST_ENTRY_BYTES` of brain-wire, 524288) divided by 3274, not equal to it.
/// The `Create` of a folder named "f" with that one member adds 1 for the tag, 4 and 1 for the
/// folder's name and 4 for the count, 3284. The cap on members of a folder is Task 3's, not `MOST_DEVICES`.
#[test]
fn a_member_in_a_folder_create_takes_3274_bytes() {
    assert_eq!(member().to_bytes().len(), 3274);
    let create = FolderOp::Create {
        name: "f".into(),
        members: vec![member()],
    };
    assert_eq!(create.to_bytes().len(), 3284);
}
