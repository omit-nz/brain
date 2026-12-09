//! Sources: each due source's program run on a thread of its own, and each finished run taken
//! into the store by the daemon loop, so a slow source never delays another or a save.

use std::collections::HashMap;
use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, anyhow, bail, ensure};
use brain::out::terminal;
use brain_index::activity::Activity;
use brain_index::items::{self, End, FLOOD, Line, Outcome, Run, read_run, trace_id};
use brain_index::people::is_silent;
use brain_index::store::{Feed, SOURCES, Store};
use brain_note::holds_secret;
use brain_platform::dialog::{self, Answer};
use brain_platform::dirs::Dirs;
use brain_platform::process::{self, EndRequest, Ended, Hold, Ran, Stderr, Stop};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::cli::plural;
use crate::daemon::{self, test_ms};
use crate::{requests, usage};

/// No source runs more often than every this many minutes.
pub const LEAST_MINS: u32 = 5;
/// How often a source runs when the person names no interval, in minutes.
pub const EVERY_MINS: u32 = 15;
/// The longest a source's name is.
pub const NAME_CHARS: usize = 40;
/// The name no source is given: it is kept for brain's own rollouts.
const RESERVED: &str = "rollouts";
/// The one file a source request is left in.
pub const REQUEST: &str = "source.json";
/// The store's key for what the last source window came to, until a source tool says it.
const RESULT: &str = "source.result";
/// A run still going after this long is killed and counted as failed.
pub const LIMIT: Duration = Duration::from_secs(300);
/// A source that has failed this many runs in a row is said until a run is taken.
pub const FAILED_TO_SAY: i64 = 3;

/// A run that ended, sent back to the loop to be taken.
struct Finished {
    feed: i64,
    name: String,
    started_from: Option<String>,
    ran: Result<Run, End>,
}

pub struct Runner<'a> {
    home: PathBuf,
    version: String,
    /// The sources running, each with what ends its run.
    running: HashMap<i64, Stop>,
    end: &'a EndRequest,
    /// Defers a stop while a source runs, so the runner can end the run first.
    held: Option<Hold<'a>>,
    sent: Sender<Finished>,
    finished: Receiver<Finished>,
}

/// The environment a source's program gets: the person's home, the system's search path and
/// what it needs of the system to run, and the cursor its last taken run printed.
pub fn env(home: &Path, cursor: Option<&str>) -> Vec<(&'static str, OsString)> {
    let mut env = process::system_env(home);
    env.push(("BRAIN_SOURCE_CURSOR", cursor.unwrap_or_default().into()));
    env
}

/// How long a source's run may take, which a debug build lets `BRAIN_TEST_SOURCE_LIMIT_MS` set.
fn limit() -> Duration {
    test_ms("BRAIN_TEST_SOURCE_LIMIT_MS").unwrap_or(LIMIT)
}

/// A source request: what the person is asked, and when.
#[derive(Debug, Serialize, Deserialize)]
pub struct SourceRequest {
    pub at: Timestamp,
    pub ask: SourceAsk,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SourceAsk {
    Add {
        name: String,
        command: Vec<String>,
        personal: bool,
        every_mins: u32,
    },
    Remove {
        name: String,
    },
}

/// A command as the key check reads it: its arguments joined with spaces.
fn spelled(command: &[String]) -> String {
    command.join(" ")
}

/// A command as the person reads it: an argument that is empty or holds any space, a quote or a
/// backslash is quoted as a shell quotes it, so two commands that run apart never read alike.
fn quoted(command: &[String]) -> String {
    let quote = |c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '\\');
    let argument = |a: &String| match a.is_empty() || a.contains(quote) {
        true => format!("'{}'", a.replace('\'', r"'\''")),
        false => a.clone(),
    };
    command.iter().map(argument).collect::<Vec<_>>().join(" ")
}

/// What no argument of a command may hold, since the window shows it as it will run: a control,
/// a break or space other than the plain one, or what shows as nothing, as names read it.
fn unshowable(c: char) -> bool {
    c.is_control() || c.is_whitespace() && c != ' ' || is_silent(c)
}

/// Refuses a name no source is given, whether added or removed.
fn check_name(name: &str) -> anyhow::Result<()> {
    let mut chars = name.chars();
    ensure!(
        chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && name.len() <= NAME_CHARS
            && name != RESERVED,
        "a source's name is 1 to {NAME_CHARS} lowercase letters, digits and dashes, starting \
         with a letter or digit, and not {RESERVED}"
    );
    Ok(())
}

