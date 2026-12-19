//! Six computers with real keys, so a fuzzed operation is signed and gets past the signature to
//! the rules.

use brain_seal::{Clear, Device, DeviceSeed, Id, IdentityKey, Op, Position, SignedOp};

pub const ORG: Id = [2; 16];

pub struct Pool(Vec<(IdentityKey, Device)>);

impl Pool {
    pub fn new() -> Pool {
        let computers = (0..6u8).map(|n| {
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

    pub fn sign(&self, by: u8, op: Op, position: &Position, clear: &Clear) -> SignedOp {
        let (key, device) = &self.0[usize::from(by) % self.0.len()];
        SignedOp::new(op, device.id, key, position, clear)
    }
}

/// A clear part of the shape `wraps` and `from` say.
pub fn clear(wraps: u8, from: Option<u32>) -> Clear {
    Clear {
        wraps: vec![Vec::new(); usize::from(wraps % 16)],
        back: from.map(|from| [&[1][..], &from.to_be_bytes()].concat()),
    }
}
