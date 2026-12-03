//! What a test may set through the environment, read by a debug build alone.

use std::ffi::OsString;
use std::time::Duration;

/// What `name` is set to; release builds never read it.
pub fn test_var(name: &str) -> Option<OsString> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os(name))
        .flatten()
}

/// The milliseconds `name` is set to; release builds never read it.
pub fn test_ms(name: &str) -> Option<Duration> {
    let ms = test_var(name)?.to_str()?.parse().ok()?;
    Some(Duration::from_millis(ms))
}
