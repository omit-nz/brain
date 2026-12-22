//! `brain screen` and `brain tray`: the switch, pauses, deletes, the never list and marks, each
//! one write the command makes itself; the daemon reads it again inside its next sample. No line
//! here prints a title, an address or an app name: `state` is counts and times only, and the tray
//! names what is in front from its own probe. Hidden, and `on` refuses, until [`READY`].

mod lists;
pub mod seam;
pub mod when;

use anyhow::{Context, Result, bail, ensure};
use brain_hours::Directory;
use brain_platform::dialog::{Answer, Ask};
use clap::{ArgGroup, Subcommand, ValueEnum};
use jiff::{SignedDuration, Zoned};

pub use lists::Which;
pub use seam::{Asker, Counts, Dialog, Front, Kind, LoginItem, Screen};

/// Whether screen context is released to people: false until the real-screen check passes on
/// three machines (Task 11 sets it).
pub const READY: bool = false;

/// [`READY`], or a debug build's test saying it is, with `BRAIN_TEST_SCREEN_READY`.
pub fn ready() -> bool {
    READY
        || cfg!(debug_assertions)
            .then(|| std::env::var_os("BRAIN_TEST_SCREEN_READY"))
            .flatten()
            .is_some()
}

const TITLE: &str = "brain";
const QUESTION: &str = "Let brain keep a private record of what is on your screen, on this computer only? You can pause or delete any of it from the tray.";
const YES: &str = "Turn on";
const DELETE_TOO: &str = "Screen context is off. Delete everything it recorded too?";
const DELETE: &str = "Delete it all";
const NOT_RELEASED: &str = "screen context is not released yet; nothing was turned on";

#[derive(Subcommand, Debug)]
pub enum ScreenAction {
    /// Ask, in a window, whether to keep a private record of what is on screen.
    On,
    /// Stop recording; asks whether to delete what was recorded.
    Off {
        /// Delete everything recorded, without asking.
        #[arg(long)]
        delete: bool,
    },
    /// Stop recording for a while.
    #[command(group(ArgGroup::new("pause").required(true)))]
    Pause {
        /// For this long, as 15m or 1h.
        #[arg(long = "for", value_name = "SPAN", value_parser = when::span, group = "pause")]
        duration: Option<SignedDuration>,
        /// Until the day turns, at 04:00.
        #[arg(long, value_enum, group = "pause")]
        until: Option<Until>,
    },
    /// Record again after a pause.
    Resume,
    /// Delete what was recorded.
    #[command(group(ArgGroup::new("span").required(true)))]
    Forget {
        /// The last span, as 15m or 1h.
        #[arg(long, value_name = "SPAN", value_parser = when::span, group = "span")]
        last: Option<SignedDuration>,
        /// Today, since 04:00.
        #[arg(long, group = "span")]
        today: bool,
    },
    /// Never record an app, site, client or folder.
    Never {
        #[command(flatten)]
        which: Which,
        /// The never list.
        #[arg(long, conflicts_with_all = ["app", "site", "client", "folder", "front_app", "front_site"])]
        list: bool,
    },
    /// Record again what the never list or the catalogue keeps out.
    Again {
        #[command(flatten)]
        which: Which,
    },
    /// Mark this moment, so what is on screen now is kept.
    Mark {
        /// A word saying what it was for.
        #[arg(long, value_name = "WORD")]
        tag: Option<String>,
    },
    /// Tag the last mark.
    Tag {
        /// The word.
        #[arg(long, value_name = "WORD")]
        last: String,
    },
    /// The last five tags, newest first.
    Tags,
    /// On, off or paused and until when, and today's counts.
    State,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Until {
    Tomorrow,
}

#[derive(Subcommand, Debug)]
pub enum TrayAction {
    /// Show the tray, now and at every login.
    On,
    /// Hide the tray and stop it starting at login; screen context stops with it.
    Off,
}

/// What a command reaches: each through its seam, opened only when the command needs it.
pub struct Here<'a> {
    /// [`ready`], passed in so a test says it.
    pub ready: bool,
    pub screen: &'a dyn Fn() -> Result<Box<dyn Screen + 'a>>,
    pub front: &'a mut dyn Front,
    pub tray: &'a dyn LoginItem,
    pub asker: &'a dyn Asker,
    pub directory: &'a dyn Fn() -> Result<Directory>,
    pub now: Zoned,
}

fn ms(t: &Zoned) -> i64 {
    t.timestamp().as_millisecond()
}

/// A tag: one word, the person's own.
fn word(s: &str) -> Result<&str> {
    let s = s.trim();
    ensure!(
        !s.is_empty()
            && s.chars().count() <= 40
            && !s.chars().any(|c| c.is_whitespace() || c.is_control()),
        "a tag is one word of up to 40 characters"
    );
    Ok(s)
}

/// The first line of `state`: off, paused and until when, or recording.
fn switch(screen: &dyn Screen, now: &Zoned) -> Result<String> {
    if !screen.is_on()? {
        return Ok("screen context: off".into());
    }
    match screen.paused_until(ms(now))? {
        Some(until) => {
            let until = jiff::Timestamp::from_millisecond(until)?.to_zoned(now.time_zone().clone());
            Ok(format!(
                "screen context: paused until {}",
                when::said(&until, now)?
            ))
        }
        None => Ok("screen context: recording".into()),
    }
}

