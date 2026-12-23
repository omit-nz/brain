//! Task Scheduler tasks that start at this person's logon, registered without an administrator.
//! The daemon runs under `conhost.exe --headless`, so no console window opens.

use std::io;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::{Item, Service, task_runs, xml};
use crate::fs::remove;
use crate::process::end_with;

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

/// How long an ended task may take to stop.
const STOPS_WITHIN: Duration = Duration::from_secs(10);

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

/// The account a logon trigger and its principal name. Refuses to name none, which would leave the
/// task no one's.
pub(super) fn user() -> io::Result<String> {
    let var = |v| std::env::var(v).unwrap_or_default();
    let user = var("USERNAME");
    if user.is_empty() {
        return Err(io::Error::other(
            "USERNAME is not set, so there is no account to start brain for",
        ));
    }
    Ok(match var("USERDOMAIN") {
        domain if domain.is_empty() => user,
        domain => format!("{domain}\\{user}"),
    })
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

/// Whether the item's task runs. A debug build whose `schtasks` is a stub asks the stub, which
/// answers `/state` with the number Task Scheduler has for the task's state.
#[cfg_attr(not(debug_assertions), allow(unused_variables))]
fn running(service: &Service, item: Item) -> io::Result<bool> {
    #[cfg(debug_assertions)]
    if !service.program.ends_with("schtasks.exe") {
        let args = ["/state", "/tn", name(item)];
        let out = service.checked(&args, service.output(&args)?)?;
        return Ok(out.stdout.trim_ascii() == b"4");
    }
    task_runs(name(item))
}

pub(super) fn load(service: &Service, item: Item) -> io::Result<()> {
    let file = service.file(item);
    let file = file.to_string_lossy();
    service.run(&["/create", "/tn", name(item), "/xml", &file, "/f"])?;
    end(service, item)?;
    run(service, item)
}

fn run(service: &Service, item: Item) -> io::Result<()> {
    service.run(&["/run", "/tn", name(item)])
}

/// Whether there is no such task, as when it was deleted by hand.
fn gone(service: &Service, item: Item) -> bool {
    service
        .output(&["/query", "/tn", name(item), "/hresult"])
        .is_ok_and(|found| found.status.code() == Some(NOT_FOUND))
}

pub(super) fn unload(service: &Service, item: Item) -> io::Result<()> {
    // One deleted by hand has nothing to end, so only a task that is there says why it was not.
    if let Err(e) = end(service, item)
        && !gone(service, item)
    {
        return Err(e);
    }
    let deleted = service.run(&["/delete", "/tn", name(item), "/f"]);
    // One deleted by hand leaves only its file to clear; any other failure leaves the task.
    if deleted.is_err() && !gone(service, item) {
        return deleted;
    }
    remove(&service.file(item))
}

/// Ends the task and waits until it and brain's processes under it have gone. `Ok(false)` when it
/// does not run. A failure once it was asked to end is `TimedOut`: it may stop yet.
pub(super) fn end(service: &Service, item: Item) -> io::Result<bool> {
    if !running(service, item)? {
        return Ok(false);
    }
    // A task whose file was deleted by hand names no program, so there is none to wait for.
    let task = decode(&std::fs::read(service.file(item)).unwrap_or_default());
    // Task Scheduler can call a task stopped while brain still runs under its `conhost.exe`.
    let host = (item == Item::Daemon).then_some("conhost.exe");
    end_with(&program(&task), host, STOPS_WITHIN, || {
        end_running(service, item)
    })
    .map_err(|e| io::Error::new(io::ErrorKind::TimedOut, e))?;
    Ok(true)
}

fn end_running(service: &Service, item: Item) -> io::Result<()> {
    // It may stop by itself first, and then there is nothing to end.
    let ended = service.run(&["/end", "/tn", name(item)]);
    if !running(service, item)? {
        return Ok(());
    }
    ended?;
    let by = Instant::now() + STOPS_WITHIN;
    while Instant::now() < by {
        sleep(Duration::from_millis(200));
        if !running(service, item)? {
            return Ok(());
        }
    }
    let task = name(item);
    Err(io::Error::other(format!("the task {task} did not stop")))
}

/// Runs the task again. A tray that neither runs nor was `ended` by brain is one the person quit,
/// and stays quit; a daemon they stopped has no task, so one that has is wanted. Only once it has
/// stopped: `IgnoreNew` drops a run of a task that still runs, and says nothing.
pub(super) fn restart(service: &Service, item: Item, ended: bool) -> io::Result<bool> {
    if !end(service, item)? && !ended && item == Item::Tray {
        return Ok(false);
    }
    let ran = run(service, item);
    // Only its file is left, so there is nothing to restart.
    if ran.is_err() && gone(service, item) {
        return Ok(false);
    }
    ran.map(|()| true)
}

/// The program a task runs, as `task_xml` writes it: the daemon's is the one `conhost.exe` is
/// given. Empty when the text is no task.
fn program(task: &str) -> PathBuf {
    let between = |open, close| task.split_once(open)?.1.split_once(close);
    between("--headless \"", "\"")
        .or_else(|| between("<Command>", "<"))
        .map_or_else(PathBuf::new, |(path, _)| path.replace("&amp;", "&").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_names_the_program_it_runs() {
        let exe = Path::new("C:\\Ben & Jo\\brain-current\\brain.exe");
        for item in [Item::Daemon, Item::Tray] {
            let task = task_xml(item, exe, "sam", Some(Path::new("C:\\home")));
            assert_eq!(program(&task), exe, "{item:?}");
        }
    }
}
