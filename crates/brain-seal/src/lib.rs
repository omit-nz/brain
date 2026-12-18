//! All the cryptography of team sync, and nothing else: padding, and later sealing and keys. It
//! does no input or output, opens no database and depends on no other part of brain. It has not
//! been independently audited. `DESIGN.md` writes down every byte.

mod pad;

pub use pad::{pad, padded_len, unpad};

/// Why bytes were not opened. Nothing of what was in them comes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("bytes of the wrong shape")]
    Malformed,
}

pub type Result<T> = std::result::Result<T, Error>;