pub fn screen(action: ScreenAction, here: &mut Here) -> Result<String> {
    let now = here.now.clone();
    match action {
        ScreenAction::On => on(here),
        ScreenAction::Off { delete } => off(here, delete),
        ScreenAction::Pause { duration, until } => {
            let end = match (duration, until) {
                (Some(d), _) => now.checked_add(d)?,
                (None, Some(Until::Tomorrow)) => when::tomorrow(&now)?,
                (None, None) => bail!("say how long: --for 1h or --until tomorrow"),
            };
            let screen = (here.screen)()?;
            screen.pause(ms(&now), ms(&end))?;
            switch(&*screen, &now)
        }
        ScreenAction::Resume => {
            let screen = (here.screen)()?;
            screen.resume(ms(&now))?;
            switch(&*screen, &now)
        }
        ScreenAction::Forget { last, today } => {
            let (from, said) = match (last, today) {
                (Some(d), _) => (now.checked_sub(d)?, "the span asked for"),
                (None, true) => (when::day_start(&now)?, "today, since 04:00"),
                (None, false) => bail!("say what: --last 15m or --today"),
            };
            (here.screen)()?.forget(ms(&from), ms(&now) + 1)?;
            Ok(format!("deleted {said}"))
        }
        ScreenAction::Never { list: true, .. } => lists::list(here),
        ScreenAction::Never { which, .. } => lists::never(&which, here),
        ScreenAction::Again { which } => lists::again(&which, here),
        ScreenAction::Mark { tag } => mark(here, tag.as_deref()),
        ScreenAction::Tag { last } => {
            let found = (here.screen)()?.tag_last(word(&last)?)?;
            ensure!(found, "there is no mark to tag");
            Ok("tagged".into())
        }
        ScreenAction::Tags => Ok((here.screen)()?.tags(5)?.join("\n")),
        ScreenAction::State => {
            let screen = (here.screen)()?;
            let today = screen.counts(ms(&when::day_start(&now)?), ms(&now) + 1)?;
            Ok(format!(
                "{}\ntoday: {} segments, {} marks, {} without a tag",
                switch(&*screen, &now)?,
                today.segments,
                today.marks,
                today.untagged
            ))
        }
    }
}

/// The one yes. Nothing is written before it but what the store needs to say it is off; with the
/// tray's item turned off, the tray is started first, since nothing is captured without it.
fn on(here: &Here) -> Result<String> {
    ensure!(here.ready, NOT_RELEASED);
    let screen = (here.screen)()?;
    if !screen.is_on()? {
        ensure!(
            here.asker.can_ask(),
            "screen context turns on only with your yes in a window, and this computer cannot open one; it stays off"
        );
        let answer = here
            .asker
            .ask(&Ask::Confirm {
                title: TITLE,
                text: QUESTION,
                yes: YES,
            })
            .context("the window did not open; screen context stays off")?;
        if answer == Answer::No {
            return Ok("screen context: still off".into());
        }
    }
    if !here.tray.registered()? {
        here.tray.start().context("the tray did not start")?;
    }
    screen.set_on(true)?;
    Ok("screen context: on".into())
}

/// Off, leaving the tray; asks whether to delete it all unless `--delete` said so.
fn off(here: &Here, delete: bool) -> Result<String> {
    let screen = (here.screen)()?;
    screen.set_on(false)?;
    let delete = delete
        || here.asker.can_ask()
            && matches!(
                here.asker.ask(&Ask::Confirm {
                    title: TITLE,
                    text: DELETE_TOO,
                    yes: DELETE,
                }),
                Ok(Answer::Yes)
            );
    if delete {
        screen.forget_all()?;
        Ok("screen context: off, and everything it recorded is deleted".into())
    } else {
        Ok("screen context: off; what it recorded stays until you delete it".into())
    }
}

/// Exits with an error whenever nothing will be marked, so the tray's tick never lies.
fn mark(here: &mut Here, tag: Option<&str>) -> Result<String> {
    let tag = tag.map(word).transpose()?;
    let screen = (here.screen)()?;
    let now = ms(&here.now);
    if !screen.is_on()? {
        bail!("nothing marked: screen context is off");
    }
    if screen.paused_until(now)?.is_some() {
        bail!("nothing marked: screen context is paused");
    }
    ensure!(
        here.front.readable()?,
        "nothing marked: the window in front is not recorded"
    );
    screen.mark(now, tag)?;
    Ok("marked".into())
}

/// `brain tray`: `on` refuses until screen context is released, as `brain screen on` does.
pub fn tray(action: TrayAction, tray: &dyn LoginItem, ready: bool) -> Result<String> {
    match action {
        TrayAction::On => {
            ensure!(ready, "the tray is not released yet; nothing was started");
            tray.start()?;
            Ok("the tray is on, and starts at every login".into())
        }
        TrayAction::Off => {
            tray.stop()?;
            Ok(
                "the tray is off, and screen context stops with it; `brain tray on` brings it back"
                    .into(),
            )
        }
    }
}

/// `brain start`: the tray's item beside the daemon's, once screen context is released.
pub fn start_with_brain(tray: &dyn LoginItem, ready: bool) -> Result<bool> {
    if !ready {
        return Ok(false);
    }
    tray.start()?;
    Ok(true)
}

/// An update: the tray starts again where its item is registered; one the person hid stays hidden.
pub fn restart_with_brain(tray: &dyn LoginItem, ready: bool) -> Result<bool> {
    if !ready || !tray.registered()? {
        return Ok(false);
    }
    tray.start()?;
    Ok(true)
}
