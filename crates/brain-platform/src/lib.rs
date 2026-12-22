//! The one place brain touches the operating system: folders, file writes and moves, code signatures, windows, and the clock.

pub mod account;
pub mod clock;
pub mod codesign;
pub mod dialog;
pub mod dirs;
pub mod editor;
pub mod fs;
#[cfg(feature = "gui")]
pub mod gui;
pub mod ipc;
pub mod process;
pub mod screen;
#[cfg(feature = "secret")]
pub mod secret;
pub mod service;
pub mod shared_memory;

/// Whether this computer's GPU can run the cross-encoder on Core ML: a Mac with Apple silicon.
pub const SUPPORTS_COREML: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Held by `brain-tray` while its icon shows; screen context records only while it is held.
pub const TRAY_LOCK: &str = "tray.lock";
