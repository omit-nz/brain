//! Hours' switch and the windows only the person answers: whether hours are kept at all, and
//! whether a client marked no-ai is loosened. `brain hours on` asks the same window the daemon
//! does; an agent has no door to either.

use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Context;
use brain_hours::{FILE, Hours, LoosenKind, Switch};
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use jiff::Timestamp;

use crate::config::Config;
use crate::sessions;

const TITLE: &str = "brain";
const QUESTION: &str = "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week.";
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

pub fn loosen_question(name: &str, kind: LoosenKind) -> (String, &'static str) {
    match kind {
        LoosenKind::Unmark => (
            format!("Let an AI model read screens about {name} when it sorts your hours?"),
            "Let it",
        ),
        LoosenKind::Remove => (
            format!(
                "Take {name} off your client list? It is marked to keep it from AI models, and the mark goes with it."
            ),
            "Take it off",
        ),
    }
}

fn sessions_on(dirs: &Dirs, now: Timestamp) -> bool {
    matches!(
        sessions::recorded(dirs, now),
        Ok(Some(s)) if s.switch == Some(brain_index::sessions::Switch::On) && !s.paused
    )
}

/// `brain hours on`: the window, here and now; only a yes turns hours on.
pub fn on(dirs: &Dirs, now: Timestamp) -> anyhow::Result<String> {
    let hours = Hours::open(&dirs.data)?;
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

pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    Hours::open(&dirs.data)?.set_switch(Switch::Off)?;
    Ok("hours: off; nothing more is counted".into())
}

enum Asked {
    Switch,
    Loosen(i64),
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

    /// Takes the open window's answer, or opens the next one: a waiting loosen request first,
    /// then the switch when it was never answered and there is something to count from. Opens
    /// nothing while `another_window` is open.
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
        if !source && !dirs.data.join(FILE).is_file() {
            return Ok(());
        }
        let hours = Hours::open(&dirs.data)?;
        if let Some((asked, answer)) = self.asking.take() {
            match answer.try_recv() {
                Err(TryRecvError::Empty) => self.asking = Some((asked, answer)),
                Ok(Ok(answer)) => {
                    let yes = answer == Answer::Yes;
                    match asked {
                        Asked::Switch => {
                            hours.set_switch(if yes { Switch::On } else { Switch::Off })?
                        }
                        Asked::Loosen(id) => hours.loosen_answer(id, yes)?,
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
        let (asked, text, yes) = if let Some(req) = hours.loosen_waiting()? {
            let (text, yes) = loosen_question(&req.name, req.kind);
            (Asked::Loosen(req.id), text, yes)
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
