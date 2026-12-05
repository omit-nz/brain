//! How long to wait before the next connection.

use std::time::Duration;

const BASE: Duration = Duration::from_secs(1);
/// The longest the count of attempts waits, and the least a rate limit does.
pub(crate) const CAP: Duration = Duration::from_secs(300);

/// `2^attempt` seconds, never over five minutes: half of it, plus the share of the other half
/// that `random` is of its range. So the wait is never under half a second, and two machines, or
/// two attempts, rarely wait the same.
pub fn delay(attempt: u32, random: u32) -> Duration {
    let doubled = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
    let half = BASE.saturating_mul(doubled).min(CAP) / 2;
    half + half.mul_f64(f64::from(random) / f64::from(u32::MAX))
}
