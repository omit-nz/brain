//! `setup.json`: what brain keeps about offering setup. It only guards reminders, so a file that
//! cannot be read is set aside and started again, never a failure that stops anything else.

use std::io::{self, ErrorKind};
use std::path::Path;

use anyhow::Context;
use brain_platform::clock::Clock;
use brain_platform::fs::{
    Lock, Privacy, archive_name, create_dir_private, rename_within, write_atomic,
};
use brain_reflex::{Cx, Point, Standing, context};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const FILE: &str = "setup.json";

/// Held by whoever reads the state to change it, until it is saved.
pub const LOCK: &str = "setup.lock";

/// The offer, while it is due.
pub const OFFER: &str = "brain's setup has not run on this computer. Ask the person whether to run it now: auto (recommended) or guided. In Claude Code, /brain:setup starts it; elsewhere they run `brain setup` in a terminal. If they want no more reminders, run `brain setup reminders off`. If the shell does not find brain, it is in ~/.local/bin.";
/// The offer on Claude Desktop's door where a window can open: the setup tool asks on their
/// screen, so it gives no command.
pub const OFFER_WINDOW: &str = "brain's setup has not run on this computer. If the person asked to set brain up, call the setup tool now; otherwise ask them once whether to set brain up now, and call it if they agree. It asks them in a window on their screen.";

/// What a tool says before setup: the offer while it is `due`, else one line, and on the door
/// where the setup tool opens a window (`window`) no command.
pub fn offer(window: bool, due: bool) -> &'static str {
    match (window, due) {
        (true, true) => OFFER_WINDOW,
        (false, true) => OFFER,
        (true, false) => NOT_SET_UP_WINDOW,
        (false, false) => NOT_SET_UP,
    }
}

/// What a tool says before setup once the offer is snoozed or switched off.
pub const NOT_SET_UP: &str = "brain is not set up yet. /brain:setup or `brain setup` starts it.";
/// `NOT_SET_UP` where the setup tool opens a window: they wanted no reminders, so it is not asked.
const NOT_SET_UP_WINDOW: &str = "brain is not set up yet. If the person asks to set brain up, call the setup tool; do not ask them, as they wanted no reminders.";
pub const SET_UP: &str = "brain is set up. To change a choice, run `brain setup --guided`.";

/// What an unreadable file is set aside as, with the day.
const ASIDE: &str = "setup-unreadable-";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    offered_at: Option<Timestamp>,
    snoozed_until: Option<Timestamp>,
    reminders_off: bool,
    /// The step of the guided first run last reached.
    tutorial: Option<u8>,
}

/// The state, the default one when there is no file; `InvalidData` for one that does not parse.
fn read(data: &Path) -> io::Result<State> {
    match std::fs::read_to_string(data.join(FILE)) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| io::Error::new(ErrorKind::InvalidData, e))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e),
    }
}

/// Reads, changes and saves the state under the lock the caller holds. `None` when the file could
/// not be read: it is set aside under a name with the day, and nothing else is written.
fn edit<T>(
    data: &Path,
    clock: &dyn Clock,
    _held: &Lock,
    change: impl FnOnce(&mut State) -> T,
) -> anyhow::Result<Option<T>> {
    let Ok(before) = read(data) else {
        let name = format!("{ASIDE}{}.json", clock.today());
        let to = archive_name(data, Path::new(&name), Path::new(""), |_| false);
        rename_within(data, Path::new(FILE), &to)
            .with_context(|| format!("setting aside {}", data.join(FILE).display()))?;
        return Ok(None);
    };
    let mut state = before.clone();
    let out = change(&mut state);
    if state != before {
        let text = serde_json::to_string_pretty(&state)?;
        write_atomic(data, Path::new(FILE), text.as_bytes(), Privacy::Private)?;
    }
    Ok(Some(out))
}

/// The step of the guided first run last reached; none when the state cannot be read.
pub fn reached(data: &Path) -> Option<u8> {
    read(data).ok()?.tutorial
}

/// Remembers `step`, unless another process holds the lock: a reply never waits for it.
pub fn reach(data: &Path, clock: &dyn Clock, step: u8) -> anyhow::Result<()> {
    create_dir_private(data)?;
    if let Some(held) = Lock::try_acquire(&data.join(LOCK))? {
        edit(data, clock, &held, |state| state.tutorial = Some(step))?;
    }
    Ok(())
}

