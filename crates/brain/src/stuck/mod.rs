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

use jiff::{SignedDuration, Timestamp};

/// How long the daemon waits before its next stuck run: until the earliest `stuck_at`, never
/// below zero, and after a run that failed or left work due, no sooner than `retry` from it.
/// `None` when nothing is waited for.
pub fn next_stuck_at(
    earliest: Option<Timestamp>,
    now: Timestamp,
    failed_at: Option<Timestamp>,
    retry: SignedDuration,
) -> Option<SignedDuration> {
    let at = earliest?.max(failed_at.map_or(Timestamp::MIN, |f| f + retry));
    Some(at.duration_since(now).max(SignedDuration::ZERO))
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, Timestamp};

    use super::next_stuck_at;

    fn t(secs: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_secs(secs)
    }

    const RETRY: SignedDuration = SignedDuration::from_secs(600);

    #[test]
    fn next_stuck_at_waits_until_the_earliest_and_never_below_zero() {
        assert_eq!(next_stuck_at(None, t(100), None, RETRY), None);
        assert_eq!(
            next_stuck_at(Some(t(130)), t(100), None, RETRY),
            Some(SignedDuration::from_secs(30))
        );
        assert_eq!(
            next_stuck_at(Some(t(40)), t(100), None, RETRY),
            Some(SignedDuration::ZERO)
        );
    }

    #[test]
    fn a_failed_run_waits_before_trying_again() {
        assert_eq!(
            next_stuck_at(Some(t(40)), t(100), Some(t(90)), RETRY),
            Some(SignedDuration::from_secs(590))
        );
        // A later earliest than the retry is waited for as it is.
        assert_eq!(
            next_stuck_at(Some(t(2_000)), t(100), Some(t(90)), RETRY),
            Some(SignedDuration::from_secs(1_900))
        );
    }
}
