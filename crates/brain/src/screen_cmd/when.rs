//! Spans as the person says them, and the screen's day, which runs from 04:00 local to 04:00
//! local, as the menu bar spec has it: work past midnight belongs to the day it started in.

use anyhow::Result;
use jiff::{SignedDuration, Span, Zoned};

/// The hour the screen's day turns.
pub const DAY_TURNS: i8 = 4;

/// The longest span a pause or a delete takes.
const LONGEST: SignedDuration = SignedDuration::from_hours(24 * 90);

/// A span such as `15m`, `1h` or `1h30m`: positive and at most 90 days.
pub fn span(s: &str) -> std::result::Result<SignedDuration, String> {
    let d: SignedDuration = s
        .parse()
        .map_err(|_| format!("`{s}` is not a span; say it as 15m, 1h or 1h30m"))?;
    if d.is_zero() || d.is_negative() || d > LONGEST {
        return Err(format!("`{s}` is not between a second and 90 days"));
    }
    Ok(d)
}

/// The start of the screen's day `now` is in: today's 04:00, or yesterday's before it.
pub fn day_start(now: &Zoned) -> Result<Zoned> {
    let turn = now
        .date()
        .at(DAY_TURNS, 0, 0, 0)
        .to_zoned(now.time_zone().clone())?;
    if *now >= turn {
        Ok(turn)
    } else {
        Ok(turn.checked_sub(Span::new().days(1))?)
    }
}

/// When "until tomorrow" ends: the next 04:00 local.
pub fn tomorrow(now: &Zoned) -> Result<Zoned> {
    Ok(day_start(now)?.checked_add(Span::new().days(1))?)
}

/// How a time reads in a line: `15:40` today, `tomorrow` at the next 04:00, else the day and time.
pub fn said(until: &Zoned, now: &Zoned) -> Result<String> {
    if *until == tomorrow(now)? {
        return Ok("tomorrow".into());
    }
    let same_day = day_start(until)? == day_start(now)?;
    Ok(until
        .strftime(if same_day { "%H:%M" } else { "%a %H:%M" })
        .to_string())
}
