use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// The only way brain reads the time, so review dates, clocks and leases are testable.
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
    fn today(&self) -> Date;
}

pub struct SystemClock;

#[allow(clippy::disallowed_methods)]
impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn today(&self) -> Date {
        Timestamp::now().to_zoned(TimeZone::system()).date()
    }
}

/// A clock stopped at one instant, read in UTC.
pub struct FixedClock(pub Timestamp);

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        self.0
    }

    fn today(&self) -> Date {
        self.0.to_zoned(TimeZone::UTC).date()
    }
}

/// A clock that reads its time from a file each time it is asked, so a test can move a running
/// daemon's clock. Only a debug build makes one (`moved_by_test`); a file that does not read as a
/// time reads as the system's.
pub struct FileClock(pub std::path::PathBuf);

impl Clock for FileClock {
    fn now(&self) -> Timestamp {
        std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or_else(|| SystemClock.now())
    }

    fn today(&self) -> Date {
        self.now().to_zoned(TimeZone::system()).date()
    }
}

/// The clock a debug build with `BRAIN_TEST_CLOCK_FILE=<file>` reads; release builds never do.
pub fn moved_by_test() -> Option<FileClock> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_TEST_CLOCK_FILE"))
        .flatten()
        .map(|file| FileClock(file.into()))
}

/// The hour a day of work starts: work past midnight belongs to the day before.
const DAY_STARTS: i8 = 4;

/// The start of the day `t` falls in, 04:00 local in `tz`; a 04:00 a clock change skips or
/// repeats is taken as `jiff` takes it by default (the later instant for a gap, the earlier for a
/// fold).
pub fn day_start(t: Timestamp, tz: &TimeZone) -> Timestamp {
    let local = t.to_zoned(tz.clone());
    let mut date = local.date();
    if local.hour() < DAY_STARTS {
        date = date.yesterday().unwrap_or(date);
    }
    at_four(date, tz).unwrap_or(t)
}

/// The start of the day after the one that starts at `start`.
pub fn day_after(start: Timestamp, tz: &TimeZone) -> Timestamp {
    let date = day_start(start, tz).to_zoned(tz.clone()).date();
    date.tomorrow()
        .ok()
        .and_then(|d| at_four(d, tz))
        .unwrap_or(start)
}

/// The start of the week `t` falls in: Monday 04:00 local.
pub fn week_start(t: Timestamp, tz: &TimeZone) -> Timestamp {
    let date = day_start(t, tz).to_zoned(tz.clone()).date();
    let back = i64::from(date.weekday().to_monday_zero_offset());
    date.checked_sub(jiff::Span::new().days(back))
        .ok()
        .and_then(|d| at_four(d, tz))
        .unwrap_or(t)
}

fn at_four(date: Date, tz: &TimeZone) -> Option<Timestamp> {
    date.at(DAY_STARTS, 0, 0, 0)
        .to_zoned(tz.clone())
        .ok()
        .map(|z| z.timestamp())
}
