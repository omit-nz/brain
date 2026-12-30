//! Newline-delimited JSON, one value per line. Each end reads its own lines.

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The longest line either end accepts: a history batch of long messages fits well inside.
pub const MAX_LINE: usize = 1 << 20;

/// Why a line was refused. It carries nothing from the line, since serde's message can quote it.
#[derive(Debug, PartialEq, Eq)]
pub enum LineError {
    TooLong,
    Bad,
}

impl std::fmt::Display for LineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            LineError::TooLong => "line too long",
            LineError::Bad => "line is not a known message",
        })
    }
}

impl std::error::Error for LineError {}

pub fn encode<T: Serialize>(v: &T) -> Vec<u8> {
    let mut out = serde_json::to_vec(v).expect("protocol types serialize");
    out.push(b'\n');
    out
}

pub fn decode<T: DeserializeOwned>(line: &[u8]) -> Result<T, LineError> {
    if line.len() > MAX_LINE {
        return Err(LineError::TooLong);
    }
    serde_json::from_slice(line).map_err(|_| LineError::Bad)
}
