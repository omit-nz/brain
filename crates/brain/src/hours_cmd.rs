//! Hours as the person and their agent see them: a week's minutes per client, the person's
//! fixes, the switch, and the windows only the person answers (whether hours are kept at all,
//! whether a reviewed week is opened again). `brain hours on` asks the same window the daemon
//! does; an agent has no door to a yes.

use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::{Context, bail};
use brain_hours::{Hours, Put, Restoring, Switch, Week};
use brain_index::copies::Restored;
use brain_index::store::{HOURS_RESTORED, Store, Updating};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::ErrorCode;
use serde_json::{Value, json};

use crate::config::Config;
use crate::daemon::writer_lock;
use crate::out::terminal;
use crate::{hours_bridge, sessions};

const TITLE: &str = "brain";
const QUESTION: &str = "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves?";
const SESSIONS_OFF: &str = "Reading your Claude Code sessions is off, so terminal work is placed only from your decisions in rooms.";
const YES: &str = "Keep my hours";

/// The switch's question, with the line about sessions while they are off.
pub fn question(sessions_on: bool) -> String {
    if sessions_on {
        QUESTION.to_string()
    } else {
        format!("{QUESTION}\n\n{SESSIONS_OFF}")
    }
}

fn sessions_on(dirs: &Dirs, now: Timestamp) -> bool {
    matches!(
        sessions::recorded(dirs, now),
        Ok(Some(s)) if s.switch == Some(brain_index::sessions::Switch::On) && !s.paused
    )
}

