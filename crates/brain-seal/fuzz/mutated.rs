//! What a fuzz target does to a value it sealed itself, so the bytes it reads are close to a real
//! one and get past the commitment and the tag.

use arbitrary::Arbitrary;

#[derive(Debug, Arbitrary)]
pub struct Mutated {
    flips: Vec<(u16, u8)>,
    cut: Option<u16>,
}

impl Mutated {
    /// `sealed` with some bytes xored and perhaps the end cut off.
    pub fn apply(&self, sealed: &[u8]) -> Vec<u8> {
        let mut bytes = sealed.to_vec();
        for &(at, xor) in &self.flips {
            if !bytes.is_empty() {
                let at = usize::from(at) % bytes.len();
                bytes[at] ^= xor;
            }
        }
        if let Some(cut) = self.cut {
            bytes.truncate(usize::from(cut));
        }
        bytes
    }
}
