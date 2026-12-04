//! The wait before the next connection, against values worked out by hand.

use std::time::Duration;

use brain_whatsapp::backoff_delay;

#[test]
fn the_wait_is_half_of_two_to_the_attempt_plus_a_random_half_capped_at_five_minutes() {
    let ms = Duration::from_millis;
    for (attempt, least, most) in [
        (0, 500, 1_000),
        (1, 1_000, 2_000),
        (3, 4_000, 8_000),
        (8, 128_000, 256_000),
        (9, 150_000, 300_000),
        (31, 150_000, 300_000),
        (64, 150_000, 300_000),
        (u32::MAX, 150_000, 300_000),
    ] {
        assert_eq!(backoff_delay(attempt, 0), ms(least), "attempt {attempt}");
        assert_eq!(
            backoff_delay(attempt, u32::MAX),
            ms(most),
            "attempt {attempt}"
        );
    }
    // Half way through the random half.
    assert_eq!(backoff_delay(0, u32::MAX / 2), ms(750));
}
