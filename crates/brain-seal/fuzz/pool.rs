//! Computers with real keys, so a fuzzed operation is signed and gets past the signature to the
//! rules. Their number leaves a long run some that were never listed.

use arbitrary::{Arbitrary, Unstructured};
use brain_seal::{Clear, Device, DeviceSeed, Id, IdentityKey, Op, Position, SignedOp, WrapPublic};

pub const ORG: Id = [2; 16];

/// The X25519 point 1, little end first.
const ONE: [u8; 32] = {
    let mut one = [0; 32];
    one[0] = 1;
    one
};

/// Steps until the bytes run out, or 32 of them. A `Vec` ends at a coin toss, so it seldom reaches
/// a third step, and the rules here need several.
#[derive(Debug)]
pub struct Steps<T>(pub Vec<T>);

impl<'a, T: Arbitrary<'a>> Arbitrary<'a> for Steps<T> {
    fn arbitrary(bytes: &mut Unstructured<'a>) -> arbitrary::Result<Self> {
        let mut steps = Vec::new();
        while !bytes.is_empty() && steps.len() < 32 {
            steps.push(bytes.arbitrary()?);
        }
        Ok(Steps(steps))
    }
}

pub struct Pool(Vec<(IdentityKey, Device)>);

impl Pool {
    pub fn new() -> Pool {
        let computers = (0..16u8).map(|n| {
            let seed = DeviceSeed::from_bytes(&[n + 1; 32]);
            let key = seed.identity(ORG);
            let device = Device {
                id: [n; 16],
                computer: String::new(),
                identity: key.public(),
                wrap: seed.wrap_key(ORG).1,
                access: seed.access(ORG).verifying_key().to_bytes(),
            };
            (key, device)
        });
        Pool(computers.collect())
    }

    pub fn device(&self, n: u8) -> Device {
        self.0[usize::from(n) % self.0.len()].1.clone()
    }

    /// `device` with one field of another's, where `one` says which field and whose, or with a
    /// wrap key nothing can be sealed to. A field of 64 or more takes none, so that most computers
    /// are whole and can act.
    pub fn with_one(&self, mut device: Device, one: Option<(u8, u8)>) -> Device {
        if let Some((field, of)) = one.filter(|(field, _)| *field < 64) {
            let other = self.device(of);
            match field % 7 {
                0 => device.id = other.id,
                1 => device.identity = other.identity,
                2 => device.wrap = other.wrap,
                3 => device.access = other.access,
                4 => device.wrap.0[1184..].fill(0),
                5 => device.wrap.0[1184..].copy_from_slice(&ONE),
                _ => device.wrap.0[..3].fill(255),
            }
        }
        device
    }

    /// A computer to fill a list with: the first one's, with each key and the id changed by `tag`,
    /// so it shares nothing with that one or with another filler.
    pub fn filler(&self, tag: u16) -> Device {
        let mut device = self.device(0);
        let tag = (tag + 1).to_be_bytes();
        for field in [
            &mut device.id[..2],
            &mut device.identity.ed25519[..2],
            // In the seed of the ML-KEM half, so it stays a key.
            &mut device.wrap.0[1152..1154],
            &mut device.access[..2],
        ] {
            field[0] ^= tag[0];
            field[1] ^= tag[1];
        }
        device
    }

    pub fn sign(&self, by: u8, op: Op, position: &Position, clear: &Clear) -> SignedOp {
        let (key, device) = &self.0[usize::from(by) % self.0.len()];
        SignedOp::new(op, device.id, key, position, clear)
    }
}

/// The computer `n` stands for: below 32 the pool's own, listed or not, else one of the pool's
/// among `listed`. A pool computer's id is its number, repeated.
pub fn pick(n: u8, listed: &[Id]) -> u8 {
    if n < 32 {
        return n;
    }
    let whole = |id: &&Id| id.iter().all(|byte| *byte == id[0]);
    let own: Vec<&Id> = listed.iter().filter(whole).collect();
    own.get(usize::from(n) % own.len().max(1))
        .map_or(n, |id| id[0])
}

/// Whether a key can be wrapped to `wrap`, of those this pool makes: its X25519 half, the last 32
/// bytes, is neither 0 nor 1, points of small order, and its ML-KEM half does not start with a
/// number past that key's modulus.
pub fn sealable(wrap: &WrapPublic) -> bool {
    let (kem, point) = wrap.0.split_at(1184);
    kem[..3] != [255; 3] && *point != [0; 32] && *point != ONE
}

/// The part of an entry a step gets wrong where its `odd` is 224 or more: one alone, so that no
/// other hides it, or all of them.
#[derive(Clone, Copy)]
pub enum Part {
    Author,
    Clear,
    Epoch,
    /// Only a folder has end dates.
    #[allow(dead_code)]
    Ends,
}

pub fn is_wrong(odd: u8, part: Part) -> bool {
    odd >= 224 && (odd % 5 == part as u8 || odd % 5 == 4)
}

/// A clear part near the `due` one: at most 8 wraps fewer and 7 more, and `from` for its back link.
pub fn near(due: &Clear, wraps: u8, from: Option<u32>) -> Clear {
    let wraps = due.wraps.len() + usize::from(wraps % 16);
    clear(wraps.saturating_sub(8), from)
}

/// The hash a target gives entry `seq`, which no other entry has.
pub fn hash(seq: u64) -> [u8; 32] {
    std::array::from_fn(|at| seq.to_be_bytes()[at % 8])
}

pub fn position(log: Id, seq: u64, epoch: u32) -> Position {
    Position {
        org: ORG,
        log,
        seq,
        prev: hash(seq.saturating_sub(1)),
        epoch,
    }
}

/// The epoch an entry is to have in a log at `now`, where `new` is the one it starts, if any: a
/// new epoch is higher than the log's, and at most 2147483647 or at most 64 past the log's.
pub fn epoch_of(now: u32, new: Option<u32>) -> Result<u32, &'static str> {
    match new {
        Some(new) if new <= now || new > 2_147_483_647 && new - now > 64 => Err("new epoch"),
        new => Ok(new.unwrap_or(now)),
    }
}

/// A clear part of the shape `wraps` and `from` say.
pub fn clear(wraps: usize, from: Option<u32>) -> Clear {
    Clear {
        wraps: vec![Vec::new(); wraps],
        back: from.map(|from| [&[1][..], &from.to_be_bytes()].concat()),
    }
}
