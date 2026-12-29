//! `brain take-over`: the brain just installed takes over from a daemon still running, so that one
//! daemon of this brain is left, running the installed binary. The package, `scripts/install.sh`
//! and `brain update` run it. macOS only.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use brain::out::terminal;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::{process, service};

use crate::cli;
use crate::config::Config;
use crate::daemon::test_ms;

/// How long a daemon has to end when asked, and again once killed.
const WAIT: Duration = Duration::from_secs(5);
/// How long the new daemon is watched for its store to open before it is left still starting.
const START: Duration = Duration::from_secs(20);
/// The longest all of it takes, whatever hangs: an installer waits on it.
const LIMIT: Duration = Duration::from_secs(60);
const LOOK_APART: Duration = Duration::from_millis(100);
const STILL_STARTING: &str = "brain's new daemon is still starting";

/// How far this has got, which says what the limit may leave behind.
enum Stage {
    /// Nothing has been ended.
    Untouched,
    /// Daemons may have been ended and no new one started: the brain to start one of.
    Owed(PathBuf),
    /// A new daemon has been started.
    Started,
}

pub fn run(dirs: &Dirs) -> anyhow::Result<()> {
    if !service::SUPPORTED {
        return Ok(());
    }
    let stage = Arc::new(Mutex::new(Stage::Untouched));
    give_up_after(LIMIT, Arc::clone(&stage));
    let lock = dirs.data.join(brain_index::files::DAEMON_LOCK);
    let agent = cli::launchctl()?;
    let old = service::daemons(&lock)?;
    let own_item = match agent.has_own_item() {
        Ok(own) => own,
        // A login item this brain may not change is left as it is; its daemon is still replaced.
        // One that cannot be read may be loaded, and would start the daemon again.
        Err(e) if service::is_refusal(&e) && !old.is_empty() => false,
        Err(e) => return Err(e).context("brain's daemon was left as it is"),
    };
    // Booted out with no way to load it again, the daemon would be gone.
    if own_item && !agent.reaches_login()? {
        ensure!(
            old.is_empty(),
            "brain's daemon still runs the release before this one, as this session cannot reach your desktop login; restart this Mac to finish the update"
        );
        return Ok(());
    }
    let loaded = own_item && agent.is_loaded()?;
    // A daemon the person stopped stays stopped.
    if old.is_empty() && !loaded {
        return Ok(());
    }
    // Nothing is ended without all a new daemon needs.
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    ensure!(
        exe.is_file(),
        "no install at {}, so brain's daemon was left as it is",
        exe.display()
    );
    Config::load(dirs).context("brain's daemon was left as it is")?;
    *at(&stage) = Stage::Owed(exe.clone());
    if loaded {
        // Before any daemon is ended, or launchd would start it again. A job that stays shows
        // when it is loaded, as for `brain start`.
        let _ = agent.boot_out();
    }
    let child = replace(
        || end_all(|| service::daemons(&lock), service::end, WAIT),
        || start_new(dirs, &exe, loaded, &stage),
    )?;
    let up = dirs.data.join(brain_index::files::DAEMON_UP);
    let started = watch(
        || service::daemons(&lock),
        || std::fs::read_to_string(&up).ok()?.parse().ok(),
        child.as_ref(),
        test_ms("BRAIN_TEST_TAKE_OVER_START_MS").unwrap_or(START),
    )?;
    match started {
        Start::Up => println!("restarted the daemon"),
        Start::Starting => println!("{STILL_STARTING}"),
        Start::Gone => bail!("the new daemon did not start; {}", log_of(&exe)),
    }
    Ok(())
}

/// Starts the new daemon: by the login item where it is `loaded`, else, or where that is refused,
/// by itself. Returns the process started by itself.
fn start_new(
    dirs: &Dirs,
    exe: &Path,
    loaded: bool,
    stage: &Mutex<Stage>,
) -> anyhow::Result<Option<JoinHandle<()>>> {
    let refused = if loaded {
        cli::load_daemon(dirs).err()
    } else {
        None
    };
    // Held over the start, so the limit never takes a daemon just started for one still owed.
    let mut stage = at(stage);
    let child = (!loaded || refused.is_some())
        .then(|| start_by_itself(exe))
        .transpose()
        .with_context(|| format!("starting {}", exe.display()))?;
    *stage = Stage::Started;
    if let Some(e) = refused {
        eprintln!(
            "{}",
            terminal(&format!(
                "brain's daemon was started by itself, as its login item was not loaded again: {e:#}"
            ))
        );
    }
    Ok(child)
}

