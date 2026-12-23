//! `brain hook <point>`: the one call Claude Code's hooks make. It never fails a session: it
//! exits 0 whatever happens (Claude Code blocks a prompt on exit 2, which is also what clap
//! exits on a word it does not know, so clap never sees these), and it says nothing once it has
//! run over its budget.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_note::Vault;
use brain_platform::clock::Clock;
use brain_platform::clock::SystemClock;
use brain_platform::dirs::Dirs;
use brain_reflex::{Env, Point, REGISTRY, Standing, TRACE_WAIT, fire, fire_said};
use serde_json::{Value, json};

use crate::brief;
use crate::callers;
use crate::config::Config;
use crate::daemon::test_ms;
use crate::offer;
use crate::out::terminal;
use crate::post_write;
use crate::prompt_guard;
use crate::push;
use crate::room_watch;

/// What a hook may add to a prompt.
pub const BUDGET: Duration = Duration::from_millis(250);

/// The budget a test asked for instead, so a slow runner is not a failed test.
pub(crate) fn widened() -> Option<Duration> {
    test_ms("BRAIN_TEST_HOOK_BUDGET_MS")
}

/// What `within` waits.
fn budget() -> Duration {
    widened().unwrap_or(BUDGET)
}

/// The JSON a door's hooks speak. Antigravity parses a hook's stdout strictly, so it always gets
/// an object, and only the keys it knows.
#[derive(Clone, Copy, PartialEq)]
enum Format {
    ClaudeCode,
    /// Claude Code's words and Claude Code's answers, but for the prompt guard.
    Codex,
    Antigravity,
}

impl Format {
    /// What a hook says when it has nothing to: Claude Code takes silence, Antigravity wants `{}`.
    fn nothing(self) -> Option<String> {
        (self == Format::Antigravity).then(|| "{}".to_string())
    }
}

/// What a hook's arguments say.
struct Parsed {
    format: Format,
    /// The point, none when anything in the arguments is unknown.
    point: Option<String>,
    /// The id `--caller` carries: the plugin brain staged for one tool says who that tool is.
    caller: Option<String>,
}

/// `--door <claude-code|codex|antigravity>` or `--door=...` and `--caller <id>` or `--caller=...`
/// wherever they stand, and the first word that is not a flag. Any flag this does not know, or a
/// door it does not know, is no point at all.
fn parse(args: Vec<OsString>) -> Parsed {
    let mut args = args.into_iter().filter_map(|a| a.into_string().ok());
    let (mut format, mut point, mut known, mut caller) = (Format::ClaudeCode, None, true, None);
    while let Some(arg) = args.next() {
        let door = match arg.strip_prefix("--door=") {
            Some(door) => Some(door.to_string()),
            None if arg == "--door" => args.next(),
            None => None,
        };
        let id = match arg.strip_prefix("--caller=") {
            Some(id) => Some(id.to_string()),
            None if arg == "--caller" => args.next(),
            None => None,
        };
        if id.is_some() || arg == "--caller" {
            caller = id.filter(|id| !id.is_empty());
            continue;
        }
        match door.as_deref() {
            Some("antigravity") => format = Format::Antigravity,
            Some("claude-code") => format = Format::ClaudeCode,
            Some("codex") => format = Format::Codex,
            Some(_) => known = false,
            None if arg.starts_with("--") && !arg.starts_with("--door") => known = false,
            None if arg == "--door" => known = false,
            None => point = point.or(Some(arg)),
        }
    }
    Parsed {
        format,
        point: point.filter(|_| known),
        caller,
    }
}

/// What a hook has to do once its words are out, and so not before: marks that posts are seen.
type After = Box<dyn FnOnce() + Send>;

/// A hook's words, and what it does once they are said.
type Said = (Option<String>, Option<After>);

