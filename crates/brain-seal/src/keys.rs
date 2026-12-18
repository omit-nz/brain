//! The keys. None prints and each is zeroed when dropped.

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::Error;

/// The key one epoch of a log is sealed under.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct EpochKey(pub(crate) [u8; 32]);

impl EpochKey {
    pub fn random() -> EpochKey {
        EpochKey(random())
    }

    /// For a wrap to another computer: the key leaves `brain-seal` only as a wrap.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.0)
    }

    /// A key that arrived as a wrap.
    pub fn from_bytes(bytes: &[u8; 32]) -> EpochKey {
        EpochKey(*bytes)
    }
}

/// What an unwrapped key is: a slice of exactly 32 bytes.
impl TryFrom<&[u8]> for EpochKey {
    type Error = Error;

    fn try_from(bytes: &[u8]) -> Result<EpochKey, Error> {
        Ok(EpochKey(bytes.try_into().map_err(|_| Error::Malformed)?))
    }
}

impl fmt::Debug for EpochKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EpochKey(..)")
    }
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
}