/// The source `name`, which brain holds.
fn named(store: &Store, name: &str) -> anyhow::Result<Feed> {
    store
        .feed(name)?
        .context("brain has no source by that name")
}

/// Whether a yes to `command` for the source `held` is a new yes to one held since a restore: its
/// name alone, or its own command.
fn restoring(held: &Feed, command: &[String]) -> bool {
    held.held_restored && (command.is_empty() || command == held.command)
}

/// Leaves a request for the daemon to ask the person, in a window, whether to add the source
/// `name` running `command` every `every` minutes; a name alone for a source held since a restore
/// asks for a new yes to it as it was. Refused before any window when the source could not be
/// added; with no daemon to show the window it fails with `no_daemon`, worded for whoever asked.
pub fn ask_add(
    dirs: &Dirs,
    name: &str,
    command: Vec<String>,
    personal: bool,
    every: Option<u32>,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    check_name(name)?;
    let store = Store::open(&dirs.data)?;
    // A purge still owed for a source removed under this name would take the new one's traces.
    ensure!(
        !store.owed_purges(true)?.contains(&trace_id(name, "")),
        "brain is still clearing the last {name}; try again shortly"
    );
    let (command, personal, every_mins) = match store.feed(name)? {
        Some(held) if restoring(&held, &command) => (held.command, held.personal, held.every_mins),
        Some(held) if !command.is_empty() && command != held.command => {
            bail!("a source named {name} runs another command; remove it first")
        }
        Some(_) => bail!("{name} is already added"),
        None => (command, personal, every.unwrap_or(EVERY_MINS)),
    };
    ensure!(
        every_mins >= LEAST_MINS,
        "no source runs more often than every {LEAST_MINS} minutes: every_minutes is at least \
         {LEAST_MINS} minutes"
    );
    ensure!(!command.is_empty(), "a source needs a command to run");
    ensure!(
        !command.iter().any(|a| a.contains(unshowable)),
        "a command's arguments hold no control characters, no break or space but the plain one, and \
         nothing that shows as nothing"
    );
    ensure!(
        !command.iter().any(|a| holds_secret(a)) && !holds_secret(&spelled(&command)),
        "the command holds a key; keep keys in the Keychain or a password manager, not in the \
         command"
    );
    let ask = SourceAsk::Add {
        name: name.into(),
        command,
        personal,
        every_mins,
    };
    leave(dirs, ask, now, no_daemon)
}

/// Leaves a request for the daemon to ask the person, in a window, whether to remove the source
/// `name` and delete what it read; refused before any window as `ask_add` refuses.
pub fn ask_remove(
    dirs: &Dirs,
    name: &str,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    check_name(name)?;
    named(&Store::open(&dirs.data)?, name)?;
    leave(
        dirs,
        SourceAsk::Remove { name: name.into() },
        now,
        no_daemon,
    )
}

/// Leaves `ask` for the daemon, once there is a window to ask it in and none waits already.
fn leave(
    dirs: &Dirs,
    ask: SourceAsk,
    now: Timestamp,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    let doing = match ask {
        SourceAsk::Add { .. } => "adding",
        SourceAsk::Remove { .. } => "removing",
    };
    ensure!(
        dialog::supported(),
        "{doing} a source needs a window, which is macOS only at first"
    );
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    ensure!(
        !requests::waiting(dirs, REQUEST),
        "a source window is already waiting"
    );
    requests::write(dirs, REQUEST, &SourceRequest { at: now, ask })
}

/// The title, text and button of the window that asks `ask`.
pub fn window(
    dirs: &Dirs,
    ask: &SourceAsk,
) -> anyhow::Result<(&'static str, String, &'static str)> {
    Ok(match ask {
        SourceAsk::Add {
            name,
            command,
            every_mins,
            ..
        } => {
            let text = format!(
                "Let brain run the source {name:?} every {every_mins} minutes?\n\n{}\n\nWhat it \
                 reads stays private to you. Keep its keys in the Keychain or a password manager, \
                 never in the command.",
                quoted(command)
            );
            ("Add this source?", text, "Add")
        }
        SourceAsk::Remove { name } => {
            let store = Store::open(&dirs.data)?;
            let items = store.source_ids(named(&store, name)?.id)?.len();
            let text = format!(
                "brain will stop running {name} and delete the {} it read from it.",
                plural(items, "item")
            );
            ("Remove this source?", text, "Remove")
        }
    })
}

