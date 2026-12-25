//! A Chromium browser's address and private mode, asked by AppleScript: the one way such a
//! browser gives them. Each ask is a short `osascript` run, killed with its process group when
//! it does not answer in time, so a hung browser or a waiting Automation prompt gates the
//! window and holds no sample.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::process::output_within;
use crate::screen::Privacy;

/// How long one ask may take before it is killed and counts as unanswered.
const TIMEOUT: Duration = Duration::from_secs(2);
/// The most of an answer read; one longer is no address.
const CAP: u64 = 4 << 20;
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
        let mut command = Command::new(&self.program);
        command.args(["-e", &script]);
        let (status, out) = output_within(command, TIMEOUT, CAP).ok()?;
        let said = status.success().then(|| String::from_utf8(out).ok())??;
        Some(said.trim().to_string())
    }
}
