//! The setup window of Claude Desktop's extension, on a computer with no brain config yet: the
//! person's yes, on their own screen, sets brain up under the account's name and the default notes
//! folder. The agent only asks for the window; it cannot answer it, name the folder or change a
//! choice.
//!
//! The window lives in a process of its own (`brain setup-window`), detached from the server, so
//! a server Claude Desktop ends takes nothing with it. That process holds a lock while it runs,
//! says how far it is in a file beside it, and leaves what to say in a third. The server keeps no
//! state: each call reads those files. All three are in the temporary folder, private, so a no
//! writes nothing in brain's own folders.

use std::ffi::OsStr;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, write_atomic};

use crate::config::Config;
use crate::mcp::{TRIES_AGAIN, updating_refused};

const TITLE: &str = "brain";
const YES: &str = "Set up brain";
/// The counts window, its words and its default in one place: on unless they turn it off. To ask
/// for a yes instead, make it an `Ask::Confirm` whose `yes` is "Keep on".
const COUNTS: Ask<'static> = Ask::ConfirmYesDefault {
    title: TITLE,
    text: "brain sends omit one report a day of counts of its own use, so omit can see what to \
           fix. It never sends note text, titles, questions or paths. You can turn it off here, \
           and later with the command brain usage off.",
    yes: "Keep on",
    no: "Turn off",
};
/// Fixed: nothing of this computer is in it, and what follows `#` stays in the browser.
const READY: &str = "https://brain.omit.nz/setup#ready";
/// Fixed, like `READY`: the page these people came from, which names the file to open.
const SETUP_PAGE: &str = "https://brain.omit.nz/setup";

const OPENED: &str = "A window on their screen asks whether to set up brain. Tell them to answer it there, then call setup again to learn what came of it.";
const STILL_OPEN: &str = "The window asking them to set up brain is still open on their screen. Tell them to answer it, then call setup again.";
const SETTING_UP: &str = "They said yes in the window, and brain is setting itself up now. Call setup again in a moment to learn how it went.";
const NO: &str = "They did not set brain up, and nothing was written. Do not open the window again unless they ask. If they have asked again since they closed it, call setup once more.";
const MEANWHILE: &str = "brain was set up another way while the window was open, so the window set nothing up. Say so in one sentence.";
const NO_NAME: &str = "brain found no name on this computer that a window can show plainly, so no window opened and nothing was written. Tell them in one sentence that brain sets itself up under the full name of their Mac account, set in System Settings under Users & Groups, and to ask again once it is there.";
const NO_FOLDER: &str = "The folders brain and brain-notes in their home folder already hold other things, or their home folder's path cannot be shown plainly, so brain cannot choose a notes folder by itself. No window opened and nothing was written. Say so plainly. If they rename or move one of those two folders, ask again.";

/// A starting window process is taken as open for this long before it holds the lock.
const STARTING: Duration = Duration::from_secs(10);
/// What to say is dropped once it is older than this; a failure, which nobody may have asked
/// about yet, is kept for a day.
const KEPT: Duration = Duration::from_secs(10 * 60);
/// The end of what a failed setup says.
const ASK_AGAIN: &str = "They can ask again, or write to us at hello@omit.nz with these words.";
/// Marks what a window process left as a failure.
const FAILED: &str = "failed\n";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// A file of this brain's in the temporary folder.
fn temp_file(dirs: &Dirs, name: &str) -> PathBuf {
    let of = BuildHasherDefault::<DefaultHasher>::default().hash_one(&dirs.data);
    std::env::temp_dir().join(format!("brain-{name}-{of:016x}"))
}

fn write_temp(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().map_or(Path::new("brain"), Path::new);
    write_atomic(
        &std::env::temp_dir(),
        name,
        text.as_bytes(),
        Privacy::Private,
    )
}

/// How long ago `path` was written; `None` for a time in the future, which is not fresh, so a
/// clock set back holds nothing up.
fn age(path: &Path) -> Option<Duration> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    modified.elapsed().ok()
}

