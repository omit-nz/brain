//! Task Scheduler tasks that start at this person's logon, registered without an administrator.
//! The daemon runs under `conhost.exe --headless`, so no console window opens.

use std::io;
use std::path::{Path, PathBuf};

use super::{Item, Service, xml};
use crate::fs::remove;

/// What precedes `BRAIN_HOME` in a task's arguments: a task carries no environment, so the
/// daemon takes it as an argument.
pub(super) const HOME_ARG: &str = "--brain-home \"";

/// `BRAIN_HOME` as a task's arguments hold it. A trailing backslash is doubled, or it would
/// escape the closing quote.
pub(super) fn home(path: &str) -> String {
    let slashes = path.len() - path.trim_end_matches('\\').len();
    xml(&format!("{path}{}", "\\".repeat(slashes))).replace("&quot;", "\"")
}

/// What `/query /hresult` exits with when there is no such task (`ERROR_FILE_NOT_FOUND`), whatever
/// language its message is in.
const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

fn name(item: Item) -> &'static str {
    match item {
        Item::Daemon => "brain",
        Item::Tray => "brain tray",
    }
}

pub(super) fn rel(item: Item) -> PathBuf {
    Path::new(".brain")
        .join("tasks")
        .join(format!("{}.xml", name(item)))
}

/// The account a logon trigger and its principal name.
pub(super) fn user() -> String {
    let var = |v| std::env::var(v).unwrap_or_default();
    match var("USERDOMAIN") {
        domain if domain.is_empty() => var("USERNAME"),
        domain => format!("{domain}\\{}", var("USERNAME")),
    }
}

/// The task. `RestartOnFailure` may not count a program that exits with an error, so the daemon's
/// trigger also repeats: a running instance is left alone, and a dead one is started.
pub fn task_xml(item: Item, exe: &Path, user: &str, brain_home: Option<&Path>) -> String {
    let user = xml(user);
    let exe = exe.to_string_lossy();
    let brain_home = brain_home.map_or(String::new(), |h| {
        format!(" {HOME_ARG}{}\"", home(&h.to_string_lossy()))
    });
    let (command, arguments, repeat) = match item {
        Item::Daemon => (
            "%SystemRoot%\\System32\\conhost.exe".to_string(),
            format!("--headless \"{}\" daemon{brain_home}", xml(&exe)),
            "\n      <Repetition><Interval>PT5M</Interval></Repetition>",
        ),
        // A tray the person quit stays quit until their next logon.
        Item::Tray => (xml(&exe), brain_home.trim_start().to_string(), ""),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>{repeat}
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// UTF-16 with a byte order mark, the form `schtasks /create /xml` reads whatever the console's
/// code page is.
pub(super) fn encode(text: &str) -> Vec<u8> {
    std::iter::once(0xfeff)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub(super) fn decode(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(wide) => {
            let (units, _) = wide.as_chunks();
            let units: Vec<u16> = units.iter().map(|&unit| u16::from_le_bytes(unit)).collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub(super) fn load(service: &Service, item: Item) -> io::Result<()> {
    let file = service.file(item);
    let file = file.to_string_lossy();
    service.run(&["/create", "/tn", name(item), "/xml", &file, "/f"])?;
    let _ = service.run(&["/end", "/tn", name(item)]);
    service.run(&["/run", "/tn", name(item)])
}

pub(super) fn unload(service: &Service, item: Item) -> io::Result<()> {
    // A task that is not running has nothing to end.
    let _ = service.run(&["/end", "/tn", name(item)]);
    let deleted = service.run(&["/delete", "/tn", name(item), "/f"]);
    if deleted.is_err() {
        // One deleted by hand leaves only its file to clear; any other failure leaves the task.
        let found = service.output(&["/query", "/tn", name(item), "/hresult"])?;
        if found.status.code() != Some(NOT_FOUND) {
            return deleted;
        }
    }
    remove(&service.file(item))
}

/// Whether there was a task to end. Ending one that is not running fails, and leaves nothing
/// to do.
pub(super) fn end(service: &Service, item: Item) -> bool {
    let there = service.run(&["/query", "/tn", name(item)]).is_ok();
    if there {
        let _ = service.run(&["/end", "/tn", name(item)]);
    }
    there
}

pub(super) fn restart(service: &Service, item: Item) -> io::Result<bool> {
    if !end(service, item) {
        return Ok(false);
    }
    service.run(&["/run", "/tn", name(item)])?;
    Ok(true)
}
