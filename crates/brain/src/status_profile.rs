//! The provisioning profile of an installed app bundle: once it lapses the bundle does not start,
//! and neither does the update that would replace it, so the person is told ahead.

use std::path::Path;

use jiff::civil::Date;

/// The days of warning before the profile lapses.
const WARN_DAYS: i32 = 30;

/// What to say about the profile of the bundle in `install` on `today`, when it lapses soon.
pub fn warning(install: &Path, today: Date) -> Option<String> {
    let written =
        std::fs::read_to_string(install.join("Brain.app/Contents/Resources/profile-expires"))
            .ok()?;
    let expires: Date = written.trim().parse().ok()?;
    (today.until(expires).ok()?.get_days() <= WARN_DAYS).then(|| {
        format!(
            "Brain.app's provisioning profile lapses on {expires}, and it will not start after \
             that; run `brain update` before then"
        )
    })
}