/// Acts on a window's answer: the one place a source is added or removed, or held since a
/// restore lets go. What it came to.
pub fn answered(
    dirs: &Dirs,
    ask: &SourceAsk,
    answer: Answer,
    now: Timestamp,
) -> anyhow::Result<String> {
    if answer == Answer::No {
        return Ok("not now".into());
    }
    let store = Store::open(&dirs.data)?;
    match ask {
        SourceAsk::Add {
            name,
            command,
            personal,
            every_mins,
        } => {
            match store.feed(name)? {
                Some(held) if restoring(&held, command) => store.lift_restore_hold(held.id)?,
                // A name held otherwise is refused by the store.
                _ => {
                    store.add_feed(name, command, *every_mins, *personal, now)?;
                }
            }
            Ok(format!("added {name}"))
        }
        // A run of it still going is not taken: its source is gone.
        SourceAsk::Remove { name } => {
            store.remove_feed(named(&store, name)?.id)?;
            Ok(format!("removed {name}"))
        }
    }
}

/// Keeps what a source window came to for the next source tool to say.
pub fn keep(dirs: &Dirs, outcome: &str) -> anyhow::Result<()> {
    Store::open(&dirs.data)?.set_meta(RESULT, outcome)
}

/// `reply`, after what the last source window came to when that is still to be said: what a
/// source tool answers, refused or not.
pub fn after_last(dirs: &Dirs, reply: anyhow::Result<String>) -> anyhow::Result<String> {
    let Some(last) = Store::open(&dirs.data)?.take_meta(RESULT)? else {
        return reply;
    };
    let last = format!("the last source window: {last}");
    reply
        .map(|r| format!("{last}\n{r}"))
        .map_err(|e| anyhow!("{last}\n{e:#}"))
}

/// Makes the source `name` personal at once: what traces and misses hold of its items' plain ids
/// goes first, so a failure leaves everything as it was, then the store keeps no words or plain
/// ids of it. What to tell the agent.
pub fn make_personal(dirs: &Dirs, name: &str) -> anyhow::Result<String> {
    let store = Store::open(&dirs.data)?;
    let feed = named(&store, name)?;
    let traced: Vec<String> = store
        .source_ids(feed.id)?
        .iter()
        .map(|id| trace_id(name, id))
        .collect();
    brain_reflex::purge(&dirs.data, &traced)?;
    Activity::open(&usage::store(dirs))?.purge_misses(&traced)?;
    Ok(match store.make_personal(feed.id)? {
        true => format!(
            "{name} is personal now: brain keeps no title, gist, link or id of its items as they \
             were sent"
        ),
        false => format!("{name} is already personal"),
    })
}

/// What a run that ended printed, read with `key`; how it ended when that was not exit code 0.
fn read(ran: Ran, key: &[u8; 32]) -> Result<Run, End> {
    match ran.ended {
        Ended::Exit(0) => String::from_utf8(ran.stdout)
            .map(|out| read_run(&out, key))
            .map_err(|_| End::Unreadable),
        Ended::Exit(code) => Err(End::Exit(code)),
        Ended::Signal => Err(End::Signal),
        Ended::TimedOut => Err(End::TimedOut),
        Ended::TooMuchOutput => Err(End::TooMuchOutput),
    }
}

/// Runs `command` once as the daemon runs a source, with its standard error shown, and says what
/// brain would take of it, and whether it would take the run. It opens no store and writes
/// nothing. Interrupted, it ends the source and then itself, as the interrupt would.
pub fn check(command: &[String], home: &Path) -> anyhow::Result<(String, bool)> {
    let end = EndRequest::listen().context("listening for an interrupt")?;
    let _held = end.hold();
    let ran = interruptible(&end, |stop| {
        process::run_child(command, &env(home, None), limit(), Stderr::Inherit, stop)
    })
    .with_context(|| End::NotStarted.to_string())?;
    // Nothing read here is kept, so its content hashes need no store's key.
    let mut report = Vec::new();
    let (ended, taken) = match read(ran, &[0; 32]) {
        Ok(run) => {
            let held = items::held(&run.lines).is_some();
            for line in run.lines {
                report.push(match line {
                    Line::Record(r) => format!(
                        "record {}: at {}, {}, {}",
                        r.id,
                        r.at.map_or("null".into(), |at| at.to_string()),
                        plural(r.about.len(), "key"),
                        plural(r.measures.len(), "measure"),
                    ),
                    Line::Bad { line, why } => format!("line {line}: {why}"),
                    Line::Newer { line, what } => {
                        format!("line {line}: what this brain does not know, {what}")
                    }
                });
            }
            match run.cursor {
                Some(cursor) => {
                    report.push(format!("cursor {cursor}"));
                    // A run is read only when it exited with 0.
                    (End::Exit(0), !held)
                }
                None => (End::NoCursor, false),
            }
        }
        Err(end) => (end, false),
    };
    report.push(format!("ended: {ended}"));
    report.push("nothing was written".into());
    Ok((report.join("\n"), taken))
}