/// `Hours::open`, first bringing back a lost or unreadable record when no writer is running to.
pub fn open(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Hours> {
    restoring(dirs, now, || Hours::open(&dirs.data))
}

/// `open`, for a record that must already be there: `None`, and nothing made, when it is not.
pub fn open_existing(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Hours>> {
    restoring(dirs, now, || Hours::open_existing(&dirs.data))
}

fn restoring<T>(
    dirs: &Dirs,
    now: Timestamp,
    open: impl Fn() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    match open() {
        Err(e) if lost(&e) => {
            let Some(_writer) = Lock::try_acquire(&writer_lock(dirs))? else {
                return Err(e);
            };
            ready(dirs, now)?;
            open()
        }
        opened => opened,
    }
}

/// `brain_hours::ready`, for the holder of `writer.lock`: a record brought back is said here and
/// left as a notice, since what changed after its copy is gone.
pub fn ready(dirs: &Dirs, now: Timestamp) -> anyhow::Result<()> {
    let said = match brain_hours::ready(&dirs.data, now)? {
        None => return Ok(()),
        Some(Restored::FromCopy(day)) => format!(
            "brain lost its record of your hours and brought back its copy of {day}; what you \
             changed since that copy is gone, but clients you removed stay removed and hours you \
             turned off stay off"
        ),
        Some(Restored::Fresh) => "brain lost its record of your hours and had no copy it could \
             read, so it started a fresh one; the clients and hours it kept before are not in it"
            .to_string(),
    };
    eprintln!("{said}");
    // The record of hours is back whatever the notes' record says; with none yet, there is
    // nowhere to leave the notice.
    match Store::open(&dirs.data).and_then(|store| store.notify(HOURS_RESTORED, &said)) {
        Err(e) if !e.is::<Updating>() => eprintln!("{}", terminal(&format!("{e:#}"))),
        _ => {}
    }
    Ok(())
}

/// Whether `e` says the record of hours is missing or cannot be read.
pub(crate) fn lost(e: &anyhow::Error) -> bool {
    e.is::<Restoring>()
        || e.chain().any(|c| {
            c.downcast_ref::<rusqlite::Error>()
                .and_then(rusqlite::Error::sqlite_error_code)
                .is_some_and(|code| {
                    matches!(code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                })
        })
}

/// `brain hours on`: the window, here and now; only a yes turns hours on.
pub fn on(dirs: &Dirs, now: Timestamp) -> anyhow::Result<String> {
    let hours = open(dirs, now)?;
    if hours.is_on()? {
        return Ok("hours: on".into());
    }
    anyhow::ensure!(
        dialog::can_ask(),
        "hours turn on only with the person's yes in a window, and this computer cannot open one"
    );
    let text = question(sessions_on(dirs, now));
    let answer = dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: &text,
        yes: YES,
    })
    .context("the window did not open")?;
    hours.set_switch(if answer == Answer::Yes {
        Switch::On
    } else {
        Switch::Off
    })?;
    Ok(match answer {
        Answer::Yes => "hours: on".into(),
        Answer::No => "hours: still off".into(),
    })
}

pub fn off(dirs: &Dirs, now: Timestamp) -> anyhow::Result<String> {
    open(dirs, now)?.set_switch(Switch::Off)?;
    Ok("hours: off; nothing more is counted".into())
}

/// How many unassigned stretches the tool shows of a week, the longest: a reply stays small.
const STRETCHES: usize = 50;

fn day_of(ms: i64, tz: &TimeZone) -> anyhow::Result<jiff::civil::Date> {
    Ok(Timestamp::from_millisecond(ms)?.to_zoned(tz.clone()).date())
}

/// An instant in the week asked for: noon of the day named, or now.
fn week_at(day: Option<&str>, now: Timestamp, tz: &TimeZone) -> anyhow::Result<i64> {
    let Some(day) = day else {
        return Ok(now.as_millisecond());
    };
    let date: jiff::civil::Date = day
        .parse()
        .ok()
        .with_context(|| format!("{day} is not a day; write it as 2026-11-02"))?;
    let noon = date.at(12, 0, 0, 0).to_zoned(tz.clone())?;
    Ok(noon.timestamp().as_millisecond())
}

fn hm(minutes: u32) -> String {
    format!("{} h {} min", minutes / 60, minutes % 60)
}

/// A week as `brain hours --json` and the `hours` tool give it: names and minutes, nothing a
/// window showed.
fn week_json(hours: &Hours, week: &Week, tz: &TimeZone) -> anyhow::Result<Value> {
    let mut days = Vec::new();
    for (start, day) in &week.days {
        let clients: Vec<Value> = day
            .clients
            .iter()
            .map(|c| {
                let [rules, model, person, import] = c.by_source;
                json!({
                    "id": c.client_id, "name": c.name, "minutes": c.minutes,
                    "by_source": {
                        "rules": rules, "model": model, "person": person, "import": import,
                    },
                })
            })
            .collect();
        days.push(json!({
            "day": day_of(*start, tz)?.to_string(),
            "clients": clients,
            "unassigned_minutes": day.unassigned_minutes,
            "reviewed": week.reviewed,
            "model": {"calls": 0, "tokens_in": 0, "tokens_out": 0, "cost_usd": 0},
        }));
    }
    let gap = hours_bridge::kept_gap(hours)?
        .map(|(since, gap)| json!({"since": since.map(|t| t.to_string()), "why": gap.why()}));
    let a = week.accuracy;
    Ok(json!({
        "week": day_of(week.start_ms, tz)?.to_string(),
        "days": days,
        "accuracy": {
            "attributed_minutes": a.attributed_minutes, "moved_minutes": a.moved_minutes,
            "unassigned_minutes": a.unassigned_minutes, "active_minutes": a.active_minutes,
        },
        "gap": gap,
    }))
}

fn week_text(hours: &Hours, week: &Week, tz: &TimeZone) -> anyhow::Result<String> {
    let mut lines = vec![format!(
        "hours: the week of {}, {}",
        day_of(week.start_ms, tz)?,
        if week.reviewed {
            "reviewed"
        } else {
            "not reviewed"
        }
    )];
    for (start, day) in &week.days {
        let mut parts: Vec<String> = day
            .clients
            .iter()
            .map(|c| format!("{} {}", c.name, hm(c.minutes)))
            .collect();
        if day.unassigned_minutes > 0 {
            parts.push(format!("unassigned {}", hm(day.unassigned_minutes)));
        }
        if !parts.is_empty() {
            lines.push(format!("{}  {}", day_of(*start, tz)?, parts.join(", ")));
        }
    }
    if lines.len() == 1 {
        lines.push("nothing counted".into());
    }
    if let Some((since, gap)) = hours_bridge::kept_gap(hours)? {
        lines.push(match since {
            Some(since) => format!("nothing counted since {since}: {}", gap.why()),
            None => format!("nothing counted: {}", gap.why()),
        });
    }
    Ok(lines.join("\n"))
}

/// `brain hours`: the week of the day named, or this one.
pub fn show(
    dirs: &Dirs,
    now: Timestamp,
    day: Option<&str>,
    as_json: bool,
) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = open(dirs, now)?;
    let week = hours.week(week_at(day, now, &tz)?)?;
    if as_json {
        Ok(serde_json::to_string_pretty(&week_json(
            &hours, &week, &tz,
        )?)?)
    } else {
        week_text(&hours, &week, &tz)
    }
}

