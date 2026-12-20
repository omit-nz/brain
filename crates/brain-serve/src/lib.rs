//! A knowledge service's core: a signed release built into an index beside the one served, and
//! questions answered with passages that are word for word from one release.

mod built;
mod service;

pub use built::{Answer, Built, Models, QUESTION_TOKENS, Refused, Served, build};
pub use service::{Service, Settings, TakeError, Taken};
