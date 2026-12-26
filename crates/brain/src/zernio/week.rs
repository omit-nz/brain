//! A week, Monday to Sunday, as the Zernio feed reads one.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

/// Monday to Sunday, in the person's time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Week {
    pub monday: Date,
}

impl Week {
    pub(crate) fn of(day: Date) -> Week {
        let back = i64::from(day.weekday().to_monday_zero_offset());
        Week {
            monday: day.checked_sub(back.days()).unwrap_or(day),
        }
    }

    /// The week before the one `today` is in: the last whole week.
    pub(crate) fn last(today: Date) -> Week {
        Week::of(today.checked_sub(7.days()).unwrap_or(today))
    }

    /// As `2026-W51`.
    pub(crate) fn label(&self) -> String {
        let iso = self.monday.iso_week_date();
        format!("{}-W{:02}", iso.year(), iso.week())
    }

    pub(super) fn sunday(&self) -> Date {
        self.monday.checked_add(6.days()).unwrap_or(self.monday)
    }

    pub(super) fn holds(&self, at: Timestamp, tz: &TimeZone) -> bool {
        let day = at.to_zoned(tz.clone()).date();
        day >= self.monday && day <= self.sunday()
    }
}
