//! `brain open`: asks the daemon for a launch file and hands it to the default browser for `http`.
//! The code, the address and the file's path go in no argument but the browser's one file, in no
//! log line and in no error. Only a person at a terminal is ever shown an address, and only when
//! the page did not load.

use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use brain_platform::dirs::Dirs;
use brain_platform::ipc::{self, ConnectError};
use brain_platform::service;
use serde_json::{Value, json};

use crate::callers;
use crate::daemon;
use crate::out::terminal;

const NOT_RUNNING: &str = "brain is not running; run `brain daemon`, then ask again";
const OLDER: &str = "brain is running an older release: restart brain";
/// Of a daemon with no endpoint: an older release, or one whose endpoint did not start. Only a
/// daemon that runs as a service has a log.
const NO_ENDPOINT: &str = "brain is running but cannot be asked for its page; restart brain, and if that does not help its log says why";
/// The same where no service may run this brain: on Linux and Windows, and on macOS in a home
/// that is not the account's own, or where the login item is another brain's.
const NO_ENDPOINT_BY_HAND: &str = "brain is running but cannot be asked for its page; restart brain, and if that does not help stop it and run `brain daemon` in a terminal, which prints why";

/// How long a daemon not started here may go without a control endpoint, on every system: one just
/// starting, or between two releases with its lock free for a moment while the next release takes
/// it, looks the same at first. Only one still down after it is started, so a hand over is never
/// cut short and no login agent is loaded beside a brain run by hand.
const OLDER_WAIT: Duration = Duration::from_secs(2);
/// How long a daemon this call started has to answer.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long a person at a terminal waits for the page to load before an address is printed.
const LOAD_WAIT: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// One of the waits, or what a test set `BRAIN_OPEN_WAIT_MS` to in a debug build.
fn wait(default: Duration) -> Duration {
    brain_platform::debug::var("BRAIN_OPEN_WAIT_MS")
        .and_then(|ms| ms.to_str()?.parse().ok())
        .map_or(default, Duration::from_millis)
}

/// Opens `view`, `status` when none is named, in the person's browser.
pub fn run(dirs: &Dirs, view: Option<&str>) -> anyhow::Result<()> {
    // Until task 5 adds `setup`, every unnamed open is the status view.
    let view = view.unwrap_or("status");
    // The log of a daemon this call started, once it has.
    let mut started = None;
    let opened = asked(dirs, &json!({ "open": view }), view, &mut started, true)?;
    let (Some(file), Some(id), Some(_)) = (
        opened["file"].as_str(),
        opened["id"].as_str(),
        opened["port"].as_u64(),
    ) else {
        bail!(OLDER);
    };
    // The error names the browser and why, never the file.
    brain_platform::browser::open(std::path::Path::new(file))
        .map_err(|e| anyhow::anyhow!("brain {e}"))?;
    if !callers::at_terminal() {
        println!(
            "brain asked your browser to open its {view} page. If none opened, run `brain open {view}` in a terminal."
        );
        return Ok(());
    }
    eprintln!(
        "Waiting for the page to load; if it does not within a minute, brain prints an address to open."
    );
    let until = Instant::now() + wait(LOAD_WAIT);
    loop {
        // Taken before the look, so a page that loaded during the last sleep is still seen.
        let last = Instant::now() >= until;
        // A look that fails is "not yet": a daemon away for a moment, at an update say, is back
        // by the next. One that is really gone is said by the ask for a fresh code.
        if spent(dirs, id) {
            println!("brain's {view} page is open in your browser.");
            return Ok(());
        }
        if last {
            break;
        }
        sleep(LOOK_EVERY);
    }
    // Never starts a daemon: one the person stopped in this minute stays stopped.
    let fresh = asked(dirs, &json!({ "code": view }), view, &mut started, false)?;
    let (Some(code), Some(port)) = (fresh["code"].as_str(), fresh["port"].as_u64()) else {
        bail!(OLDER);
    };
    println!(
        "Your browser did not load the page; perhaps it cannot read brain's folder. Open this address in it, good once, for the next minute:\n  http://127.0.0.1:{port}/{view}#c={code}"
    );
    Ok(())
}

