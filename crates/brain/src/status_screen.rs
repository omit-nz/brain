//! What `brain status` says of screen context: whether capture runs, and when it does not, why.
//! Nothing here names a window, a site or an app.

use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// Whether `brain-tray` is a login item here, which starts it with the person's session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayItem {
    /// This brain cannot register the tray at login yet: login start per system is its own task.
    Unavailable,
}

/// The tray's login item. Answers `Unavailable` until brain registers it on every system.
pub(crate) fn tray_item() -> TrayItem {
    TrayItem::Unavailable
}

/// The lines, none until the person has ever turned screen context on.
pub(crate) fn lines(
    dirs: &Dirs,
    now: Timestamp,
    keys: &impl Keys,
    probe: impl Fn() -> Result<(), String>,
) -> Vec<String> {
    if !Store::exists(dirs) {
        return Vec::new();
    }
    let off = |why: &str| vec![format!("screen context: off, {why}")];
    let store = match Store::open(dirs, keys) {
        Ok(store) => store,
        Err(e) => return off(&format!("its key or record cannot be read: {e:#}")),
    };
    let mut lines = Vec::new();
    if store.purge_pending().unwrap_or(true) {
        lines.push(
            "screen context: what was last deleted is not yet wiped from the file; brain wipes \
             it once nothing else is reading the record"
                .to_string(),
        );
    }
    let now_s = now.as_second();
    let state = match (store.enabled(), store.paused_until(now_s)) {
        (_, Err(e)) => format!("off, its record cannot be read: {e}"),
        (false, _) => "off; it has not been turned on".to_string(),
        (true, Ok(Some(until))) => format!("paused until {}", local(until, now)),
        (true, Ok(None)) if !Lock::is_held(&dirs.data.join(files::TRAY_LOCK)) => {
            match tray_item() {
                TrayItem::Unavailable => "off while brain-tray is not running, and this brain \
                                     cannot start it at login yet"
                    .to_string(),
            }
        }
        (true, Ok(None)) => match probe() {
            Ok(()) => "on".to_string(),
            Err(why) => format!("off, {why}"),
        },
    };
    lines.insert(0, format!("screen context: {state}"));
    lines
}

/// A time as the person reads it: the hour and minute, and the day when it is not today.
fn local(at: i64, now: Timestamp) -> String {
    let tz = TimeZone::system();
    match Timestamp::from_second(at) {
        Ok(t) if t > now + jiff::SignedDuration::from_hours(24) => {
            t.to_zoned(tz).strftime("%a %-d %b %H:%M").to_string()
        }
        Ok(t) => t.to_zoned(tz).strftime("%H:%M").to_string(),
        Err(_) => "further notice".to_string(),
    }
}

#[cfg(test)]
#[path = "status_screen_tests.rs"]
mod tests;
