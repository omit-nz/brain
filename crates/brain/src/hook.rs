//! `brain hook <point>`: the one call Claude Code's hooks make. It never fails a session: it
//! exits 0 whatever happens (Claude Code blocks a prompt on exit 2, which is also what clap
//! exits on a word it does not know, so clap never sees these), and it says nothing once it has
//! run over its budget.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use anyhow::Context;
use brain_platform::clock::Clock;
use brain_platform::clock::SystemClock;
use brain_platform::dirs::Dirs;
use brain_reflex::{Env, Point, REGISTRY, Standing, TRACE_WAIT, fire, fire_said};
use serde_json::{Value, json};

use crate::brief;
use crate::config::Config;
use crate::daemon::test_ms;
use crate::offer;
use crate::out::terminal;
use crate::post_write;
use crate::push;

/// What a hook may add to a prompt.
pub const BUDGET: Duration = Duration::from_millis(250);

/// The budget a test asked for instead, so a slow runner is not a failed test.
fn widened() -> Option<Duration> {
    test_ms("BRAIN_TEST_HOOK_BUDGET_MS")
}

/// The JSON a door's hooks speak. Antigravity parses a hook's stdout strictly, so it always gets
/// an object, and only the keys it knows.
#[derive(Clone, Copy, PartialEq)]
enum Format {
    ClaudeCode,
    Antigravity,
}

impl Format {
    /// What a hook says when it has nothing to: Claude Code takes silence, Antigravity wants `{}`.
    fn nothing(self) -> Option<String> {
        (self == Format::Antigravity).then(|| "{}".to_string())
    }
}

/// `--door <claude-code|antigravity>` or `--door=...` wherever it stands, and the first word that
/// is not a flag. Any flag this does not know, or a door it does not know, is no point at all.
fn parse(args: Vec<OsString>) -> (Format, Option<String>) {
    let mut args = args.into_iter().filter_map(|a| a.into_string().ok());
    let (mut format, mut point, mut known) = (Format::ClaudeCode, None, true);
    while let Some(arg) = args.next() {
        let door = match arg.strip_prefix("--door=") {
            Some(door) => Some(door.to_string()),
            None if arg == "--door" => args.next(),
            None => None,
        };
        match door.as_deref() {
            Some("antigravity") => format = Format::Antigravity,
            Some("claude-code") => {}
            Some(_) => known = false,
            None if arg.starts_with("--") && !arg.starts_with("--door") => known = false,
            None if arg == "--door" => known = false,
            None => point = point.or(Some(arg)),
        }
    }
    (format, point.filter(|_| known))
}

pub fn main(args: Vec<OsString>) -> ExitCode {
    let (format, word) = parse(args);
    match (format, word.as_deref()) {
        (Format::Antigravity, Some(w @ ("session-start" | "prompt"))) => {
            let point = Point::parse(w).expect("a point");
            within(w, format, move || antigravity(point))
        }
        // Nothing here records anything yet, and a hook that did not speak is no failure.
        (Format::Antigravity, _) => within("unknown", format, || Ok(None)),
        // Not a point of the reflex engine: it records nothing.
        (Format::ClaudeCode, Some("post-write")) => within("post-write", format, post_write),
        (Format::ClaudeCode, word) => match word.and_then(Point::parse) {
            Some(point) => within(point.as_str(), format, move || run(point)),
            None => ExitCode::SUCCESS,
        },
    }
}

/// Says what `run` returns if it returns within the budget, and exits 0 whatever it does.
fn within(
    name: &str,
    format: Format,
    run: impl FnOnce() -> anyhow::Result<Option<String>> + Send + 'static,
) -> ExitCode {
    // One line, never the panic's own message: it could quote the prompt.
    std::panic::set_hook(Box::new(|_| eprintln!("brain: the hook panicked")));
    let (done, waiting) = mpsc::channel();
    std::thread::spawn(move || done.send(run()));
    let said = match waiting.recv_timeout(widened().unwrap_or(BUDGET)) {
        Ok(Ok(said)) => said,
        Ok(Err(e)) => {
            eprintln!("{}", terminal(&format!("brain: hook {name}: {e:#}")));
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
        Err(RecvTimeoutError::Timeout) => {
            eprintln!(
                "brain: hook {name} ran over its {} ms and said nothing",
                BUDGET.as_millis()
            );
            None
        }
    };
    // The tool may have stopped reading; that is not an error of the session's.
    if let Some(out) = said.or_else(|| format.nothing()) {
        let _ = writeln!(std::io::stdout(), "{out}");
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
    let dirs = Dirs::resolve()?;
    // Read first: `brain connect` probes with no payload, and that must write nothing.
    let payload = serde_json::from_str(&payload()?).context("the payload is not JSON")?;
    let Some(config) = Config::find(&dirs)? else {
        return offer::before_setup(&dirs.data, &SystemClock, point);
    };
    let standing = standing(&config);
    fire(point, payload, &standing, REGISTRY, &env(dirs, config))
}

/// An Antigravity session start or step: the same reflexes, in the JSON Antigravity parses, and
/// a mark that the session is running. Before setup it makes the offer and writes nothing.
fn antigravity(point: Point) -> anyhow::Result<Option<String>> {
    let dirs = Dirs::resolve()?;
    let payload: Value = serde_json::from_str(&payload()?).context("the payload is not JSON")?;
    let Some(config) = Config::find(&dirs)? else {
        let offer = offer::before_setup_text(&dirs.data, &SystemClock, point)?;
        return Ok(offer.map(inject));
    };
    let id = payload["conversationId"].as_str().unwrap_or_default();
    if push::valid_session_id(id) {
        push::touch_live(&dirs.data, id, SystemClock.now().into())?;
    }
    // A step after the first is not a prompt: Antigravity runs one for every tool call.
    if point == Point::Prompt && payload["invocationNum"].as_u64().unwrap_or(0) != 0 {
        return Ok(None);
    }
    let hook = json!({
        "session_id": id,
        "transcript_path": payload["transcriptPath"],
        "cwd": payload["cwd"],
        "prompt": payload["lastUserInput"],
    });
    let said = fire_said(
        point,
        hook,
        &standing(&config),
        REGISTRY,
        &env(dirs, config),
    )?;
    Ok((!said.is_empty()).then(|| inject(&said.join("\n\n"))))
}

/// Antigravity's way to give a session words: a message among its steps.
fn inject(text: &str) -> String {
    json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]}).to_string()
}

fn standing(config: &Config) -> Vec<Standing> {
    // The offer comes last, so its record is made as late as it can be.
    let mut standing = vec![brief::BRIEF];
    if config.setup.ran.is_none() {
        standing.push(offer::STANDING);
    }
    standing
}

fn env(dirs: Dirs, config: Config) -> Env {
    Env {
        data: dirs.data,
        vault: config.vault,
        me: config.me,
        indexes: config.session.indexes,
        clock: Arc::new(SystemClock),
        trace_wait: widened().unwrap_or(TRACE_WAIT),
    }
}
