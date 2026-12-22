//! `brain open`: asks the daemon for a launch file and hands it to the default browser for `http`.
//! The code, the address and the file's path go in no argument but the browser's one file, in no
//! log line and in no error. Only a person at a terminal is ever shown an address, and only when
//! the page did not load.

use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use brain_platform::dirs::Dirs;
use brain_platform::ipc::{self, ConnectError};
use brain_platform::service;
use serde_json::{Value, json};

use crate::callers;
use crate::daemon;

const NOT_RUNNING: &str = "brain is not running; run `brain daemon`, then ask again";
const OLDER: &str = "brain is running an older release: restart brain";

/// How long a daemon that holds its lock may go without a control endpoint: a new one looks the
/// same for a moment at start.
const OLDER_WAIT: Duration = Duration::from_secs(2);
/// How long a daemon this call started has to answer.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long a person at a terminal waits for the page to load before an address is printed.
const LOAD_WAIT: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_millis(200);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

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
    let opened = asked(dirs, &json!({ "open": view }), view)?;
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
    let until = Instant::now() + wait(LOAD_WAIT);
    while Instant::now() < until {
        if exchange(dirs, &json!({ "spent": id }))?["spent"] == true {
            println!("brain's {view} page is open in your browser.");
            return Ok(());
        }
        sleep(LOOK_EVERY);
    }
    let fresh = asked(dirs, &json!({ "code": view }), view)?;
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
fn asked(dirs: &Dirs, message: &Value, view: &str) -> anyhow::Result<Value> {
    let answer = reached(dirs, message)?;
    if let Some(why) = answer["off"].as_str() {
        bail!("brain's views are off: {why}");
    }
    if answer.get("unknown").is_some() {
        bail!("brain has no page named {view}");
    }
    Ok(answer)
}

/// `exchange`, once a daemon is there to answer: started here on macOS through the same function
/// as `brain start`, waited for while one that holds its lock has no endpoint yet.
fn reached(dirs: &Dirs, message: &Value) -> anyhow::Result<Value> {
    let mut deadline: Option<Instant> = None;
    loop {
        match connect(dirs) {
            Ok(stream) => return talk(stream, message),
            Err(ConnectError::NotFound | ConnectError::Refused) => {}
            Err(e) => bail!("brain's control endpoint: {e}"),
        }
        let deadline = *deadline.get_or_insert_with(|| {
            if daemon::running(dirs) {
                return Instant::now() + wait(OLDER_WAIT);
            }
            if service::SUPPORTED {
                if let Err(e) = crate::cli::start(dirs) {
                    eprintln!("brain's daemon did not start: {e:#}");
                    return Instant::now();
                }
                return Instant::now() + wait(START_WAIT);
            }
            Instant::now()
        });
        if Instant::now() >= deadline {
            // A daemon that holds its lock with no endpoint, after its moment to start, is older.
            bail!(if daemon::running(dirs) {
                OLDER
            } else {
                NOT_RUNNING
            });
        }
        sleep(LOOK_EVERY);
    }
}

fn connect(dirs: &Dirs) -> Result<ipc::Stream, ConnectError> {
    ipc::connect(&dirs.data, ipc::CONTROL, CONTROL_TIMEOUT, CONTROL_TIMEOUT)
}

/// The daemon's answer to `message` over a daemon already there.
fn exchange(dirs: &Dirs, message: &Value) -> anyhow::Result<Value> {
    match connect(dirs) {
        Ok(stream) => talk(stream, message),
        Err(_) => bail!(NOT_RUNNING),
    }
}

/// One message and its answer. An answer that is no JSON object is an older daemon's, and so is
/// one without what was asked for, which its caller says.
fn talk(mut stream: ipc::Stream, message: &Value) -> anyhow::Result<Value> {
    let answered = ipc::write_frame(&mut stream, message.to_string().as_bytes())
        .and_then(|()| ipc::read_frame(&mut stream));
    let Ok(answer) = answered else {
        bail!(NOT_RUNNING);
    };
    match serde_json::from_slice::<Value>(&answer) {
        Ok(answer) if answer.is_object() => Ok(answer),
        _ => bail!(OLDER),
    }
}
