//! The one place brain touches the operating system: folders, file writes and moves, code signatures, windows, and the clock.

pub mod account;
pub mod clock;
pub mod codesign;
pub mod dialog;
pub mod dirs;
pub mod editor;
pub mod fs;
pub mod ipc;
pub mod process;
pub mod screen;
#[cfg(feature = "secret")]
pub mod secret;
pub mod service;
pub mod shared_memory;

/// A string the OS takes and Unicode does not, for tests of what brain does with one.
#[doc(hidden)]
pub fn not_unicode() -> std::ffi::OsString {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
    #[cfg(windows)]
    return std::os::windows::ffi::OsStringExt::from_wide(&[0xd800]);
}

/// A way ONNX Runtime reaches a computer's GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gpu {
    CoreMl,
    DirectMl,
}

/// The way this build tries: Core ML on a Mac with Apple silicon, DirectML on 64-bit Intel and AMD
/// Windows. Whether there is a GPU that takes the model is learned by loading it.
pub const GPU: Option<Gpu> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some(Gpu::CoreMl)
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some(Gpu::DirectMl)
} else {
    None
};