/// The setup tool before anything else is read: `None` on any door but Claude Desktop's, where no
/// window can open, or once brain has a config with nothing from a window to say about it, so
/// the tool answers as before. A failure of setup itself is an `Err`.
pub fn call(dirs: &Dirs, desktop: bool) -> Option<Result<String, String>> {
    said(dirs, desktop).map(|said| match said.strip_prefix(FAILED) {
        Some(failed) => Err(failed.to_string()),
        None => Ok(said),
    })
}

fn said(dirs: &Dirs, desktop: bool) -> Option<String> {
    if !(desktop && dialog::can_ask()) {
        return None;
    }
    let (lock, state, outcome) = (
        temp_file(dirs, "setup-window.lock"),
        temp_file(dirs, "setup-window.state"),
        temp_file(dirs, "setup-window.outcome"),
    );
    // Looked at and never taken, so a window process starting now does not find it held. One
    // starting and not yet holding it is seen by its state.
    if Lock::is_held(&lock) || age(&state).is_some_and(|ago| ago < STARTING) {
        return Some(said_while_open(&state));
    }
    let config = Config::find(dirs).ok()?;
    if let Some(said) = outcome_for(&outcome, config.as_ref()) {
        // The window's process has no log, so this server asks again and keeps why in its own.
        if config.is_some() && !crate::daemon::running(dirs) {
            updating_refused();
        }
        return Some(said);
    }
    if config.is_some() {
        return None;
    }
    // Chosen here only to say why no window opens; the window process chooses again for itself,
    // so nothing a caller gives reaches its window.
    if let Err(said) = chosen(dirs) {
        return Some(said);
    }
    let started =
        write_temp(&state, "starting").and_then(|()| detach(&[OsStr::new("setup-window")]));
    Some(match started {
        Ok(()) => OPENED.to_string(),
        Err(e) => {
            // No process is starting, so no call is told one is.
            let _ = brain_platform::fs::remove(&state);
            format!(
                "{FAILED}brain could not open its setup window ({e}), so nothing was written. Say so plainly."
            )
        }
    })
}

fn said_while_open(state: &Path) -> String {
    let setting_up = std::fs::read_to_string(state).is_ok_and(|s| s == "setting up");
    if setting_up { SETTING_UP } else { STILL_OPEN }.to_string()
}

/// What a window process left to say, once, unless it is old or a config is there now that it
/// does not speak of. Its first line is the notes folder it speaks of, if any.
fn outcome_for(path: &Path, config: Option<&Config>) -> Option<String> {
    let text = std::fs::read_to_string(path).ok();
    let ago = age(path);
    let _ = brain_platform::fs::remove(path);
    let (of, said) = text?
        .split_once('\n')
        .map(|(a, b)| (a.to_string(), b.to_string()))?;
    // A failure is kept for a day only while nothing else has set brain up.
    let kept = if said.starts_with(FAILED) && config.is_none() {
        DAY
    } else {
        KEPT
    };
    let fresh = ago.is_some_and(|ago| ago < kept);
    // As folders: setup keeps the path resolved, and the window the path it showed.
    let speaks = config.is_none_or(|config| {
        crate::setup::resolved(&config.vault) == crate::setup::resolved(Path::new(&of))
    });
    (fresh && speaks).then_some(said)
}

/// The account's name and brain's default folder, each one a window shows plainly, and a folder
/// the window's setup, with nobody to ask, would take: looked at with `setup::would_take`, which
/// opens the store as it is and asks, prints and writes nothing. A folder known to be refused
/// opens no window; what the store cannot say, as one behind, locked or unreadable, is left to
/// setup, which says what is wrong after the yes.
fn chosen(dirs: &Dirs) -> Result<(String, PathBuf), String> {
    let name = [
        brain_platform::account::name(),
        brain_platform::account::full_name(),
    ]
    .into_iter()
    .flatten()
    .find(|name| crate::room::check_name(name).is_ok())
    .ok_or(NO_NAME)?;
    let home = std::env::home_dir().ok_or(NO_FOLDER)?;
    let folder = crate::setup::default_folder(&home).map_err(|_| NO_FOLDER)?;
    if !crate::room::shown_plainly(&folder.to_string_lossy()) {
        return Err(NO_FOLDER.into());
    }
    if crate::setup::would_take(dirs, &folder).is_err() {
        return Err(format!(
            "The folder {} already holds notes brain did not make, so brain cannot set itself up there. No window opened and nothing was written. Say so plainly. If they rename or move that folder, ask again.",
            folder.display()
        ));
    }
    Ok((name, folder))
}