pub fn main(args: Vec<OsString>) -> ExitCode {
    let Parsed {
        format,
        point: word,
        caller,
    } = parse(args);
    match (format, word.as_deref()) {
        (Format::Antigravity, Some(w @ ("session-start" | "prompt"))) => {
            let point = Point::parse(w).expect("a point");
            within(w, format, move || {
                say_caller(caller.as_deref());
                antigravity(point)
            })
        }
        (Format::Antigravity, Some("stop")) => within("stop", format, move || {
            say_caller(caller.as_deref());
            antigravity_stop()
        }),
        (Format::Antigravity, Some("post-write")) => within("post-write", format, move || {
            say_caller(caller.as_deref());
            post_write::stage_antigravity(&Dirs::resolve()?, &payload()?)?;
            Ok((None, None))
        }),
        // Nothing here records anything yet, and a hook that did not speak is no failure.
        (Format::Antigravity, _) => within("unknown", format, || Ok((None, None))),
        // Not a point of the reflex engine: it records nothing.
        (Format::ClaudeCode | Format::Codex, Some("post-write")) => {
            within("post-write", format, move || {
                say_caller(caller.as_deref());
                Ok((post_write()?, None))
            })
        }
        (Format::ClaudeCode | Format::Codex, word) => match word.and_then(Point::parse) {
            Some(point) => {
                // What `within` allows, counted from where it starts.
                let end = Instant::now() + budget();
                within(point.as_str(), format, move || {
                    Ok((run(point, format, caller.as_deref(), end)?, None))
                })
            }
            None => ExitCode::SUCCESS,
        },
    }
}

/// Says that the hook's caller is none brain knows. It opens the store, so it runs inside the
/// budget, and on a prompt after the guard.
fn say_caller(caller: Option<&str>) {
    if let Ok(dirs) = Dirs::resolve() {
        callers::say_if_unknown(&dirs.data, caller, "hook");
    }
}

