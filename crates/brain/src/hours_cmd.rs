//! Hours as the person and their agent see them: a week's minutes per client, the person's
//! fixes, the switch, and the windows only the person answers (whether hours are kept at all,
//! whether a reviewed week is opened again). `brain hours on` asks the same window the daemon
//! does; an agent has no door to a yes.

use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::{Context, bail};
use brain_hours::{ClientMinutes, Hours, Put, Switch, Week};
use brain_index::store::Updating;
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::callers::Asker;
use crate::config::{Config, FloorsConfig};
use crate::{clients_cmd, hours_bridge, sessions};

/// What a caller below the floor of the hours is told.
pub const CLOSED: &str = "the hours are not open to this tool";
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

fn sessions_on(dirs: &Dirs) -> bool {
    matches!(
        sessions::recorded(dirs),
        Ok(Some(s)) if s.switch == Some(brain_index::sessions::Switch::On) && !s.paused
    )
}

/// `brain hours on`: the window, here and now; only a yes turns hours on.
pub fn on(dirs: &Dirs) -> anyhow::Result<String> {
    let hours = Hours::open(&dirs.data)?;
    if hours.is_on()? {
        return Ok("hours: on".into());
    }
    anyhow::ensure!(
        dialog::can_ask(),
        "hours turn on only with the person's yes in a window, and this computer cannot open one"
    );
    let text = question(sessions_on(dirs));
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

pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    Hours::open(&dirs.data)?.set_switch(Switch::Off)?;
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

/// The clients as one asker is told them: every id and name the hours say comes through here, and
/// is under the floor of the client list as well as that of the hours.
struct Clients {
    named: bool,
}

impl Clients {
    fn told(dirs: &Dirs, asker: &Asker) -> Clients {
        Clients {
            named: Config::admit(dirs, asker, FloorsConfig::clients, clients_cmd::CLOSED).is_ok(),
        }
    }

    /// The id and name of the client of `c`, where the asker is told them.
    fn id_and_name<'a>(&self, c: &'a ClientMinutes) -> Option<(&'a str, &'a str)> {
        self.named.then_some((&c.client_id, &c.name))
    }

    /// The name of the client `id`, where the asker is told it and the list holds it.
    fn name(&self, hours: &Hours, id: &str) -> Option<String> {
        let directory = self.named.then(|| hours.directory().ok())??;
        directory.client(id).map(|c| c.name.clone())
    }
}

/// A week as `brain hours --json` and the `hours` tool give it: names and minutes, nothing a
/// window showed.
fn week_json(
    hours: &Hours,
    week: &Week,
    tz: &TimeZone,
    clients: &Clients,
) -> anyhow::Result<Value> {
    let mut days = Vec::new();
    for (start, day) in &week.days {
        let clients: Vec<Value> = day
            .clients
            .iter()
            .map(|c| {
                let [rules, model, person, import] = c.by_source;
                let by_source = json!({
                    "rules": rules, "model": model, "person": person, "import": import,
                });
                match clients.id_and_name(c) {
                    Some((id, name)) => json!({
                        "id": id, "name": name, "minutes": c.minutes, "by_source": by_source,
                    }),
                    None => json!({"minutes": c.minutes, "by_source": by_source}),
                }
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

fn week_text(
    hours: &Hours,
    week: &Week,
    tz: &TimeZone,
    clients: &Clients,
) -> anyhow::Result<String> {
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
            .map(|c| {
                let name = clients.id_and_name(c).map_or("a client", |(_, name)| name);
                format!("{name} {}", hm(c.minutes))
            })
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
    asker: &Asker,
    now: Timestamp,
    day: Option<&str>,
    as_json: bool,
) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = Hours::open(&dirs.data)?;
    let week = hours.week(week_at(day, now, &tz)?)?;
    let clients = Clients::told(dirs, asker);
    if as_json {
        Ok(serde_json::to_string_pretty(&week_json(
            &hours, &week, &tz, &clients,
        )?)?)
    } else {
        week_text(&hours, &week, &tz, &clients)
    }
}

/// The tool's week: what `brain hours --json` gives, and the longest stretches nothing placed,
/// each with the kind of app that was in front of the person.
pub fn tool_week(
    dirs: &Dirs,
    asker: &Asker,
    now: Timestamp,
    day: Option<&str>,
) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = Hours::open(&dirs.data)?;
    let week = hours.week(week_at(day, now, &tz)?)?;
    let mut shown = week_json(&hours, &week, &tz, &Clients::told(dirs, asker))?;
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
    asker: &Asker,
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
    let client = (to != "out").then_some(to);
    // Before the list is looked in: an asker that is not told it is answered alike for every id.
    if client.is_some() {
        Config::admit(dirs, asker, FloorsConfig::clients, clients_cmd::CLOSED)?;
    }
    let hours = Hours::open(&dirs.data)?;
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
    let clients = Clients::told(dirs, asker);
    Ok(match client.map(|id| clients.name(&hours, id)) {
        Some(Some(name)) => format!("hours: that time is now {name}'s"),
        Some(None) => "hours: that time is now that client's".into(),
        None => "hours: that time is out of the count".into(),
    })
}

/// The tool's reopen: a request the daemon puts to the person in a window.
pub fn tool_reopen(dirs: &Dirs, now: Timestamp, day: Option<&str>) -> anyhow::Result<String> {
    let tz = TimeZone::system();
    let hours = Hours::open(&dirs.data)?;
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
    pub fn turn(&mut self, dirs: &Dirs, another_window: bool) -> anyhow::Result<()> {
        let source = Config::load(dirs)?
            .hours
            .old_capture
            .is_some_and(|p| p.is_file());
        let hours = match Hours::open(&dirs.data) {
            Ok(hours) => hours,
            // No writer has made the store yet: there is nothing to ask about.
            Err(e) if e.is::<Updating>() => return Ok(()),
            Err(e) => return Err(e),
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
            (Asked::Switch, question(sessions_on(dirs)), YES)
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
    use brain_index::files;
    use brain_platform::fs::create_dir_private;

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
                rerank: Default::default(),
                floors: Default::default(),
                guard: Default::default(),
            })
        })
        .unwrap();
        (dir, dirs)
    }

    #[test]
    fn a_turn_before_brain_made_says_nothing_and_makes_nothing() {
        let (_dir, dirs) = home();
        Turn::default().turn(&dirs, false).unwrap();
        assert!(!dirs.data.join(files::BRAIN).exists());
    }
}