/// This brain, started with `args` and detached from this process.
fn detach(args: &[&OsStr]) -> std::io::Result<()> {
    brain_platform::process::detach(&std::env::current_exe()?, args, &[]).map(drop)
}

/// `brain setup-window`: the window, under the name and folder it chooses itself, and setup on
/// its yes.
pub fn run(dirs: &Dirs) -> anyhow::Result<()> {
    let (state, outcome) = (
        temp_file(dirs, "setup-window.state"),
        temp_file(dirs, "setup-window.outcome"),
    );
    let _held = match Lock::try_acquire(&temp_file(dirs, "setup-window.lock")) {
        // Held until what to say is written and the state is gone.
        Ok(Some(held)) => held,
        Ok(None) => return Ok(()),
        Err(e) => {
            let _ = brain_platform::fs::remove(&state);
            write_temp(
                &outcome,
                &format!(
                    "\n{FAILED}brain could not open its setup window ({e}), so nothing was written. Say so plainly."
                ),
            )?;
            return Ok(());
        }
    };
    if Config::find(dirs)?.is_some() || age(&outcome).is_some_and(|ago| ago < KEPT) {
        let _ = brain_platform::fs::remove(&state);
        return Ok(());
    }
    let (name, folder) = match chosen(dirs) {
        Ok(chosen) => chosen,
        Err(said) => {
            let _ = brain_platform::fs::remove(&state);
            write_temp(&outcome, &format!("\n{said}"))?;
            return Ok(());
        }
    };
    write_temp(&state, "open")?;
    let (of, said) = ask_and_set_up(dirs, &name, &folder, &state);
    write_temp(&outcome, &format!("{of}\n{said}"))?;
    let _ = brain_platform::fs::remove(&state);
    Ok(())
}

/// What came of the windows: the notes folder it speaks of, if any, and what to say.
fn ask_and_set_up(dirs: &Dirs, name: &str, folder: &Path, state: &Path) -> (String, String) {
    let runs = if updating_refused().is_some() {
        ""
    } else {
        ", and runs in the background from then on"
    };
    let text = format!(
        "brain will be set up for {name}, with its notes folder at {}{runs}.",
        folder.display()
    );
    match dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: &text,
        yes: YES,
    }) {
        Ok(Answer::Yes) => {}
        Ok(Answer::No) => return (String::new(), NO.into()),
        Err(e) => {
            return (
                String::new(),
                format!(
                    "{FAILED}brain could not show its window on their screen ({e}), so nothing was written. Say so plainly."
                ),
            );
        }
    }
    // Nobody who has not answered is counted: a close, a time out or a failed window is off.
    let usage = if matches!(dialog::ask(&COUNTS), Ok(Answer::Yes)) {
        "on"
    } else {
        "off"
    };
    let _ = write_temp(state, "setting up");
    if let Ok(Some(config)) = Config::find(dirs) {
        return (
            config.vault.to_string_lossy().into_owned(),
            MEANWHILE.into(),
        );
    }
    let ran = brain(&["setup"])
        .arg(format!("--me={name}"))
        .arg("--vault")
        .arg(folder)
        .args(["--usage", usage, "--sessions", "off", "--memory", "off"])
        .output();
    let folder = folder.to_string_lossy().into_owned();
    // A failure is marked so, and the server says it as it says any tool's failure.
    match ran {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stderr);
            return (
                folder,
                format!(
                    "{FAILED}brain setup did not finish: {}. Say so plainly. {ASK_AGAIN}",
                    said.trim()
                ),
            );
        }
        Err(e) => {
            return (
                folder,
                format!("{FAILED}brain setup did not start: {e}. Say so plainly. {ASK_AGAIN}"),
            );
        }
    }
    let counted = format!("Usage counts are {usage}.");
    // Where `brain start` is refused no daemon can come, so none is waited for or offered. One run
    // by hand is answered as any other.
    if !crate::daemon::running(dirs)
        && let Some(refused) = updating_refused()
    {
        let said = format!("brain is set up for {name}. {counted} {refused}");
        return (folder, said);
    }
    let status = settled();
    let said = match running_and_built(&status) {
        (true, true) => {
            open_page(READY);
            format!(
                "brain is set up for {name}, with its notes at {folder}, and its daemon and first \
                 index are running. {counted} Tell them in one sentence that brain is ready and \
                 they can save a first note."
            )
        }
        (true, false) => format!(
            "brain is set up for {name}, with its notes at {folder}, and its background updating \
             runs, but {} {counted} Say so plainly.",
            unbuilt(&status)
        ),
        (false, _) if status["daemon_retrying"] == true => format!(
            "brain is set up for {name}, with its notes at {folder}, but its background updating \
             is not running yet. {counted} Say so plainly. {TRIES_AGAIN}"
        ),
        (false, _) => format!(
            "brain is set up for {name}, with its notes at {folder}, but its background updating \
             did not start within 30 seconds. {counted} Say so plainly and give no command. Ask \
             them once, in plain words, whether brain should turn it on: on their yes call \
             turn_updating_on with agreed true, on their no call it with agreed false, and do not \
             ask again."
        ),
    };
    (folder, said)
}

