//! A release: every note a knowledge service answers from, in one signed document, and the cut of
//! each note into the passages it is answered with.

mod passage;
mod release;

pub use passage::{PASSAGE_TOKENS, Passage, TooLong, cut};
pub use release::{
    Accepted, Entry, FORMAT, Last, Manifest, Refused, Release, Verified, accept, check, sign,
};
