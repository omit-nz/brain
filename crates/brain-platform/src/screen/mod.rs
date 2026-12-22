//! What reading a screen's metadata needs and that is not a store: the probe trait with its
//! fake, the catalogue of apps and sites, and how a host and a page's address are compared.

mod catalogue;
#[cfg(target_os = "linux")]
pub mod linux;
mod probe;

pub use catalogue::*;
pub use probe::{FakeProbe, Frontmost, Privacy, Probe};

/// Why there is no probe on a system brain cannot read yet.
#[cfg(not(target_os = "linux"))]
const NOT_YET: &str = "brain cannot read the screen on this system yet";

/// The probe for this system, or why there is none, as `brain status` says it.
pub fn open() -> Result<Box<dyn Probe>, String> {
    #[cfg(target_os = "linux")]
    {
        linux::LinuxProbe::open()
            .map(|p| Box::new(p) as Box<dyn Probe>)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(NOT_YET.into())
    }
}

/// Every reason `open` can give on this system, as it gives them.
pub fn unavailable() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        use linux::Unavailable::*;
        [
            NoDisplay,
            NoAccessibilityBus,
            AccessibilityOff,
            NoLogind,
            NoIdleSignal,
        ]
        .iter()
        .map(ToString::to_string)
        .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        vec![NOT_YET.to_string()]
    }
}