fn start_by_itself(exe: &Path) -> io::Result<JoinHandle<()>> {
    process::detach(exe, &["daemon".as_ref()])
}

/// Ends the old daemons, then starts a new one whatever became of them: a new one waits behind one
/// that did not end, and none is not left.
fn replace<C>(
    end: impl FnOnce() -> anyhow::Result<()>,
    start: impl FnOnce() -> anyhow::Result<C>,
) -> anyhow::Result<C> {
    let ended = end();
    let started = start()?;
    ended?;
    Ok(started)
}

/// What became of the new daemon.
#[derive(Debug, PartialEq)]
enum Start {
    Up,
    Starting,
    Gone,
}

/// Watches for up to `wait` for a daemon that runs to have said, in `up`, that it opened the
/// store. `child` is the daemon's process where this one started it.
fn watch(
    mut daemons: impl FnMut() -> io::Result<Vec<u32>>,
    up: impl Fn() -> Option<u32>,
    child: Option<&JoinHandle<()>>,
    wait: Duration,
) -> io::Result<Start> {
    let end = Instant::now() + wait;
    let mut seen = false;
    loop {
        // Asked before the look, so a process that ends between the two is judged by the next.
        let ended = child.is_some_and(JoinHandle::is_finished);
        let running = daemons()?;
        if up().is_some_and(|pid| running.contains(&pid)) {
            return Ok(Start::Up);
        }
        if running.is_empty() && (seen || ended) {
            return Ok(Start::Gone);
        }
        seen |= !running.is_empty();
        if Instant::now() >= end {
            // A process of ours that has not ended may not have opened its lock yet.
            return Ok(if running.is_empty() && child.is_none() {
                Start::Gone
            } else {
                Start::Starting
            });
        }
        std::thread::sleep(LOOK_APART);
    }
}

fn log_of(exe: &Path) -> String {
    format!(
        "`{} daemon` in a terminal says why",
        process::shell_word(&exe.to_string_lossy())
    )
}

fn at(stage: &Mutex<Stage>) -> MutexGuard<'_, Stage> {
    stage.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends the process if this has not finished within `limit`, never with no daemon where one was
/// ended and none started yet.
fn give_up_after(limit: Duration, stage: Arc<Mutex<Stage>>) {
    std::thread::spawn(move || {
        wait_out(limit);
        let stage = at(&stage);
        let late = format!(
            "brain: take-over did not finish within {} s",
            limit.as_secs()
        );
        let code = match &*stage {
            Stage::Started => {
                println!("{STILL_STARTING}");
                0
            }
            Stage::Untouched => {
                eprintln!("{late}; restart this Mac to finish the update");
                1
            }
            Stage::Owed(exe) => {
                match start_by_itself(exe) {
                    Ok(_) => eprintln!(
                        "{late}; a new daemon was started so that brain is not left without one; restart this Mac to finish the update"
                    ),
                    Err(e) => eprintln!(
                        "{}",
                        terminal(&format!(
                            "{late}, and no new daemon could be started: {e}; restart this Mac to finish the update"
                        ))
                    ),
                }
                1
            }
        };
        std::process::exit(code);
    });
}

/// Returns once `limit` is up: in a debug build, once a test writes to the pipe it names.
fn wait_out(limit: Duration) {
    match std::env::var_os("BRAIN_TEST_TAKE_OVER_EXPIRE") {
        Some(pipe) if cfg!(debug_assertions) => drop(std::fs::read(pipe)),
        _ => std::thread::sleep(limit),
    }
}

