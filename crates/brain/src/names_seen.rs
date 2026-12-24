//! What waits for a person because a name brain checked for before is gone. The command, the room
//! guard, `status` and the daemon all compare through `brain_names::compare`. Nothing said here
//! holds a name, names the memory file or says how to forget: its reader may be the very session
//! the guard stops.

use std::io;
use std::path::Path;

use brain_names::{
    SEEN_FILE, SOURCES_FILE, Source, Waiting, Wanted, compare, load, release, remember,
};
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};

use crate::daemon;
use crate::records::records;
use crate::share::REQUESTS;

/// The file of the requests folder that asks the daemon to look.
pub const REQUEST: &str = "names";
const GONE: &str = "a name listed before is gone, so nothing is checked until the person answers";
const UNREAD: &str = "what brain remembers of the names cannot be read, so nothing is checked";

pub fn leave_request(data: &Path) -> io::Result<()> {
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(data, &rel, b"", Privacy::Private)
}

/// Whether anything was ever remembered, so that a `names.toml` there is none of has gone.
pub fn remembered(data: &Path) -> bool {
    !std::fs::symlink_metadata(data.join(SEEN_FILE))
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Remembers what `sources` hold and refuses while anything waits. Every source must be usable.
pub fn gate(data: &Path, sources: &[Source]) -> Result<(), &'static str> {
    remember(data, sources);
    let why = match compare(data, sources) {
        Ok(Waiting::Nothing) => return Ok(()),
        Ok(Waiting::Gone(_)) => GONE,
        Ok(Waiting::Damaged(_)) => UNREAD,
        Err(_) => return Err(UNREAD),
    };
    // A check that cannot leave one still refuses.
    let _ = leave_request(data);
    Err(why)
}

/// The sources of `names.toml`, all usable, or a line for each thing that stops them.
pub fn usable(config: &Path, data: &Path) -> Result<Vec<Source>, Vec<String>> {
    let sources = load(&Wanted {
        config: Some(config),
        lists: &[],
        rev: None,
        records: &|| records(data),
    })
    .map_err(|e| vec![e.to_string()])?;
    let unusable: Vec<String> = sources
        .iter()
        .filter_map(|s| Some(format!("{} {}", s.shown, s.names.as_ref().err()?)))
        .collect();
    if unusable.is_empty() {
        Ok(sources)
    } else {
        Err(unusable)
    }
}

/// What waits, as one line, for a person to read.
pub fn waiting_line(data: &Path, sources: &[Source]) -> Option<String> {
    let gone = match compare(data, sources) {
        Ok(Waiting::Nothing) => return None,
        Ok(Waiting::Gone(gone)) => gone,
        Ok(Waiting::Damaged(_)) | Err(_) => return Some(UNREAD.into()),
    };
    let numbers: Vec<String> = gone.sources.iter().map(usize::to_string).collect();
    let (names, are, wait) = if gone.count == 1 {
        ("name", "is", "waits")
    } else {
        ("names", "are", "wait")
    };
    let source = if numbers.len() == 1 {
        "source"
    } else {
        "sources"
    };
    Some(format!(
        "{} {names} listed before {are} gone and {wait} for your answer ({source} {})",
        gone.count,
        numbers.join(", ")
    ))
}

/// The lines of `brain names status`, and whether there is nothing to say.
pub fn state(config: &Path, data: &Path) -> (Vec<String>, bool) {
    let lines = match usable(config, data) {
        Ok(sources) => waiting_line(data, &sources).into_iter().collect(),
        Err(unusable) => unusable,
    };
    let ready = lines.is_empty();
    (lines, ready)
}

/// What `brain status` adds where no room guard says it: nothing on a machine with no sources.
pub fn status_lines(config: &Path, data: &Path) -> Vec<String> {
    let there = std::fs::symlink_metadata(config.join(SOURCES_FILE)).is_ok();
    if !there && !remembered(data) {
        return Vec::new();
    }
    state(config, data)
        .0
        .iter()
        .map(|line| format!("names: {}", line.replace(char::is_control, " ")))
        .collect()
}

/// `brain names accept`: whether a window is asked for, or why none can be.
pub fn ask_again(dirs: &Dirs) -> Result<bool, String> {
    let sources = usable(&dirs.config, &dirs.data).map_err(|lines| lines.join("; "))?;
    match compare(&dirs.data, &sources) {
        Ok(Waiting::Nothing) => return Ok(false),
        Ok(_) => {}
        Err(_) => return Err(UNREAD.into()),
    }
    if !dialog::can_ask() {
        return Err("no window can open on this computer; brain's docs say what to do".into());
    }
    if !daemon::running(dirs) {
        return Err("brain is not running to open the window: start it with `brain start`".into());
    }
    release(&dirs.data)
        .and_then(|()| leave_request(&dirs.data))
        .map_err(|_| "the question cannot be left for brain".to_string())?;
    Ok(true)
}
