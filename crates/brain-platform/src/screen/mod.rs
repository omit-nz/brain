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

#[cfg(windows)]
pub use self::windows::WindowsProbe;
pub use catalogue::*;
pub use probe::{FakeProbe, Frontmost, Privacy, Probe};
