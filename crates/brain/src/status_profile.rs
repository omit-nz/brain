//! The provisioning profile of an installed app bundle: once it lapses the bundle does not start,
//! and neither does the update that would replace it, so the person is told ahead.

use std::path::Path;

use jiff::civil::Date;

/// The file of the date, written by `scripts/sign-macos.sh`.
const DATE_FILE: &str = "Brain.app/Contents/Resources/profile-expires";

/// The days of warning before the profile lapses.
const WARN_DAYS: i32 = 30;

/// When the profile of the bundle in `install` lapses, an error where its date cannot be read. No
/// date file is no bundle.
fn expires(install: &Path) -> Option<Result<Date, ()>> {
    match std::fs::read_to_string(install.join(DATE_FILE)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        read => Some(
            read.map_err(drop)
                .and_then(|w| w.trim().parse().map_err(drop)),
        ),
    }
}

/// Whether the bundle in `install` may no longer start on `today`, in UTC as the date is. The day
/// it lapses counts, and so does a date that cannot be read: macOS kills a lapsed bundle after it
/// is started, too late to run anything else.
pub fn lapsed(install: &Path, today: Date) -> bool {
    expires(install).is_some_and(|date| date.map_or(true, |date| date <= today))
}

/// What to say about the profile of the bundle in `install` on `today`, when it lapses soon or
/// its date cannot be read. No date file is no bundle, and says nothing.
pub fn warning(install: &Path, today: Date) -> Option<String> {
    let Ok(expires) = expires(install)? else {
        return Some(format!(
            "brain cannot read when Brain.app's provisioning profile lapses ({}); run `brain update`",
            install.join(DATE_FILE).display()
        ));
    };
    (today.until(expires).ok()?.get_days() <= WARN_DAYS).then(|| {
        format!(
            "Brain.app's provisioning profile lapses on {expires}, and it will not start after \
             that; run `brain update` before then"
        )
    })
}
