//! What `brain status` says of screen context: whether capture runs, and when it does not, why.
//! Nothing here names a window, a site or an app.

use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_screen::{Keys, Store};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// The setting that holds since when the job has waited on a probe that does not answer; empty
/// when it does not.
pub(crate) const WAITING: &str = "probe_waiting";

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
    let now_s = now.as_second();
    let state = match (store.enabled(), store.paused_until(now_s)) {
        (_, Err(e)) => format!("off, its record cannot be read: {e}"),
        (false, _) => "off; it has not been turned on".to_string(),
        (true, Ok(Some(until))) => format!("paused until {}", local(until)),
        // A pause with no end, or one that cannot be read: capture holds either way.
        (true, Ok(None)) if store.paused(now_s) => "paused until it is resumed".to_string(),
        // This brain cannot register the tray at login yet: login start per system is its own task.
        (true, Ok(None)) if !Lock::is_held(&dirs.data.join(files::TRAY_LOCK)) => {
            "off while brain-tray is not running, and this brain cannot start it at login yet"
                .to_string()
        }
        // The daemon's job waits on a probe that stopped answering; it skips each sample till then.
        (true, Ok(None)) if let Some(since) = waiting(&store) => format!(
            "on, but the screen probe has not answered since {}; samples are skipped until it does",
            local(since)
        ),
        (true, Ok(None)) => match probe() {
            Ok(()) => "on".to_string(),
            Err(why) => format!("off, {why}"),
        },
    };
    let mut lines = vec![format!("screen context: {state}")];
    if store.purge_pending().unwrap_or(true) {
        lines.push(
            "screen context: what was last deleted is not yet wiped from the file; brain wipes \
             it once nothing else is reading the record"
                .to_string(),
        );
    }
    lines
}

fn waiting(store: &Store) -> Option<i64> {
    store.setting(WAITING).ok()??.parse().ok()
}

/// A time as the person reads it, with its day, since a pause can run past today.
fn local(at: i64) -> String {
    let at = Timestamp::from_second(at).unwrap_or(Timestamp::MAX);
    let at = at.to_zoned(TimeZone::system());
    at.strftime("%a %-d %b %H:%M").to_string()
}

#[cfg(test)]
#[path = "status_screen_tests.rs"]
mod tests;
