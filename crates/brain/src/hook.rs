//! `brain hook <point>`: the one call Claude Code's hooks make. It never fails a session: it
//! exits 0 whatever happens (Claude Code blocks a prompt on exit 2, which is also what clap
//! exits on a word it does not know, so clap never sees these), and it says nothing once it has
//! run over its budget.

use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use anyhow::Context;
use brain_platform::clock::SystemClock;
use brain_platform::dirs::Dirs;
use brain_reflex::{Env, Point, REGISTRY, TRACE_WAIT, fire};

use crate::brief;
use crate::config::Config;
use crate::daemon::test_ms;
use crate::offer;
use crate::out::terminal;
use crate::post_write;

/// What a hook may add to a prompt.
pub const BUDGET: Duration = Duration::from_millis(250);

/// The budget a test asked for instead, so a slow runner is not a failed test.
fn widened() -> Option<Duration> {
    test_ms("BRAIN_TEST_HOOK_BUDGET_MS")
}

pub fn main(word: Option<String>) -> ExitCode {
    match word.as_deref() {
        // Not a point of the reflex engine: it records nothing.
        Some("post-write") => within("post-write", post_write),
        word => match word.and_then(Point::parse) {
            Some(point) => within(point.as_str(), move || run(point)),
            None => ExitCode::SUCCESS,
        },
    }
}

/// Says what `run` returns if it returns within the budget, and exits 0 whatever it does.
fn within(
    name: &str,
    run: impl FnOnce() -> anyhow::Result<Option<String>> + Send + 'static,
) -> ExitCode {
    // One line, never the panic's own message: it could quote the prompt.
    std::panic::set_hook(Box::new(|_| eprintln!("brain: the hook panicked")));
    let (done, waiting) = mpsc::channel();
    std::thread::spawn(move || done.send(run()));
    match waiting.recv_timeout(widened().unwrap_or(BUDGET)) {
        Ok(Ok(Some(out))) => {
            // Claude Code may have stopped reading; that is not an error of the session's.
            let _ = writeln!(std::io::stdout(), "{out}");
        }
        Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => {}
        Ok(Err(e)) => eprintln!("{}", terminal(&format!("brain: hook {name}: {e:#}"))),
        Err(RecvTimeoutError::Timeout) => eprintln!(
            "brain: hook {name} ran over its {} ms and said nothing",
            BUDGET.as_millis()
        ),
    }
    ExitCode::SUCCESS
}

fn payload() -> std::io::Result<String> {
    let mut payload = String::new();
    std::io::stdin().read_to_string(&mut payload)?;
    Ok(payload)
}

fn post_write() -> anyhow::Result<Option<String>> {
    let dirs = Dirs::resolve()?;
    post_write::say(&dirs, &payload()?)
}

fn run(point: Point) -> anyhow::Result<Option<String>> {
    // A session an owner run started is no person's: what waits for them stays unsaid.
    if point == Point::SessionStart && std::env::var_os("BRAIN_OWNER_HOP").is_some() {
        return Ok(None);
    }
    let dirs = Dirs::resolve()?;
    // Read first: `brain connect` probes with no payload, and that must write nothing.
    let payload = serde_json::from_str(&payload()?).context("the payload is not JSON")?;
    let Some(config) = Config::find(&dirs)? else {
        return offer::before_setup(&dirs.data, &SystemClock, point);
    };
    // The offer comes last, so its record is made as late as it can be.
    let mut standing = vec![brief::BRIEF];
    if config.setup.ran.is_none() {
        standing.push(offer::STANDING);
    }
    let env = Env {
        data: dirs.data,
        vault: config.vault,
        me: config.me,
        indexes: config.session.indexes,
        clock: Arc::new(SystemClock),
        trace_wait: widened().unwrap_or(TRACE_WAIT),
    };
    fire(point, payload, &standing, REGISTRY, &env)
}