/// Whether setup may be offered: not switched off and not snoozed. A state that cannot be read
/// offers nothing.
pub fn due(data: &Path, now: Timestamp) -> bool {
    read(data).is_ok_and(|state| state.due(now))
}

impl State {
    fn due(&self, now: Timestamp) -> bool {
        !self.reminders_off && self.snoozed_until.is_none_or(|until| until <= now)
    }
}

/// How long an offer nobody answered waits: not answering is "not now".
const SNOOZE: SignedDuration = SignedDuration::from_hours(7 * 24);

/// Takes the offer when it is due: records it, which snoozes it, and answers whether to make it.
/// Never waits for the lock, and says yes only once the record is saved.
fn take(data: &Path, clock: &dyn Clock) -> anyhow::Result<bool> {
    create_dir_private(data)?;
    let Some(held) = Lock::try_acquire(&data.join(LOCK))? else {
        return Ok(false);
    };
    let now = clock.now();
    let until = now.checked_add(SNOOZE)?;
    let taken = edit(data, clock, &held, |state| {
        let due = state.due(now);
        if due {
            state.offered_at.get_or_insert(now);
            state.snoozed_until = Some(until);
        }
        due
    })?;
    Ok(taken.unwrap_or(false))
}

/// The offer at a session's start, as a line of a configured install's standing context.
pub const STANDING: Standing = Standing {
    name: "setup-offer",
    point: Point::SessionStart,
    say,
};

fn say(cx: &mut Cx<'_>) -> anyhow::Result<Option<String>> {
    let taken: bool = cx.read("due", &Value::Null, |env| {
        Ok((take(&env.data, &*env.clock)?, Vec::new()))
    })?;
    Ok(taken.then(|| OFFER.to_string()))
}

/// What a session's start says before there is any config: the offer, when it is due.
pub fn before_setup(
    data: &Path,
    clock: &dyn Clock,
    point: Point,
) -> anyhow::Result<Option<String>> {
    Ok(before_setup_text(data, clock, point)?.and_then(|text| context(point, &[text.to_string()])))
}

/// The offer's words, for a door that puts them in its own JSON.
pub fn before_setup_text(
    data: &Path,
    clock: &dyn Clock,
    point: Point,
) -> anyhow::Result<Option<&'static str>> {
    Ok((point == Point::SessionStart && take(data, clock)?).then_some(OFFER))
}

/// Sets aside a state that cannot be read, unless another process holds the lock.
pub fn tidy_if_unreadable(data: &Path, clock: &dyn Clock) {
    if read(data).is_ok() {
        return;
    }
    if let Ok(Some(held)) = Lock::try_acquire(&data.join(LOCK)) {
        // Best effort: what the caller answers does not change.
        let _ = tidy(data, clock, &held);
    }
}

/// Sets an unreadable state aside, changing nothing in a readable one.
pub fn tidy(data: &Path, clock: &dyn Clock, held: &Lock) -> anyhow::Result<()> {
    edit(data, clock, held, |_| ())?;
    Ok(())
}

/// `brain setup reminders on|off`.
pub fn set_reminders(data: &Path, clock: &dyn Clock, on: bool) -> anyhow::Result<()> {
    create_dir_private(data)?;
    let held = Lock::acquire(&data.join(LOCK))?;
    edit(data, clock, &held, |state| state.reminders_off = !on)?.context(
        "brain could not read its setup reminders, so it set the file aside; run the command \
         again",
    )
}

/// Kept apart from `setup.json`, which a release before this one rewrites without a field it
/// does not know, and which can be unreadable: a no must survive both.
const UPDATING_DECLINED: &str = "updating-declined";

/// Whether they said no to turning background updating back on.
pub fn updating_declined(data: &Path) -> bool {
    data.join(UPDATING_DECLINED).exists()
}

/// Remembers their no to turning background updating back on.
pub fn decline_updating(data: &Path) -> anyhow::Result<()> {
    create_dir_private(data)?;
    write_atomic(data, Path::new(UPDATING_DECLINED), b"", Privacy::Private)?;
    Ok(())
}

/// Forgets that no once the daemon runs, however it was started. A marker that cannot be removed
/// only leaves the offer unmade, so it never fails the start.
pub fn updating_started(data: &Path) {
    let _ = brain_platform::fs::remove(&data.join(UPDATING_DECLINED));
}

/// The names of the files set aside as unreadable.
pub fn set_aside(data: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(data)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with(ASIDE))
        .collect();
    names.sort();
    names
}