/// Sets its flag when dropped.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Runs `run` with a `Stop` that an interrupt of `end` fires, so an interrupted run ends its
/// source and a stop once it is over does nothing.
fn interruptible<T>(end: &EndRequest, run: impl FnOnce(&Stop) -> T) -> T {
    let stop = Stop::default();
    let over = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::SeqCst) && !end.asked() {
                thread::sleep(Duration::from_millis(50));
            }
            stop.now();
        });
        // Set however the run ends, a panic included, or the scope would wait for an interrupt.
        let _over = Over(&over);
        run(&stop)
    })
}

/// The length of one of `every_mins`' minutes.
fn minute() -> Duration {
    test_ms("BRAIN_TEST_MINUTE_MS").unwrap_or(Duration::from_secs(60))
}

/// Whether `feed` printed what the brain at `version` does not know; a later brain runs it again.
fn held_newer(feed: &Feed, version: &str) -> bool {
    feed.held_newer.as_deref() == Some(version)
}

/// How long until `feed` is due, zero when it is; `None` while it is held. A clock set back
/// before its last start leaves it due, so no source waits out the gap.
fn due_in(feed: &Feed, version: &str, now: Timestamp) -> Option<Duration> {
    if feed.held_restored || held_newer(feed, version) {
        return None;
    }
    let every = minute() * feed.every_mins.max(LEAST_MINS);
    let since = feed.last_tried.map_or(Ok(Duration::MAX), |tried| {
        Duration::try_from(now.duration_since(tried))
    });
    Some(every.saturating_sub(since.unwrap_or(Duration::MAX)))
}

/// Whether `feed` is due and not held.
fn is_due(feed: &Feed, version: &str, now: Timestamp) -> bool {
    due_in(feed, version, now) == Some(Duration::ZERO)
}

/// This brain's version as sources see it, which a debug build lets `BRAIN_TEST_VERSION` replace.
fn this_brain(version: &str) -> String {
    cfg!(debug_assertions)
        .then(|| std::env::var("BRAIN_TEST_VERSION").ok())
        .flatten()
        .unwrap_or_else(|| version.to_string())
}

/// Runs the program of `feed` once, with its output read with `key`; how the run ended when it
/// was not read.
fn execute(feed: &Feed, home: &Path, key: &[u8; 32], stop: &Stop) -> Result<Run, End> {
    match process::run_child(
        &feed.command,
        &env(home, feed.cursor.as_deref()),
        limit(),
        Stderr::Drop,
        stop,
    ) {
        Ok(ran) => read(ran, key),
        Err(e) => {
            say(&feed.name, &format!("{}: {e}", End::NotStarted));
            Err(End::NotStarted)
        }
    }
}

/// `execute`, with a panic counted as a run brain could not keep, as the panic hook says it.
fn execute_counted(feed: &Feed, home: &Path, key: &[u8; 32], stop: &Stop) -> Result<Run, End> {
    let ran = || {
        let ran = execute(feed, home, key, stop);
        if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_RUN_PANICS").is_some() {
            panic!("BRAIN_TEST_RUN_PANICS is set");
        }
        ran
    };
    catch_unwind(AssertUnwindSafe(ran)).unwrap_or(Err(End::NotKept))
}