/// The daemon's answer to `message`, starting the daemon where brain can (macOS) when `may_start`,
/// and saying what is wrong with an answer that is no view.
fn asked(
    dirs: &Dirs,
    message: &Value,
    view: &str,
    started: &mut Option<PathBuf>,
    may_start: bool,
) -> anyhow::Result<Value> {
    let answer = reached(dirs, message, started, may_start, || sleep(LOOK_EVERY))?;
    if let Some(why) = answer["off"].as_str() {
        bail!("brain's views are off: {why}");
    }
    if let Some(why) = answer["failed"].as_str() {
        bail!("brain could not open its {view} page: {why}");
    }
    if answer.get("unknown").is_some() {
        bail!("brain has no page named {view}");
    }
    Ok(answer)
}

/// The daemon's answer to `message`. A daemon with no endpoint is asked again for `OLDER_WAIT`
/// first, on every system, as one between two releases or just starting has none yet. Only then,
/// on macOS and when `may_start`, is one still down started, through the same function as
/// `brain start`, which refuses in a home that is not the account's own and where the login item is
/// another brain's, and given `START_WAIT`.
/// One that listens and does not take the connection in time, or closes it with no answer, is asked
/// again as long, and never started beside. `pause` is what goes by between two looks.
fn reached(
    dirs: &Dirs,
    message: &Value,
    started: &mut Option<PathBuf>,
    may_start: bool,
    mut pause: impl FnMut(),
) -> anyhow::Result<Value> {
    let mut deadline = Instant::now() + wait(OLDER_WAIT);
    let mut tried = false;
    loop {
        // What is left, and enough for one more look: the last comes after the deadline.
        let left = deadline.saturating_duration_since(Instant::now());
        let listening = match connect(dirs, left.max(LOOK_EVERY)) {
            Ok(stream) => match talk(stream, message)? {
                Some(answer) => return Ok(answer),
                None => true,
            },
            Err(ConnectError::NotFound | ConnectError::Refused) => false,
            Err(ConnectError::Timeout) => true,
            Err(e) => bail!("brain's control endpoint: {e}"),
        };
        if Instant::now() >= deadline {
            if listening {
                bail!(unanswered(dirs, true, None));
            }
            let down = !daemon::running(dirs);
            if !(may_start && service::SUPPORTED && !tried && started.is_none() && down) {
                bail!(unanswered(dirs, false, started.as_deref()));
            }
            tried = true;
            match crate::cli::start(dirs) {
                Ok(log) => {
                    eprintln!("{}", terminal(&crate::cli::started(&log)));
                    *started = Some(log);
                    deadline = Instant::now() + wait(START_WAIT);
                }
                Err(e) => {
                    let why = format!("brain's daemon did not start: {e:#}");
                    eprintln!("{}", terminal(&why));
                    bail!(unanswered(dirs, false, None));
                }
            }
        }
        pause();
    }
}

/// What is said of a daemon that gave no answer, from `daemon.lock`, whether it is `there`, with
/// an endpoint that listens, and the log of one this call `started`.
fn unanswered(dirs: &Dirs, there: bool, started: Option<&std::path::Path>) -> String {
    if !daemon::running(dirs) {
        return NOT_RUNNING.into();
    }
    if there {
        return "brain is running but did not answer; ask again".into();
    }
    match started {
        Some(log) => format!(
            "brain started but does not answer; its log is {}",
            log.display()
        ),
        None if crate::cli::launchctl().is_ok_and(|agent| agent.check_owner().is_ok()) => {
            NO_ENDPOINT.into()
        }
        None => NO_ENDPOINT_BY_HAND.into(),
    }
}

/// The control endpoint, waited for at most `within`. An answer on it has `CONTROL_TIMEOUT`.
fn connect(dirs: &Dirs, within: Duration) -> Result<ipc::Stream, ConnectError> {
    ipc::connect(&dirs.data, ipc::CONTROL, within, daemon::CONTROL_TIMEOUT)
}

