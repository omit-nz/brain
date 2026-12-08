//! Limits learned from what brain sees: how long a row's expected event took when it did come.

use jiff::SignedDuration;

/// No learned limit is longer.
pub const CEILING: SignedDuration = SignedDuration::from_hours(24 * 7);
/// How many of the newest waits a limit reads.
pub const SEEN: usize = 50;
/// Under this many waits a limit is its floor.
pub const LEARN_FROM: usize = 20;
pub const PERCENTILE: f64 = 0.9;

/// The row's limit: the nearest-rank percentile of the newest `SEEN` waits, held between `floor`
/// and `CEILING`; the floor until `LEARN_FROM` waits have been seen.
pub fn limit(floor: SignedDuration, newest_first: &[SignedDuration]) -> SignedDuration {
    usual(newest_first).map_or(floor, |u| u.min(CEILING).max(floor))
}

/// How long the row's event usually takes, unclamped: `None` under `LEARN_FROM` waits.
pub fn usual(newest_first: &[SignedDuration]) -> Option<SignedDuration> {
    let mut seen = newest_first[..newest_first.len().min(SEEN)].to_vec();
    if seen.len() < LEARN_FROM {
        return None;
    }
    seen.sort();
    let rank = (PERCENTILE * seen.len() as f64).ceil() as usize;
    Some(seen[rank.max(1) - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: i64) -> SignedDuration {
        SignedDuration::from_hours(n)
    }

    fn one_to(n: i64) -> Vec<SignedDuration> {
        (1..=n).rev().map(h).collect()
    }

    #[test]
    fn limit_is_the_floor_until_20_waits() {
        assert_eq!(limit(h(2), &[h(10); 19]), h(2));
        assert_eq!(limit(h(2), &[h(10); 20]), h(10));
    }

    #[test]
    fn limit_is_the_90th_percentile_of_waits() {
        assert_eq!(limit(h(2), &one_to(20)), h(18));
        // Nearest rank rounds up: 0.9 of 21 is 18.9, the 19th.
        assert_eq!(limit(h(2), &one_to(21)), h(19));
        assert_eq!(limit(h(1), &one_to(50)), h(45));
    }

    #[test]
    fn limit_reads_only_the_last_50_waits() {
        let mut waits = one_to(50);
        waits.extend([h(100); 10]);
        assert_eq!(limit(h(1), &waits), h(45));
    }

    #[test]
    fn limit_is_held_between_floor_and_seven_days() {
        assert_eq!(limit(h(24), &one_to(20)), h(24));
        assert_eq!(limit(h(2), &[h(500); 20]), h(168));
    }

    #[test]
    fn usual_is_none_under_20_waits() {
        assert_eq!(usual(&one_to(19)), None);
        assert_eq!(usual(&[]), None);
    }

    #[test]
    fn usual_is_the_unclamped_percentile() {
        assert_eq!(usual(&one_to(20)), Some(h(18)));
        assert_eq!(limit(h(24), &one_to(20)), h(24));
        assert_eq!(usual(&[h(500); 20]), Some(h(500)));
    }
}
