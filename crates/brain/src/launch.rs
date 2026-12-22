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

/// How long a daemon not started here may go without a control endpoint: one just starting, or
/// between two releases with its lock free for a moment, looks the same at first.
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
    let opened = asked(dirs, &json!({ "open": view }), view, &mut started)?;
    let (Some(file), Some(id), Some(port)) = (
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
    while Instant::now() < until {
        // A look that fails is "not yet": a daemon away for a moment, at an update say, is back
        // by the next. One that is really gone is said by the ask for a fresh code.
        if spent(dirs, id) {
            println!("brain's {view} page is open in your browser.");
            return Ok(());
        }
        sleep(LOOK_EVERY);
    }
    let fresh = asked(dirs, &json!({ "code": view }), view, &mut started)?;
    let Some(code) = fresh["code"].as_str() else {
        bail!(OLDER);
    };
    let port = fresh["port"].as_u64().unwrap_or(port);
    println!(
        "Your browser did not load the page; perhaps it cannot read brain's folder. Open this address in it, good once, for the next minute:\n  http://127.0.0.1:{port}/{view}#c={code}"
    );
    Ok(())
}

/// The daemon's answer to `message`, starting the daemon where brain can (macOS), and saying what
/// is wrong with an answer that is no view.
fn asked(
    dirs: &Dirs,
    message: &Value,
    view: &str,
    started: &mut Option<PathBuf>,
) -> anyhow::Result<Value> {
    let answer = reached(dirs, message, started)?;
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

/// The daemon's answer to `message`. A daemon with no endpoint is asked again for a moment, as
/// one between two releases or just starting has none yet; on macOS one that is down is started
/// first, through the same function as `brain start`, and given longer.
fn reached(dirs: &Dirs, message: &Value, started: &mut Option<PathBuf>) -> anyhow::Result<Value> {
    let mut deadline: Option<Instant> = None;
    loop {
        match connect(dirs) {
            Ok(stream) => return talk(dirs, stream, message, started.as_deref()),
            Err(ConnectError::NotFound | ConnectError::Refused) => {}
            Err(e) => bail!("brain's control endpoint: {e}"),
        }
        let deadline = *deadline.get_or_insert_with(|| {
            if service::SUPPORTED && started.is_none() && !daemon::running(dirs) {
                match crate::cli::start(dirs) {
                    Ok(log) => {
                        eprintln!("{}", terminal(&crate::cli::started(&log)));
                        *started = Some(log);
                    }
                    Err(e) => {
                        let why = format!("brain's daemon did not start: {e:#}");
                        eprintln!("{}", terminal(&why));
                        return Instant::now();
                    }
                }
            }
            Instant::now()
                + wait(if started.is_some() {
                    START_WAIT
                } else {
                    OLDER_WAIT
                })
        });
        if Instant::now() >= deadline {
            bail!(unanswered(dirs, false, started.as_deref()));
        }
        sleep(LOOK_EVERY);
    }
}

/// What is said of a daemon that gave no answer, from `daemon.lock`, whether it `took` the
/// connection, and the log of one this call `started`.
fn unanswered(dirs: &Dirs, took: bool, started: Option<&std::path::Path>) -> String {
    if !daemon::running(dirs) {
        return NOT_RUNNING.into();
    }
    if took {
        return "brain is running but did not answer; ask again".into();
    }
    match started {
        Some(log) => format!(
            "brain started but does not answer; its log is {}",
            log.display()
        ),
        None => OLDER.into(),
    }
}

fn connect(dirs: &Dirs) -> Result<ipc::Stream, ConnectError> {
    let wait = daemon::CONTROL_TIMEOUT;
    ipc::connect(&dirs.data, ipc::CONTROL, wait, wait)
}

/// Whether the code named `id` was spent; a daemon that does not answer has not said so.
fn spent(dirs: &Dirs, id: &str) -> bool {
    connect(dirs)
        .ok()
        .and_then(|stream| talk(dirs, stream, &json!({ "spent": id }), None).ok())
        .is_some_and(|answer| answer["spent"] == true)
}

/// One message and its answer. An answer that is no JSON object is an older daemon's, and so is
/// one without what was asked for, which its caller says.
fn talk(
    dirs: &Dirs,
    mut stream: ipc::Stream,
    message: &Value,
    started: Option<&std::path::Path>,
) -> anyhow::Result<Value> {
    let answered = ipc::write_frame(&mut stream, message.to_string().as_bytes())
        .and_then(|()| ipc::read_frame(&mut stream));
    let Ok(answer) = answered else {
        bail!(unanswered(dirs, true, started));
    };
    match serde_json::from_slice::<Value>(&answer) {
        Ok(answer) if answer.is_object() => Ok(answer),
        _ => bail!(OLDER),
    }
}
