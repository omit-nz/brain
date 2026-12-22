//! What reading a screen's metadata needs and that is not a store: the probe trait with its
//! fake, the catalogue of apps and sites, and how a host and a page's address are compared.

mod catalogue;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod mac;
mod probe;
#[cfg(windows)]
mod windows;

use std::path::Path;

#[cfg(windows)]
pub use self::windows::WindowsProbe;
pub use catalogue::*;
pub use probe::{FakeProbe, Frontmost, Privacy, Probe};

/// Whether another screen capture runs on this computer, and so brain's must not: the one that
/// writes `segments`, the file `[hours] old_capture` names. With no capture named there is
/// none, and no such capture ran on Windows or Linux.
pub fn other_capturer(segments: Option<&Path>) -> bool {
    #[cfg(target_os = "macos")]
    {
        segments.is_some_and(mac::held_by_another)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = segments;
        false
    }
}
