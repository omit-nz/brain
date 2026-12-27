//! Computers with real keys, so a fuzzed operation is signed and gets past the signature to the
//! rules. Their number leaves a long run some that were never listed.

use arbitrary::{Arbitrary, Unstructured};
use brain_seal::{Clear, Device, DeviceSeed, Id, IdentityKey, Op, Position, SignedOp};

pub const ORG: Id = [2; 16];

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

    /// `device` with one field of another's, where `one` says which field and whose. A field of 64
    /// or more takes none, so that most computers are whole and can act.
    pub fn with_one(&self, mut device: Device, one: Option<(u8, u8)>) -> Device {
        if let Some((field, of)) = one.filter(|(field, _)| *field < 64) {
            let other = self.device(of);
            match field % 4 {
                0 => device.id = other.id,
                1 => device.identity = other.identity,
                2 => device.wrap = other.wrap,
                _ => device.access = other.access,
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
    let own: Vec<&Id> = listed
        .iter()
        .filter(|id| id.iter().all(|byte| *byte == id[0]))
        .collect();
    match own.get(usize::from(n) % own.len().max(1)) {
        Some(id) if n >= 32 => id[0],
        _ => n,
    }
}

/// A clear part of the shape `wraps` and `from` say.
pub fn clear(wraps: usize, from: Option<u32>) -> Clear {
    Clear {
        wraps: vec![Vec::new(); wraps],
        back: from.map(|from| [&[1][..], &from.to_be_bytes()].concat()),
    }
}
