//! Stuck work: an open item is stuck when the event it waits for has not come by the time it is
//! expected. The rules, limits, ties and the stall line live here and take every clock as an
//! argument; the binary's `stuck_io` reads posts, need files and reader stamps and writes posts.

pub mod eval;
pub mod item;
pub mod limits;
pub mod line;
pub mod piece;
pub mod rules;
pub mod tick;
pub mod ties;
