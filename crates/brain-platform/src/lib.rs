//! The one place brain touches the operating system: folders, file writes and moves, code signatures, and the clock.

pub mod account;
pub mod clock;
pub mod codesign;
pub mod dirs;
pub mod editor;
pub mod fs;
pub mod process;
pub mod screen;
pub mod service;

/// A switch only a test sets: the value of environment variable `name` in a debug build, `None`
/// in a release build, so no release can be loosened by an environment variable.
pub fn debug_env(name: &str) -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var(name).ok())
        .flatten()
}
