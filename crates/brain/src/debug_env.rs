//! The times a test may set in a debug build through the environment.

use std::time::Duration;

/// The milliseconds `name` is set to; release builds never read it.
pub fn test_ms(name: &str) -> Option<Duration> {
    let asked = cfg!(debug_assertions)
        .then(|| std::env::var(name).ok())
        .flatten();
    asked
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
}
