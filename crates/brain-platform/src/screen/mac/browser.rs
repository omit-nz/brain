//! A Chromium browser's address and private mode, asked by AppleScript: the one way such a
//! browser gives them. Each ask is a short `osascript` run, killed with its process group when
//! it does not answer in time, so a hung browser or a waiting Automation prompt gates the
//! window and holds no sample.

use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use std::os::unix::process::CommandExt;

use rustix::process::{Pid, Signal, kill_process_group};

use crate::screen::Privacy;

/// How long one ask may take before it is killed and counts as unanswered.
const TIMEOUT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);
const SYSTEM: &str = "/usr/bin/osascript";

/// The `osascript` a probe runs.
#[derive(Clone, Debug)]
pub struct Osascript {
    program: PathBuf,
}

impl Osascript {
    pub fn at(program: PathBuf) -> Osascript {
        Osascript { program }
    }

    /// macOS's own, or in a debug build the stub `BRAIN_OSASCRIPT` names as `var` reads it.
    pub fn from_var(var: impl Fn(&str) -> Option<OsString>) -> Osascript {
        #[cfg(debug_assertions)]
        if let Some(stub) = var("BRAIN_OSASCRIPT") {
            return Osascript::at(stub.into());
        }
        #[cfg(not(debug_assertions))]
        let _ = var;
        Osascript::at(SYSTEM.into())
    }

    /// The address of the active tab in the front window of browser `bundle_id`; text with no
    /// scheme, such as `missing value` for a tab with no page, is none.
    pub(super) fn address(&self, bundle_id: &str) -> Option<String> {
        self.ask(bundle_id, "URL of active tab of front window")
            .filter(|a| a.contains(':'))
    }

    /// Whether the front window of browser `bundle_id` is incognito.
    pub(super) fn mode(&self, bundle_id: &str) -> Privacy {
        match self.ask(bundle_id, "mode of front window").as_deref() {
            Some("normal") => Privacy::Normal,
            Some("incognito") => Privacy::Private,
            _ => Privacy::Unknown,
        }
    }

    /// `what` of app `bundle_id`, as AppleScript says it, or `None` when it said nothing in
    /// time or failed.
    fn ask(&self, bundle_id: &str, what: &str) -> Option<String> {
        // A bundle id goes into the script as it is, so only one that cannot end the string.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b".-_".contains(&b);
        if bundle_id.is_empty() || !bundle_id.bytes().all(plain) {
            return None;
        }
        // `tell` alone starts a browser that has just quit; one not running answers nothing.
        let app = format!("application id \"{bundle_id}\"");
        let script = format!("if {app} is running then tell {app} to get {what}");
        let child = Command::new(&self.program)
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .ok()?;
        let said = finish(child, Instant::now() + TIMEOUT)?;
        Some(said.trim().to_string())
    }
}

/// What `child` wrote, once it exits with success by `until`. Its process group is killed
/// whatever happens, so nothing it started outlives it or holds its output open.
fn finish(mut child: Child, until: Instant) -> Option<String> {
    let group = Pid::from_raw(i32::try_from(child.id()).ok()?);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(POLL),
            Ok(None) | Err(_) => break None,
        }
    };
    if let Some(group) = group {
        // The group may be gone already, which is what this wants.
        let _ = kill_process_group(group, Signal::KILL);
    }
    if !status.is_some_and(|s| s.success()) {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}
