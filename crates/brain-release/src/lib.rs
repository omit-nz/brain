//! A release: every note a knowledge service answers from, in one signed document.

mod release;

pub use release::{
    Accepted, Entry, FORMAT, Last, Manifest, Refused, Release, Verified, accept, check, sign,
};