/// The installed brain, never this process: setup prints, and its output is read here.
fn brain(args: &[&str]) -> Command {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("brain"));
    let mut c = Command::new(exe);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// `brain status --json` once the daemon runs and the first index is built, or as it last read
/// after waiting up to 30 seconds for both.
fn settled() -> serde_json::Value {
    let wait =
        crate::daemon::test_ms("BRAIN_TEST_SETUP_WAIT_MS").unwrap_or(Duration::from_secs(30));
    let until = Instant::now() + wait;
    loop {
        let read = brain(&["status", "--json"]).output().ok();
        let status: serde_json::Value = read
            .and_then(|out| serde_json::from_slice(&out.stdout).ok())
            .unwrap_or_default();
        if running_and_built(&status) == (true, true) || Instant::now() >= until {
            return status;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether `brain status --json` says the daemon runs and the index is built. An index brain
/// cannot use, as one built for another notes folder, is said in an `index` key while
/// `search_indexes_built` can stay true, so it counts as built only without that key.
fn running_and_built(status: &serde_json::Value) -> (bool, bool) {
    (
        status["daemon"] == true,
        status["search_indexes_built"] == true && status.get("index").is_none(),
    )
}

/// Why the index is not built, from a status whose daemon runs, in words of this door's own: the
/// `index` key is an index that still holds another folder's notes, which the daemon rebuilds,
/// and its text, written for a terminal, is never echoed.
fn unbuilt(status: &serde_json::Value) -> String {
    let why = status.get("index").map_or(
        "its first index was not built within 30 seconds; it goes on building",
        |_| "its index still holds the notes of another folder and is being rebuilt",
    );
    format!("{why}, so answers from their notes may take a few minutes.")
}

/// The extension opened before brain.pkg: a window, in a process of its own so the extension
/// exits at once, says to open it first. Claude Desktop starts the extension's server at each
/// start and again after it exits, so it is held to once: none while one is open, and none for a
/// day after it was answered.
pub fn installer_first() {
    if dialog::can_ask() {
        let _ = detach(&[OsStr::new("setup-window"), OsStr::new("--installer")]);
    }
}

/// `brain setup-window --installer`.
pub fn run_installer(dirs: &Dirs) -> anyhow::Result<()> {
    let Some(_held) = Lock::try_acquire(&temp_file(dirs, "installer-window.lock"))? else {
        return Ok(());
    };
    let asked = temp_file(dirs, "installer-window-asked");
    if age(&asked).is_some_and(|ago| ago < DAY) {
        return Ok(());
    }
    // Written as the window opens, so a server started while it is open, or after the process
    // that holds the lock is gone with the window still up, opens none either; and again on the
    // answer, so the day counts from then.
    write_temp(&asked, "")?;
    let answer = dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: "brain itself is not on this Mac yet. Open brain.pkg first, then open this file \
               again.",
        yes: "Get brain.pkg",
    });
    match answer {
        // Written while the lock is still held, before the page opens.
        Ok(answer) => {
            let _ = write_temp(&asked, "");
            if matches!(answer, Answer::Yes) {
                open_page(SETUP_PAGE);
            }
        }
        // Not shown, so not asked: the next start may try again.
        Err(_) => {
            let _ = brain_platform::fs::remove(&asked);
        }
    }
    Ok(())
}

/// Opens `page`, a fixed address; one that does not open changes nothing.
fn open_page(page: &str) {
    let _ = brain_platform::editor::open_page(page);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An index brain cannot use counts as not built, whatever `search_indexes_built` says: the
    /// arm that opens no page and says, by `unbuilt`, that it holds another folder's notes.
    #[test]
    fn an_index_brain_cannot_use_is_not_built() {
        let status = serde_json::json!({
            "daemon": true,
            "index": "the index was built for another notes folder",
            "search_indexes_built": true,
        });
        assert_eq!(running_and_built(&status), (true, false));
        let status = serde_json::json!({"daemon": true, "search_indexes_built": true});
        assert_eq!(running_and_built(&status), (true, true));
    }

    /// Not built: an index of another folder's notes being rebuilt, where the status has the key
    /// as cli.rs makes it, from `OtherVault`, with nothing of its terminal words; else that the
    /// first index goes on.
    #[test]
    fn an_index_not_built_says_why() {
        let other = brain_index::OtherVault {
            held: "/notes/old".into(),
            asked: "/notes/new".into(),
        };
        let status = serde_json::json!({
            "daemon": true,
            "index": other.to_string(),
            "search_indexes_built": true,
        });
        let said = unbuilt(&status);
        assert_eq!(
            said,
            "its index still holds the notes of another folder and is being rebuilt, so answers \
             from their notes may take a few minutes."
        );
        assert!(
            !said.contains('`') && !said.contains("brain index"),
            "{said}"
        );
        // The second is the status of a folder whose record is not made yet.
        for status in [
            serde_json::json!({"daemon": true, "search_indexes_built": false}),
            serde_json::json!({"daemon": true, "record": "brain is updating its record"}),
        ] {
            assert_eq!(running_and_built(&status), (true, false));
            assert_eq!(
                unbuilt(&status),
                "its first index was not built within 30 seconds; it goes on building, so answers \
                 from their notes may take a few minutes."
            );
        }
    }

    #[test]
    fn keep_on_is_the_default_button() {
        // As a real Mac runs it: the script, and its words from a file.
        let (args, words) = dialog::osascript_command(&COUNTS).unwrap();
        assert!(
            args[1].contains("default button (item 3 of argv)"),
            "{}",
            args[1]
        );
        assert!(
            args[1].contains("cancel button (item 4 of argv)"),
            "{}",
            args[1]
        );
        let words = std::fs::read_to_string(words.path()).unwrap();
        let keep = words.find("Keep on").unwrap();
        assert!(words[keep..].contains("Turn off"), "{words}");
        let args = dialog::osascript_args(&COUNTS).unwrap();
        assert!(
            args[1].contains("default button (item 3 of argv)"),
            "{}",
            args[1]
        );
        assert!(
            args[1].contains("cancel button (item 4 of argv)"),
            "{}",
            args[1]
        );
        assert_eq!(&args[4..], ["Keep on", "Turn off"]);
    }

    /// The window shows plain text: a backtick would show as one.
    #[test]
    fn the_counts_window_holds_no_backtick() {
        let Ask::ConfirmYesDefault { text, .. } = COUNTS else {
            unreachable!()
        };
        assert!(!text.contains('`'), "{text}");
    }
}
