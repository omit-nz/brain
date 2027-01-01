//! Script plugins: one script run inside brain, which reaches notes and the work list only by
//! what brain hands it. Programs a person installs are `extension`.

// Nothing calls it until the window that asks for a yes is in.
#[allow(dead_code)]
mod manifest;