/// Whether the code named `id` was spent; a daemon that does not answer has not said so.
fn spent(dirs: &Dirs, id: &str) -> bool {
    connect(dirs, daemon::CONTROL_TIMEOUT)
        .ok()
        .and_then(|stream| talk(stream, &json!({ "spent": id })).ok()?)
        .is_some_and(|answer| answer["spent"] == true)
}

/// One message and its answer, or `None` when none came. An answer that is no JSON object is an
/// older daemon's, and so is one without what was asked for, which its caller says.
fn talk(mut stream: ipc::Stream, message: &Value) -> anyhow::Result<Option<Value>> {
    let answered = ipc::write_frame(&mut stream, message.to_string().as_bytes())
        .and_then(|()| ipc::read_frame(&mut stream));
    let Ok(answer) = answered else {
        return Ok(None);
    };
    match serde_json::from_slice::<Value>(&answer) {
        Ok(answer) if answer.is_object() => Ok(Some(answer)),
        _ => bail!(OLDER),
    }
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::Lock;

    use super::*;

    /// A home, and `daemon.lock` in it.
    fn home() -> (tempfile::TempDir, Dirs, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        brain_platform::fs::create_dir_private(&dirs.data).unwrap();
        let lock = dirs.data.join(brain_index::files::DAEMON_LOCK);
        (home, dirs, lock)
    }

    /// A stand in daemon on `server`, to the end of the test process.
    fn answers(server: ipc::Server) {
        std::thread::spawn(move || {
            while let Ok(mut stream) = server.accept() {
                if ipc::read_frame(&mut stream).is_ok() {
                    let _ = ipc::write_frame(&mut stream, br#"{"unknown":"status"}"#);
                }
            }
        });
    }

    /// What `brain open` is told by a daemon that `comes` between its first look and its second.
    /// Nothing is started beside it, on macOS too.
    fn reached_once(dirs: &Dirs, comes: impl FnOnce()) -> Value {
        let mut comes = Some(comes);
        let mut started = None;
        let answer = reached(
            dirs,
            &json!({ "open": "status" }),
            &mut started,
            true,
            || {
                if let Some(comes) = comes.take() {
                    comes();
                }
            },
        );
        assert!(comes.is_none(), "it was reached at the first look");
        assert_eq!(started, None);
        answer.unwrap()
    }

    /// On every system, a daemon between two releases, its lock free for a moment, is waited for
    /// and never started beside.
    #[test]
    fn brain_open_finds_a_daemon_that_is_just_starting() {
        let (_home, dirs, lock) = home();
        let mut held = None;
        let answer = reached_once(&dirs, || {
            held = Some(Lock::acquire(&lock).unwrap());
            answers(ipc::Server::bind(&dirs.data, ipc::CONTROL).unwrap());
        });
        assert_eq!(answer["unknown"], "status");
    }

    /// A daemon that holds its lock and binds its endpoint a moment later is no older release.
    #[test]
    fn brain_open_waits_for_a_new_daemons_endpoint() {
        let (_home, dirs, lock) = home();
        let _held = Lock::acquire(&lock).unwrap();
        let answer = reached_once(&dirs, || {
            answers(ipc::Server::bind(&dirs.data, ipc::CONTROL).unwrap());
        });
        assert_eq!(answer["unknown"], "status");
    }

    /// A daemon whose queue is full for a moment is asked again. A client that left stays in the
    /// queue, so filling it holds no file open. Elsewhere none fills so, and nothing is looked at.
    #[test]
    fn brain_open_waits_for_a_full_queue_on_linux() {
        if !ipc::QUEUE_FILLS {
            return;
        }
        let (_home, dirs, lock) = home();
        let _held = Lock::acquire(&lock).unwrap();
        let server = ipc::Server::bind(&dirs.data, ipc::CONTROL).unwrap();
        let refused = (0..1_000_000).find_map(|_| connect(&dirs, LOOK_EVERY).err());
        assert!(
            matches!(refused, Some(ConnectError::Timeout)),
            "{refused:?}"
        );
        let answer = reached_once(&dirs, || answers(server));
        assert_eq!(answer["unknown"], "status");
    }
}