/// Takes a run of the source `feed` that started from `from`, and says what it came to; a run
/// the store could not keep is counted as failed, as any failed run is.
fn take(
    store: &Store,
    feed: i64,
    from: Option<&str>,
    ran: Result<Run, End>,
    version: &str,
    now: Timestamp,
) -> anyhow::Result<String> {
    Ok(match items::take(store, feed, from, ran, version, now) {
        Ok(Some(Outcome::Taken(c))) => format!(
            "{} taken, {} unchanged, {} refused",
            c.taken, c.unchanged, c.refused
        ),
        Ok(Some(Outcome::HeldNewer(what))) => {
            format!("held for a brain update, it printed {what}")
        }
        Ok(Some(Outcome::Failed(end))) => format!("failed, {end}"),
        Ok(None) => "not taken, the source changed while it ran".into(),
        // Rolled back, and counted as any failed run is.
        Err(e) => {
            let end = End::NotKept;
            items::take(store, feed, from, Err(end), version, now)?;
            format!("failed, {end}: {e:#}")
        }
    })
}

/// Runs each source that is due and not held once, in turn and in this process, takes it as the
/// daemon does, and says how many ran. For a process that holds the writer lock; an interrupt
/// ends the source running and the process, and takes nothing.
pub fn run_due_once(store: &Store, home: &Path, now: Timestamp) -> anyhow::Result<usize> {
    let version = this_brain(env!("CARGO_PKG_VERSION"));
    let end = EndRequest::listen().context("listening for an interrupt")?;
    let _held = end.hold();
    let mut ran = 0;
    for feed in store.feeds()? {
        // An interrupt that came while the last run was taken starts nothing and marks nothing.
        if end.asked() {
            break;
        }
        if !is_due(&feed, &version, now) {
            continue;
        }
        // Before it runs, as the daemon does.
        store.tried(feed.id, now)?;
        let key = store.item_key()?;
        let run = interruptible(&end, |stop| execute_counted(&feed, home, &key, stop));
        // The hold ends with this function, and the interrupt with it.
        if end.asked() {
            break;
        }
        say(
            &feed.name,
            &take(store, feed.id, feed.cursor.as_deref(), run, &version, now)?,
        );
        ran += 1;
    }
    Ok(ran)
}

/// What the person is told of the sources: one line for each that keeps failing, is held, or
/// flooded.
fn notice(feeds: &[Feed], version: &str) -> anyhow::Result<Vec<String>> {
    let mut lines = Vec::new();
    for feed in feeds {
        let name = &feed.name;
        if feed.failed_runs >= FAILED_TO_SAY {
            let end = feed
                .last_end
                .as_deref()
                .with_context(|| format!("the source {name} failed with no end kept"))?;
            lines.push(format!(
                "the source {name} keeps failing; how its last run ended: {end}"
            ));
        }
        if held_newer(feed, version) {
            lines.push(format!(
                "the source {name} printed what this brain does not know, so it needs a brain update"
            ));
        }
        if feed.held_restored {
            lines.push(format!(
                "brain was restored from a copy, so the source {name} waits for a new yes to run: {}",
                quoted(&feed.command)
            ));
        }
        if feed.flooded {
            lines.push(format!(
                "the source {name} printed more than {FLOOD} records in its last run"
            ));
        }
    }
    Ok(lines)
}

/// Says `said` of the source `name`.
fn say(name: &str, said: &str) {
    eprintln!("{}", terminal(&format!("source {name}: {said}")));
}