/// Says what `run` returns if it returns within the budget, and exits 0 whatever it does.
fn within(
    name: &str,
    format: Format,
    run: impl FnOnce() -> anyhow::Result<Said> + Send + 'static,
) -> ExitCode {
    // One line, never the panic's own message: it could quote the prompt.
    std::panic::set_hook(Box::new(|_| eprintln!("brain: the hook panicked")));
    let (done, waiting) = mpsc::channel();
    std::thread::spawn(move || done.send(run()));
    let (said, after) = match waiting.recv_timeout(budget()) {
        Ok(Ok(said)) => said,
        Ok(Err(e)) => {
            eprintln!("{}", terminal(&format!("brain: hook {name}: {e:#}")));
            (None, None)
        }
        Err(RecvTimeoutError::Disconnected) => (None, None),
        Err(RecvTimeoutError::Timeout) => {
            eprintln!(
                "brain: hook {name} ran over its {} ms and said nothing",
                BUDGET.as_millis()
            );
            (None, None)
        }
    };
    // The tool may have stopped reading; that is not an error of the session's, but what was to
    // be marked said was not, so it is left for the next hook to say.
    let out = said.or_else(|| format.nothing());
    let mut stdout = std::io::stdout();
    let written = match out {
        Some(out) => writeln!(stdout, "{out}")
            .and_then(|()| stdout.flush())
            .is_ok(),
        None => true,
    };
    if let Some(after) = after.filter(|_| written) {
        after();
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

fn run(
    point: Point,
    format: Format,
    caller: Option<&str>,
    end: Instant,
) -> anyhow::Result<Option<String>> {
    // Read first: `brain connect` probes with no payload, and that must write nothing.
    let raw = payload()?;
    let payload: Value = serde_json::from_str(&raw)
        .or_else(|_| serde_json::from_str(&whole_escapes(&raw)))
        .context("the payload is not JSON")?;
    // Before anything that reads or records, so that nothing keeps a stopped prompt and nothing
    // else that is wrong lets it through.
    if point == Point::Prompt
        && format == Format::ClaudeCode
        && let Some(prompt) = payload["prompt"].as_str()
        && let Some(block) =
            prompt_guard::say(prompt, end.saturating_duration_since(Instant::now()))
    {
        return Ok(Some(block));
    }
    say_caller(caller);
    let dirs = Dirs::resolve()?;
    let Some(config) = Config::find(&dirs)? else {
        return offer::before_setup(&dirs.data, &SystemClock, point);
    };
    let standing = standing(&config);
    fire(point, payload, &standing, REGISTRY, &env(&dirs, &config))
}

/// `json` with every escape of half a surrogate pair made U+FFFD. JavaScript writes one for a
/// broken emoji and the parser takes none, which would let the prompt around it go unread.
fn whole_escapes(json: &str) -> String {
    // The UTF-16 unit of a `\uXXXX` escape at the start of `s`.
    let unit = |s: &str| {
        let hex = s.strip_prefix("\\u")?.get(..4)?;
        u16::from_str_radix(hex, 16).ok()
    };
    let mut out = String::with_capacity(json.len());
    let mut rest = json;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (take, half) = match unit(rest) {
            Some(0xD800..=0xDBFF)
                if matches!(rest.get(6..).and_then(unit), Some(0xDC00..=0xDFFF)) =>
            {
                (12, false)
            }
            Some(0xD800..=0xDFFF) => (6, true),
            Some(_) => (6, false),
            // Any other escape, taken whole so that `\\u` is not read as one of these.
            None => (
                1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                false,
            ),
        };
        out.push_str(if half { "\\ufffd" } else { &rest[..take] });
        rest = &rest[take..];
    }
    out.push_str(rest);
    out
}

/// An Antigravity session start or step: the same reflexes, in the JSON Antigravity parses, a
/// mark that the session is running, and the new posts of the rooms it follows. Before setup it
/// makes the offer and writes nothing.
fn antigravity(point: Point) -> anyhow::Result<Said> {
    let dirs = Dirs::resolve()?;
    let payload: Value = serde_json::from_str(&payload()?).context("the payload is not JSON")?;
    let Some(config) = Config::find(&dirs)? else {
        let offer = offer::before_setup_text(&dirs.data, &SystemClock, point)?;
        return Ok((offer.map(inject), None));
    };
    let id = payload["conversationId"].as_str().unwrap_or_default();
    let known = push::valid_session_id(id);
    if known {
        push::touch_live(&dirs.data, id, SystemClock.now().into())?;
    }
    let mut said = Vec::new();
    // A step after the first is not a prompt: Antigravity runs one for every tool call.
    if point != Point::Prompt || payload["invocationNum"].as_u64().unwrap_or(0) == 0 {
        let hook = json!({
            "session_id": id,
            "transcript_path": payload["transcriptPath"],
            "cwd": payload["cwd"],
            "prompt": payload["lastUserInput"],
        });
        let standing = standing(&config);
        said = fire_said(point, hook, &standing, REGISTRY, &env(&dirs, &config))?;
    }
    let mut after = None;
    if known && point == Point::Prompt {
        let (written, files) = post_write::drain_staged(&dirs, &config, id)?;
        said.extend(written);
        let (rooms, marks) = rooms_for(&dirs, &config, id)?;
        said.extend(rooms);
        after = both(Some(unlink(&dirs, id, files)), marks);
    }
    Ok((
        (!said.is_empty()).then(|| inject(&said.join("\n\n"))),
        after,
    ))
}

/// An Antigravity turn about to end: a post that came meanwhile in a room the conversation follows
/// gives it another turn, once, since a turn that was itself a continuation, or ended for any
/// other cause, is left to end.
fn antigravity_stop() -> anyhow::Result<Said> {
    let dirs = Dirs::resolve()?;
    let payload: Value = serde_json::from_str(&payload()?).context("the payload is not JSON")?;
    let Some(config) = Config::find(&dirs)? else {
        return Ok((None, None));
    };
    let id = payload["conversationId"].as_str().unwrap_or_default();
    let ends = payload["terminationReason"] == "NO_TOOL_CALL"
        && !payload["continuationActive"].as_bool().unwrap_or(false);
    if !push::valid_session_id(id) {
        return Ok((None, None));
    }
    // What a write put wrong and no step said is let go whatever ended the turn.
    let left = Some(unlink(&dirs, id, post_write::staged_now(&dirs, id)));
    if !ends {
        return Ok((None, left));
    }
    let (rooms, after) = rooms_for(&dirs, &config, id)?;
    let said = (!rooms.is_empty())
        .then(|| json!({"decision": "continue", "reason": rooms.join("\n")}).to_string());
    Ok((said, both(left, after)))
}

/// Removes `files` once the words are out.
fn unlink(dirs: &Dirs, id: &str, files: Vec<post_write::Kept>) -> After {
    let (dirs, id) = (dirs.clone(), id.to_string());
    Box::new(move || post_write::drop_staged(&dirs, &id, files))
}

/// Both, one after the other.
fn both(first: Option<After>, then: Option<After>) -> Option<After> {
    match (first, then) {
        (Some(a), Some(b)) => Some(Box::new(move || {
            a();
            b();
        })),
        (a, b) => a.or(b),
    }
}

/// The lines of what `id` follows that are new, and what marks them seen once they are said.
fn rooms_for(
    dirs: &Dirs,
    config: &Config,
    id: &str,
) -> anyhow::Result<(Vec<String>, Option<After>)> {
    let follows = push::read(&dirs.data, id);
    if follows.is_empty() {
        return Ok((Vec::new(), None));
    }
    let vault = Vault::open(&config.vault)?;
    let (lines, heard) = room_watch::poll_follows(
        &vault,
        &dirs.data,
        &SystemClock,
        &follows,
        &push::mark(id),
        room_watch::HOOK_ROOM_BYTES,
    );
    let data = dirs.data.clone();
    let after: After = Box::new(move || room_watch::commit_marks(&vault, &data, heard));
    Ok((lines, Some(after)))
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

fn env(dirs: &Dirs, config: &Config) -> Env {
    Env {
        data: dirs.data.clone(),
        vault: config.vault.clone(),
        me: config.me.clone(),
        indexes: config.session.indexes.clone(),
        clock: Arc::new(SystemClock),
        trace_wait: widened().unwrap_or(TRACE_WAIT),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{Format, parse, whole_escapes};

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_half_a_surrogate_pair_is_replaced() {
        for (from, to) in [
            (r"\ud83d\ude00", r"\ud83d\ude00"),
            (r"\ud83d", r"\ufffd"),
            (r"\ude00", r"\ufffd"),
            (r"\ud83d\ud83d\ude00", r"\ufffd\ud83d\ude00"),
            (r"\\ud83d", r"\\ud83d"),
            (r"\\\ud83d \u00e9 é\n", r"\\\ufffd \u00e9 é\n"),
            (r"\é \u12", r"\é \u12"),
            ("end\\", "end\\"),
        ] {
            assert_eq!(whole_escapes(from), to, "{from}");
        }
    }

    #[test]
    fn the_caller_flag_is_read_wherever_it_stands_and_does_not_hide_the_point() {
        for words in [
            &["--caller", "abc", "session-start"][..],
            &["--caller=abc", "session-start"],
            &["session-start", "--caller", "abc"],
            &["--door", "codex", "--caller", "abc", "session-start"],
        ] {
            let parsed = parse(args(words));
            assert_eq!(parsed.caller.as_deref(), Some("abc"), "{words:?}");
            assert_eq!(parsed.point.as_deref(), Some("session-start"), "{words:?}");
        }
        let none = parse(args(&["session-start"]));
        assert_eq!(none.caller, None);
        // An empty caller is no caller, and any other flag is still no point.
        assert_eq!(parse(args(&["--caller=", "prompt"])).caller, None);
        assert_eq!(
            parse(args(&["--caller", "abc", "--verbose", "prompt"])).point,
            None
        );
        assert!(
            parse(args(&["--door", "antigravity", "--caller", "abc", "stop"])).format
                == Format::Antigravity
        );
    }
}
