//! What reading a screen's metadata needs and that is not a store: the probe trait with its
//! fake, the catalogue of apps and sites, and how a host and a page's address are compared.

mod catalogue;
#[cfg(target_os = "linux")]
pub mod linux;
mod probe;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::WindowsProbe;
pub use catalogue::*;
pub use probe::{FakeProbe, Frontmost, Privacy, Probe};

/// The probe for this system, or why there is none, as `brain status` says it.
pub fn open() -> Result<Box<dyn Probe>, String> {
    #[cfg(target_os = "linux")]
    {
        linux::LinuxProbe::open()
            .map(|p| Box::new(p) as Box<dyn Probe>)
            .map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        Ok(Box::new(WindowsProbe::new()))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Err("brain cannot read the screen on this system yet".into())
    }
}