/// Whether `done` became true of the daemons within `wait`.
fn until(
    mut daemons: impl FnMut() -> io::Result<Vec<u32>>,
    done: impl Fn(&[u32]) -> bool,
    wait: Duration,
) -> io::Result<bool> {
    let end = Instant::now() + wait;
    loop {
        if done(&daemons()?) {
            return Ok(true);
        }
        if Instant::now() >= end {
            return Ok(false);
        }
        std::thread::sleep(LOOK_APART);
    }
}

/// Asks every daemon to end, then kills whatever is left.
fn end_all(
    mut daemons: impl FnMut() -> io::Result<Vec<u32>>,
    end: impl Fn(u32, bool),
    wait: Duration,
) -> anyhow::Result<()> {
    for force in [false, true] {
        for pid in daemons()? {
            end(pid, force);
        }
        if until(&mut daemons, |up| up.is_empty(), wait)? {
            return Ok(());
        }
    }
    bail!("brain's daemon did not end")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn a_daemon_that_outlives_the_kill_is_said() {
        let signals = RefCell::new(Vec::new());
        let ended = end_all(
            || Ok(vec![7]),
            |pid, force| signals.borrow_mut().push((pid, force)),
            Duration::ZERO,
        );
        assert_eq!(ended.unwrap_err().to_string(), "brain's daemon did not end");
        assert_eq!(*signals.borrow(), [(7, false), (7, true)]);
    }

    /// A new daemon's child, one that has ended or one that has not until the sender is dropped.
    fn child(ended: bool) -> (std::sync::mpsc::Sender<()>, JoinHandle<()>) {
        let (stay, gone) = std::sync::mpsc::channel::<()>();
        let child = std::thread::spawn(move || {
            let _ = gone.recv();
        });
        if ended {
            drop(stay);
            while !child.is_finished() {
                std::thread::yield_now();
            }
            return (std::sync::mpsc::channel().0, child);
        }
        (stay, child)
    }

    /// Watches looks that see `seen` in turn, and the last one from then on, for no time at all
    /// unless `long`.
    fn watched(
        seen: &[&[u32]],
        up: Option<u32>,
        child: Option<&JoinHandle<()>>,
        long: bool,
    ) -> Start {
        let mut looks = seen.iter();
        let mut last: &[u32] = &[];
        let wait = if long {
            Duration::from_secs(3600)
        } else {
            Duration::ZERO
        };
        watch(
            || {
                last = looks.next().copied().unwrap_or(last);
                Ok(last.to_vec())
            },
            || up,
            child,
            wait,
        )
        .unwrap()
    }

    #[test]
    fn only_the_word_of_a_daemon_that_runs_says_it_is_up() {
        assert_eq!(watched(&[&[7]], Some(7), None, false), Start::Up);
        assert_eq!(watched(&[&[7]], Some(9), None, false), Start::Starting);
        assert_eq!(watched(&[&[7]], None, None, false), Start::Starting);
    }

    #[test]
    fn a_running_daemon_is_waited_for_until_it_says_it_is_up() {
        let looks = std::cell::Cell::new(0);
        let started = watch(
            || {
                looks.set(looks.get() + 1);
                Ok(vec![7])
            },
            || (looks.get() > 2).then_some(7),
            None,
            Duration::from_secs(3600),
        );
        assert_eq!(started.unwrap(), Start::Up);
    }

    #[test]
    fn a_daemon_seen_and_then_gone_did_not_start() {
        assert_eq!(watched(&[&[], &[7], &[]], None, None, true), Start::Gone);
    }

    #[test]
    fn a_daemon_never_seen_is_still_starting_only_while_its_process_runs() {
        let (_stay, running) = child(false);
        assert_eq!(
            watched(&[&[]], None, Some(&running), false),
            Start::Starting
        );
        let (_none, ended) = child(true);
        assert_eq!(watched(&[&[]], None, Some(&ended), true), Start::Gone);
        assert_eq!(watched(&[&[]], None, None, false), Start::Gone);
    }

    #[test]
    fn a_new_daemon_is_started_even_where_an_old_one_did_not_end() {
        let started = std::cell::Cell::new(false);
        let done = replace(
            || bail!("brain's daemon did not end"),
            || {
                started.set(true);
                Ok(())
            },
        );
        assert!(started.get());
        assert_eq!(done.unwrap_err().to_string(), "brain's daemon did not end");
    }
}