impl<'a> Runner<'a> {
    /// `home` is the person's home folder; `version` is this brain's, which a debug build lets
    /// `BRAIN_TEST_VERSION` replace; `end` is the process's, held while a source runs.
    pub fn start(home: PathBuf, version: &'static str, end: &'a EndRequest) -> Runner<'a> {
        let version = this_brain(version);
        let (sent, finished) = mpsc::channel();
        Runner {
            home,
            version,
            running: HashMap::new(),
            end,
            held: None,
            sent,
            finished,
        }
    }

    /// Takes every finished run, starts every due source, and says the sources that need the
    /// person; then how long until a source is due, `None` when none will be. Never waits on a
    /// run.
    pub fn turn(&mut self, store: &Store, now: Timestamp) -> anyhow::Result<Option<Duration>> {
        for run in self.finished.try_iter() {
            self.running.remove(&run.feed);
            let from = run.started_from.as_deref();
            let said = take(store, run.feed, from, run.ran, &self.version, now)?;
            say(&run.name, &said);
        }
        // With no source running, a stop ends the process at once, as one with no sources would.
        if self.running.is_empty() {
            self.held = None;
        }
        let mut feeds = store.feeds()?;
        // A source removed while it runs is ended, not left to read on until its time limit.
        for (id, stop) in &self.running {
            if !feeds.iter().any(|feed| feed.id == *id) {
                stop.now();
            }
        }
        for feed in &mut feeds {
            if !self.running.contains_key(&feed.id) && is_due(feed, &self.version, now) {
                // Before it runs, so a run that cannot be taken never makes it due again early.
                store.tried(feed.id, now)?;
                feed.last_tried = Some(now);
                self.run(feed.clone(), store.item_key()?);
            }
        }
        match notice(&feeds, &self.version)?.join("\n") {
            lines if lines.is_empty() => store.withdraw(SOURCES)?,
            lines => store.raise(SOURCES, &lines)?,
        }
        Ok(self.soonest(&feeds, now))
    }

    /// How long until a source not running is due, or one running falls due. A run that
    /// outlasts its source's every is waited for, not polled.
    fn soonest(&self, feeds: &[Feed], now: Timestamp) -> Option<Duration> {
        feeds
            .iter()
            .filter_map(|feed| {
                let left = due_in(feed, &self.version, now)?;
                (!left.is_zero() || !self.running.contains_key(&feed.id)).then_some(left)
            })
            .min()
    }

    /// Runs `feed` once on a thread of its own, read there with `key`, its end sent to the loop.
    fn run(&mut self, feed: Feed, key: [u8; 32]) {
        let stop = Stop::default();
        self.held.get_or_insert_with(|| self.end.hold());
        self.running.insert(feed.id, stop.clone());
        let home = self.home.clone();
        let sent = self.sent.clone();
        thread::spawn(move || {
            // A panic is said by the panic hook and counted, so the source runs again.
            let ran = execute_counted(&feed, &home, &key, &stop);
            // A run the loop never takes, once the daemon stops or starts over, kept nothing:
            // the cursor has not moved, so the next run prints the same again.
            let _ = sent.send(Finished {
                feed: feed.id,
                name: feed.name,
                started_from: feed.cursor,
                ran,
            });
        });
    }
}