/// The tool's week: what `brain hours --json` gives, and the longest stretches nothing placed,
/// each with the kind of app that was in front of the person.
pub fn tool_week(dirs: &Dirs, now: Timestamp, day: Option<&str>) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = open(dirs, now)?;
    let week = hours.week(week_at(day, now, &tz)?)?;
    let mut shown = week_json(&hours, &week, &tz)?;
    let mut stretches = week.unassigned.clone();
    stretches.sort_by_key(|s| (s.start_ms - s.end_ms, s.start_ms));
    let left_out = stretches.len().saturating_sub(STRETCHES);
    stretches.truncate(STRETCHES);
    let local = |ms: i64| -> anyhow::Result<String> {
        let at = Timestamp::from_millisecond(ms)?.to_zoned(tz.clone());
        Ok(at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
    };
    let mut unassigned = Vec::new();
    for s in &stretches {
        unassigned.push(json!({
            "start": local(s.start_ms)?, "end": local(s.end_ms)?,
            "app_type": s.app_type.as_str(),
        }));
    }
    shown["unassigned"] = Value::Array(unassigned);
    if left_out > 0 {
        shown["unassigned_left_out"] = json!(left_out);
    }
    Ok(shown.to_string())
}

/// The tool's move: the person's word, through their agent, that a time range was a client's or
/// was not work.
pub fn tool_move(
    dirs: &Dirs,
    now: Timestamp,
    start: &str,
    end: &str,
    to: &str,
) -> anyhow::Result<String> {
    let time = |what: &str, s: &str| -> anyhow::Result<i64> {
        let t: Timestamp = s.parse().ok().with_context(|| {
            format!("{what} is not a time; write it as 2026-11-02T09:30:00+13:00")
        })?;
        Ok(t.as_millisecond())
    };
    let hours = open(dirs, now)?;
    let client = (to != "out").then_some(to);
    let put = hours.move_range(
        time("start", start)?,
        time("end", end)?,
        client,
        now.as_millisecond(),
    )?;
    match put {
        Put::Written | Put::Replaced | Put::Kept => {}
        Put::Locked => bail!("that week is reviewed; reopen asks the person to open it again"),
        Put::Off => bail!("hours are off, so nothing is counted or moved"),
    }
    Ok(
        match client.and_then(|id| hours.directory().ok()?.client(id).map(|c| c.name.clone())) {
            Some(name) => format!("hours: that time is now {name}'s"),
            None => "hours: that time is out of the count".into(),
        },
    )
}

/// The tool's reopen: a request the daemon puts to the person in a window.
pub fn tool_reopen(dirs: &Dirs, now: Timestamp, day: Option<&str>) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = open(dirs, now)?;
    let at = week_at(day, now, &tz)?;
    if !dialog::can_ask() && hours.week(at)?.reviewed {
        bail!(
            "only the person's yes in a window opens a reviewed week again, and this computer cannot open one"
        );
    }
    Ok(if hours.reopen_ask(at)? {
        "hours: a window asks the person whether to open that week again".into()
    } else {
        "hours: that week is not reviewed, so it is open".into()
    })
}

fn reopen_question(monday: jiff::civil::Date) -> String {
    format!(
        "Open your hours for the week of {} again, so they can be changed?",
        monday.strftime("%-d %B %Y")
    )
}

enum Asked {
    Switch,
    Reopen(jiff::civil::Date),
}

/// The daemon's look at hours' windows, once a turn; it never waits.
#[derive(Default)]
pub struct Turn {
    asking: Option<(Asked, Receiver<io::Result<Answer>>)>,
    /// A window failed to open; none is tried again until the daemon restarts.
    no_window: bool,
}

