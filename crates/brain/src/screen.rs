//! What brain's doors say of the screen record: the marks the person has not tagged. Nothing
//! here reads a title, an address or an app name.

use brain_platform::clock::day_start;
use brain_platform::dirs::Dirs;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// The `due` tool's reply, with the marks line under it when today has untagged marks.
pub fn due_with_marks(
    reply: String,
    dirs: &Dirs,
    now: Timestamp,
    tz: &TimeZone,
    keys: &impl Keys,
) -> String {
    match marks_line(dirs, now, tz, keys) {
        Some(marks) => format!("{reply}\n{marks}"),
        None => reply,
    }
}

/// The one line the `due` tool and a session's brief carry while today has marks with no tag:
/// how many and at what times, so the agent asks the person what they were for. `None` when
/// there are none, or the record is not there or cannot be read.
pub fn marks_line(dirs: &Dirs, now: Timestamp, tz: &TimeZone, keys: &impl Keys) -> Option<String> {
    if !Store::exists(dirs) {
        return None;
    }
    let store = Store::open(dirs, keys).ok()?;
    // The day runs from 04:00 local, so a mark made after midnight is still the evening's.
    let start = day_start(now, tz);
    let times = store
        .untagged_marks(start.as_second(), now.as_second() + 1)
        .ok()?;
    let at: Vec<String> = times
        .iter()
        .filter_map(|t| Timestamp::from_second(*t).ok())
        .map(|t| t.to_zoned(tz.clone()).strftime("%H:%M").to_string())
        .collect();
    match at.len() {
        0 => None,
        1 => Some(format!(
            "1 mark today has no tag ({}): ask what it was for",
            at[0]
        )),
        n => Some(format!(
            "{n} marks today have no tag ({}): ask what they were for",
            at.join(", ")
        )),
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
pub(crate) mod tests;