/// Whatever ends the daemon's work, no source it started runs on without its time limit. The hold
/// ends after the stops, so a stop asked meanwhile ends the process once no source runs.
impl Drop for Runner<'_> {
    fn drop(&mut self) {
        for stop in self.running.values() {
            stop.now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-08T12:00:00Z";

    fn now() -> Timestamp {
        NOW.parse().unwrap()
    }

    fn minutes_ago(m: i64) -> Option<Timestamp> {
        Some(now() - jiff::SignedDuration::from_mins(m))
    }

    fn feed(id: i64) -> Feed {
        Feed {
            id,
            name: format!("source{id}"),
            personal: false,
            command: vec!["/bin/true".into()],
            every_mins: 15,
            cursor: None,
            held_newer: None,
            held_restored: false,
            failed_runs: 0,
            last_end: None,
            flooded: false,
            last_tried: None,
        }
    }

    #[test]
    fn a_source_is_due_every_its_minutes_from_its_last_start() {
        let mut f = feed(1);
        assert_eq!(due_in(&f, "1.2.3", now()), Some(Duration::ZERO));
        f.last_tried = minutes_ago(10);
        assert_eq!(
            due_in(&f, "1.2.3", now()),
            Some(Duration::from_secs(5 * 60))
        );
        f.last_tried = minutes_ago(15);
        assert_eq!(due_in(&f, "1.2.3", now()), Some(Duration::ZERO));
    }

    #[test]
    fn no_source_is_due_more_often_than_the_least() {
        let mut f = feed(1);
        f.every_mins = 1;
        f.last_tried = minutes_ago(2);
        assert_eq!(
            due_in(&f, "1.2.3", now()),
            Some(Duration::from_secs(3 * 60))
        );
    }

    #[test]
    fn a_clock_set_back_leaves_a_source_due() {
        let mut f = feed(1);
        f.last_tried = minutes_ago(-60);
        assert_eq!(due_in(&f, "1.2.3", now()), Some(Duration::ZERO));
    }

    #[test]
    fn a_held_source_is_never_due_until_brain_is_updated_or_it_is_said_yes_to() {
        let mut f = feed(1);
        f.held_newer = Some("1.2.3".into());
        assert_eq!(due_in(&f, "1.2.3", now()), None);
        assert_eq!(due_in(&f, "1.2.4", now()), Some(Duration::ZERO));
        let mut f = feed(1);
        f.held_restored = true;
        assert_eq!(due_in(&f, "1.2.3", now()), None);
    }

    #[test]
    fn the_soonest_is_the_next_due_or_running_source_still_to_fall_due() {
        let end = EndRequest::listen().unwrap();
        let mut r = Runner::start(PathBuf::from("/home/someone"), "1.2.3", &end);
        let mut later = feed(1);
        later.last_tried = minutes_ago(5);
        let mut sooner = feed(2);
        sooner.last_tried = minutes_ago(14);
        assert_eq!(
            r.soonest(&[later.clone(), sooner.clone()], now()),
            Some(Duration::from_secs(60))
        );
        r.running.insert(2, Stop::default());
        assert_eq!(
            r.soonest(&[later.clone(), sooner.clone()], now()),
            Some(Duration::from_secs(60))
        );
        // Running past its due time, it is waited for rather than woken for every turn.
        sooner.last_tried = minutes_ago(20);
        assert_eq!(
            r.soonest(&[later.clone(), sooner.clone()], now()),
            Some(Duration::from_secs(10 * 60))
        );
        r.running.clear();
        assert_eq!(r.soonest(&[later, sooner], now()), Some(Duration::ZERO));
        let mut held = feed(3);
        held.held_restored = true;
        assert_eq!(r.soonest(&[held], now()), None);
    }

    #[test]
    fn the_notice_names_each_source_that_needs_the_person() {
        let mut failing = feed(1);
        failing.failed_runs = FAILED_TO_SAY - 1;
        failing.last_end = Some("exit code 3".into());
        assert!(
            notice(std::slice::from_ref(&failing), "1.2.3")
                .unwrap()
                .is_empty()
        );
        failing.failed_runs = FAILED_TO_SAY;
        let mut newer = feed(2);
        newer.held_newer = Some("1.2.3".into());
        let mut restored = feed(3);
        restored.held_restored = true;
        restored.command = vec!["/bin/tool".into(), "--since".into(), "1 hour".into()];
        let mut flooded = feed(4);
        flooded.flooded = true;
        assert_eq!(
            notice(&[failing, newer, restored, flooded, feed(5)], "1.2.3").unwrap(),
            [
                "the source source1 keeps failing; how its last run ended: exit code 3",
                "the source source2 printed what this brain does not know, so it needs a brain update",
                "brain was restored from a copy, so the source source3 waits for a new yes to run: /bin/tool --since '1 hour'",
                "the source source4 printed more than 10000 records in its last run",
            ]
        );
    }

    #[test]
    fn the_window_shows_each_argument_apart() {
        let ask = SourceAsk::Add {
            name: "errors".into(),
            command: [
                "tool", "a b", "it's", r#"x"y"#, r"c:\x", "", "a\u{a0}b", "--since",
            ]
            .map(String::from)
            .to_vec(),
            personal: false,
            every_mins: 15,
        };
        let (title, text, yes) = window(&Dirs::from_home(Path::new("/nowhere")), &ask).unwrap();
        assert_eq!((title, yes), ("Add this source?", "Add"));
        assert!(
            text.contains(&format!(
                r#"tool 'a b' 'it'\''s' 'x"y' 'c:\x' '' 'a{}b' --since"#,
                '\u{a0}'
            )),
            "{text}"
        );
    }

    #[test]
    fn a_hold_from_an_older_version_is_not_said() {
        let mut f = feed(1);
        f.held_newer = Some("1.2.2".into());
        assert!(notice(&[f], "1.2.3").unwrap().is_empty());
    }

    #[test]
    fn a_failing_source_with_no_end_kept_is_an_error() {
        let mut f = feed(1);
        f.failed_runs = FAILED_TO_SAY;
        assert!(notice(&[f], "1.2.3").is_err());
    }

    #[test]
    fn a_source_gets_its_cursor_or_an_empty_one() {
        let home = Path::new("/home/someone");
        let cursor = |env: Vec<(&'static str, OsString)>| {
            env.into_iter()
                .find(|(name, _)| *name == "BRAIN_SOURCE_CURSOR")
                .map(|(_, value)| value)
        };
        assert_eq!(cursor(env(home, Some("page-2"))), Some("page-2".into()));
        assert_eq!(cursor(env(home, None)), Some("".into()));
    }
}