impl Turn {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Takes the open window's answer, or opens the next one: a reviewed week asked to be opened
    /// again first, then the switch when it was never answered and there is something to count
    /// from. Opens nothing while `another_window` is open.
    pub fn turn(
        &mut self,
        dirs: &Dirs,
        now: Timestamp,
        another_window: bool,
    ) -> anyhow::Result<()> {
        let source = Config::load(dirs)?
            .hours
            .old_capture
            .is_some_and(|p| p.is_file());
        // Like the bridge's pass: only a named capture makes hours, a look in the background never
        // does, so a record removed while it looks stays removed.
        let hours = if source {
            open(dirs, now)?
        } else {
            match open_existing(dirs, now) {
                Ok(Some(hours)) => hours,
                Ok(None) => return Ok(()),
                // The loop brings it back at its next turn and says so itself.
                Err(e) if e.is::<Restoring>() => return Ok(()),
                Err(e) => return Err(e),
            }
        };
        if let Some((asked, answer)) = self.asking.take() {
            match answer.try_recv() {
                Err(TryRecvError::Empty) => self.asking = Some((asked, answer)),
                Ok(Ok(answer)) => {
                    let yes = answer == Answer::Yes;
                    match asked {
                        Asked::Switch => {
                            hours.set_switch(if yes { Switch::On } else { Switch::Off })?
                        }
                        Asked::Reopen(week) => hours.reopen_answer(week, yes)?,
                    }
                }
                failed => {
                    self.no_window = true;
                    if let Ok(Err(e)) = failed {
                        return Err(e).context("hours: the window did not open");
                    }
                }
            }
            return Ok(());
        }
        if another_window || self.no_window || !dialog::can_ask() {
            return Ok(());
        }
        let (asked, text, yes) = if let Some(week) = hours.reopen_waiting()? {
            (Asked::Reopen(week), reopen_question(week), "Open it")
        } else if source && hours.switch()? == Switch::Unasked {
            (Asked::Switch, question(sessions_on(dirs, now)), YES)
        } else {
            return Ok(());
        };
        let (tx, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(dialog::ask(&Ask::Confirm {
                title: TITLE,
                text: &text,
                yes,
            }));
        });
        self.asking = Some((asked, answer));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_hours::FILE;
    use brain_index::files;
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
    use std::path::Path;

    fn home() -> (tempfile::TempDir, Dirs) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(&dir.path().join("home"));
        create_dir_private(&dirs.data).unwrap();
        Config::update(&dirs, |_| {
            Ok(Config {
                vault: dir.path().join("vault"),
                me: "t".into(),
                usage: Default::default(),
                session: Default::default(),
                memory: Default::default(),
                setup: Default::default(),
                meetings: Default::default(),
                review: Default::default(),
                guards: Default::default(),
                rooms: Default::default(),
                hours: Default::default(),
            })
        })
        .unwrap();
        (dir, dirs)
    }

    /// A look in the background never makes hours: a `hours.db` holding nothing, as a removal
    /// leaves one a look had begun on, is left alone, not marked as made.
    #[test]
    fn a_turn_leaves_an_empty_hours_db_to_the_door() {
        let (_dir, dirs) = home();
        let path = dirs.data.join(FILE);
        write_atomic(&dirs.data, Path::new(FILE), b"", Privacy::Private).unwrap();
        Turn::default()
            .turn(&dirs, Timestamp::UNIX_EPOCH, false)
            .unwrap();
        assert!(!dirs.data.join(files::HOURS_MADE).exists());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
    }

    /// With hours kept and `hours.db` gone, the turn says nothing: the loop brings it back and says
    /// so itself.
    #[test]
    fn a_turn_says_nothing_of_a_lost_hours_db() {
        let (_dir, dirs) = home();
        let _writer = Lock::try_acquire(&writer_lock(&dirs)).unwrap().unwrap();
        write_atomic(
            &dirs.data,
            Path::new(files::HOURS_MADE),
            b"",
            Privacy::Private,
        )
        .unwrap();
        Turn::default()
            .turn(&dirs, Timestamp::UNIX_EPOCH, false)
            .unwrap();
        assert!(!dirs.data.join(FILE).exists());
    }
}
