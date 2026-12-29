//! `brain take-over`: the brain just installed takes over from a daemon still running, so that one
//! daemon of this brain is left, running the installed binary. The package, `scripts/install.sh`
//! and `brain update` run it. macOS only.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use brain::out::terminal;
use brain::update;
use brain_platform::dirs::Dirs;
use brain_platform::{process, service};

use crate::cli;
use crate::config::Config;
use crate::daemon::test_ms;

/// How long a daemon has to end when asked, again once killed, and the new one to start.
const WAIT: Duration = Duration::from_secs(5);
/// The longest all of it takes, whatever hangs: an installer waits on it.
const LIMIT: Duration = Duration::from_secs(60);
const LOOK_APART: Duration = Duration::from_millis(100);

pub fn run(dirs: &Dirs) -> anyhow::Result<()> {
    if !service::SUPPORTED {
        return Ok(());
    }
    give_up_after(test_ms("BRAIN_TEST_TAKE_OVER_LIMIT_MS").unwrap_or(LIMIT));
    let wait = test_ms("BRAIN_TEST_TAKE_OVER_WAIT_MS").unwrap_or(WAIT);
    let lock = dirs.data.join(brain_index::files::DAEMON_LOCK);
    let agent = cli::launchctl()?;
    let old = service::daemons(&lock)?;
    let own_item = match agent.has_own_item() {
        Ok(own) => own,
        Err(e) if old.is_empty() => return Err(e.into()),
        // A login item this brain may not change is left as it is; its daemon is still replaced.
        Err(_) => false,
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
    if loaded {
        // Before any daemon is ended, or launchd would start it again. A job that stays shows
        // when it is loaded, as for `brain start`.
        let _ = agent.boot_out();
    }
    end_all(|| service::daemons(&lock), service::end, wait)?;
    let refused = if loaded {
        cli::load_daemon(dirs).err()
    } else {
        None
    };
    if !loaded || refused.is_some() {
        process::detach(&exe, &["daemon".as_ref()])
            .with_context(|| format!("starting {}", exe.display()))?;
    }
    ensure!(
        until(|| service::daemons(&lock), |up| !up.is_empty(), wait)?,
        "the new daemon did not start; {}",
        log_of(&exe)
    );
    println!("restarted the daemon");
    if let Some(e) = refused {
        eprintln!(
            "{}",
            terminal(&format!(
                "it runs now, and macOS starts it again at your next login; loading it now was refused: {e:#}"
            ))
        );
    }
    Ok(())
}

fn log_of(exe: &Path) -> String {
    format!(
        "`{} daemon` in a terminal says why",
        process::shell_word(&exe.to_string_lossy())
    )
}

/// Ends the process if this has not finished within `limit`.
fn give_up_after(limit: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        eprintln!(
            "brain: take-over did not finish within {} s; restart this Mac to finish the update",
            limit.as_secs()
        );
        std::process::exit(1);
    });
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
}
