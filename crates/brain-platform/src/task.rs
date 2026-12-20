//! A per-user Windows Scheduled Task: one program started at the person's logon, in their own
//! session, with no admin rights, and started again by Task Scheduler if it fails to run. It is
//! made, started, ended and deleted through `schtasks.exe`, named by the path the caller passes, so
//! a test can hand it a stub. Elsewhere there is no Task Scheduler, and nothing here is called.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::fs::{Privacy, remove, write_atomic};

/// Whether this system has per-user scheduled tasks.
pub const SUPPORTED: bool = cfg!(windows);

/// How many times Task Scheduler starts a task again after it fails to run, a minute apart. The
/// program it runs keeps its own child running; this is for the program itself.
pub const RESTARTS: u32 = 3;

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// One argument as Windows splits a command line (`CommandLineToArgvW`): quoted when it holds a
/// space, a tab or a quote, or is empty, with the backslashes before a quote doubled.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The task's definition: `exe` with `args`, started at the logon of `user` (a SID) and run as
/// them, only while they are logged on, with no rights beyond theirs; never stopped for time,
/// battery or idle; started again after a failure to run, `RESTARTS` times a minute apart; and
/// one copy at a time.
pub fn definition(description: &str, exe: &Path, args: &[String], user: &str) -> String {
    let args: Vec<String> = args.iter().map(|a| quote(a)).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>{description}</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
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
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>{RESTARTS}</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        description = xml(description),
        user = xml(user),
        exe = xml(&exe.to_string_lossy()),
        args = xml(&args.join(" ")),
    )
}

/// `schtasks.exe`, or the stub a test names.
pub struct Scheduler {
    pub program: PathBuf,
}

impl Scheduler {
    /// Makes the task `name` from `definition`, replacing one of that name. `schtasks` reads the
    /// definition from a file, written in `scratch` as UTF-16 and removed again.
    pub fn register(&self, name: &str, definition: &str, scratch: &Path) -> io::Result<()> {
        let file = Path::new("task.xml");
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(definition.encode_utf16().flat_map(u16::to_le_bytes));
        write_atomic(scratch, file, &bytes, Privacy::Private)?;
        let made = self.run(&[
            "/Create".as_ref(),
            "/TN".as_ref(),
            name.as_ref(),
            "/XML".as_ref(),
            scratch.join(file).as_os_str(),
            "/F".as_ref(),
        ]);
        let gone = remove(&scratch.join(file));
        made.and(gone)
    }

    /// Whether a task of this name is registered.
    pub fn exists(&self, name: &str) -> io::Result<bool> {
        let out = Command::new(&self.program)
            .args(["/Query", "/TN", name])
            .output()?;
        Ok(out.status.success())
    }

    /// Starts the task now, as its logon trigger would.
    pub fn start(&self, name: &str) -> io::Result<()> {
        self.run(&["/Run".as_ref(), "/TN".as_ref(), name.as_ref()])
    }

    /// Ends the running task's program. A task that is not running is no error.
    pub fn end(&self, name: &str) -> io::Result<()> {
        if !self.exists(name)? {
            return Ok(());
        }
        // Ending a task that is not running fails, and says so only in the person's language.
        let _ = self.run(&["/End".as_ref(), "/TN".as_ref(), name.as_ref()]);
        Ok(())
    }

    /// Ends the task and deletes it; a task that is not there is no error.
    pub fn delete(&self, name: &str) -> io::Result<()> {
        if !self.exists(name)? {
            return Ok(());
        }
        self.end(name)?;
        self.run(&[
            "/Delete".as_ref(),
            "/TN".as_ref(),
            name.as_ref(),
            "/F".as_ref(),
        ])
    }

    fn run(&self, args: &[&OsStr]) -> io::Result<()> {
        let out = Command::new(&self.program).args(args).output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "schtasks {}: {}{}",
                args.iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                String::from_utf8_lossy(&out.stderr).trim(),
                String::from_utf8_lossy(&out.stdout).trim(),
            )))
        }
    }
}

/// The Task Scheduler of this computer.
pub fn system_scheduler() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&root).join("System32").join("schtasks.exe")
}

/// The SID of the user this process runs as, which a task's principal and trigger name.
#[cfg(windows)]
pub fn current_user() -> io::Result<String> {
    crate::fs::current_user_sid()
}

/// No SID outside Windows; nothing outside Windows makes a task.
#[cfg(not(windows))]
pub fn current_user() -> io::Result<String> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "scheduled tasks are Windows only",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_argument_is_left_as_it_is() {
        assert_eq!(quote(r"C:\brain\data"), r"C:\brain\data");
    }

    #[test]
    fn an_argument_with_a_space_is_quoted_and_its_trailing_backslash_doubled() {
        assert_eq!(quote(r"C:\O Brien\data\"), r#""C:\O Brien\data\\""#);
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn the_definition_runs_the_full_path_with_its_arguments_as_the_user_at_logon() {
        let exe = Path::new(r"C:\Users\O Brien\AppData\brain-current\brain.exe");
        let d = definition(
            "brain & co",
            exe,
            &[
                "chatgpt-tunnel".into(),
                r"C:\Users\O Brien\data\chatgpt".into(),
            ],
            "S-1-5-21-1-2-3-1001",
        );
        assert!(d.contains(r"<Command>C:\Users\O Brien\AppData\brain-current\brain.exe</Command>"));
        assert!(d.contains(
            r#"<Arguments>chatgpt-tunnel &quot;C:\Users\O Brien\data\chatgpt&quot;</Arguments>"#
        ));
        assert!(d.contains("<Description>brain &amp; co</Description>"));
        // Started at this user's logon, as this user, with no more than their rights.
        assert_eq!(d.matches("<UserId>S-1-5-21-1-2-3-1001</UserId>").count(), 2);
        assert!(d.contains("<LogonTrigger>"));
        assert!(d.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(d.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        // Started again after a failure, never stopped for time, battery or idle.
        assert!(d.contains(
            "<RestartOnFailure>\n      <Interval>PT1M</Interval>\n      <Count>3</Count>"
        ));
        assert!(d.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(d.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(d.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(d.contains("<StopOnIdleEnd>false</StopOnIdleEnd>"));
        assert!(d.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        // No other trigger, and no highest privileges.
        assert_eq!(d.matches("Trigger>").count(), 2);
        assert!(!d.contains("HighestAvailable"));
    }
}
