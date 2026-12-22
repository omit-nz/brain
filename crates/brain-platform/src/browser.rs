//! Opening a launch file in the person's default browser for `http`, never in the default app for
//! `.html`, which can be an editor.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// How the system's default browser for `http` is started: `program`, then `args`, then the file.
#[derive(Debug, PartialEq, Eq)]
pub struct Browser {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// The program a debug build with `BRAIN_BROWSER=<program>` runs in the browser's place, with the
/// file as its one argument, so no test opens the browser of whoever runs it.
fn stand_in() -> Option<PathBuf> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_BROWSER"))
        .flatten()
        .map(PathBuf::from)
}

fn could_not(why: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("could not open your browser: {why}"))
}

/// Opens `file` in the default browser for `http`. The file's path is the only argument that
/// names it, so whatever it holds is on no command line.
pub fn open(file: &Path) -> io::Result<()> {
    let stand_in = stand_in();
    let mut command = match &stand_in {
        Some(program) => Command::new(program),
        None => {
            let browser = default_for_http()?;
            let mut command = Command::new(&browser.program);
            command.args(&browser.args);
            command
        }
    };
    command.arg(file);
    // A browser run by its own program on Windows may stay in the foreground until it is closed.
    if cfg!(windows) && stand_in.is_none() {
        return command.spawn().map(drop).map_err(could_not);
    }
    let status = command.status().map_err(could_not)?;
    if status.success() {
        Ok(())
    } else {
        Err(could_not(format!(
            "{} failed ({status})",
            command.get_program().to_string_lossy()
        )))
    }
}

/// The default browser for `http` on this computer.
pub fn default_for_http() -> io::Result<Browser> {
    sys::default_for_http()
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{Browser, could_not};
    use std::io;
    use std::process::Command;

    /// Asks `NSWorkspace` which application opens an `http` address.
    const ASK: &str = "ObjC.import('AppKit'); \
        var app = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL(\
        $.NSURL.URLWithString('http://127.0.0.1/')); \
        app.isNil() ? '' : app.path.js";

    pub fn default_for_http() -> io::Result<Browser> {
        let out = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", ASK])
            .output()
            .map_err(could_not)?;
        let app = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || app.is_empty() {
            return Err(could_not("no application opens http addresses"));
        }
        Ok(Browser {
            program: "/usr/bin/open".into(),
            args: vec!["-a".into(), app.into()],
        })
    }
}

#[cfg(windows)]
mod sys {
    use super::{Browser, could_not};
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::null;

    use windows_sys::Win32::UI::Shell::{
        ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocQueryStringW,
    };

    pub fn default_for_http() -> io::Result<Browser> {
        let scheme: Vec<u16> = "http".encode_utf16().chain([0]).collect();
        let mut buffer = vec![0u16; 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: `scheme` is NUL-terminated and `buffer` holds `len` characters.
        let status = unsafe {
            AssocQueryStringW(
                ASSOCF_IS_PROTOCOL,
                ASSOCSTR_EXECUTABLE,
                scheme.as_ptr(),
                null(),
                buffer.as_mut_ptr(),
                &mut len,
            )
        };
        if status != 0 {
            return Err(could_not(format!(
                "no program opens http addresses ({status:#x})"
            )));
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Ok(Browser {
            program: std::ffi::OsString::from_wide(&buffer[..end]).into(),
            args: Vec::new(),
        })
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod sys {
    use super::Browser;
    use std::io;
    use std::path::{Path, PathBuf};

    pub fn default_for_http() -> io::Result<Browser> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map_or_else(|| home.join(".local/share"), PathBuf::from);
        let data_dirs: Vec<PathBuf> = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .collect();
        super::default_for_http_in(Path::new("xdg-settings"), &data_home, &data_dirs)
    }
}

/// The default browser for `http` as `xdg-settings` names it: its desktop file found under
/// `applications/` in `data_home`, then each of `data_dirs`, started by `gio launch` with the
/// file's full path.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn default_for_http_in(
    xdg_settings: &Path,
    data_home: &Path,
    data_dirs: &[PathBuf],
) -> io::Result<Browser> {
    let out = Command::new(xdg_settings)
        .args(["get", "default-web-browser"])
        .output()
        .map_err(could_not)?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || id.is_empty() || id.contains('/') {
        return Err(could_not("no default browser is set"));
    }
    std::iter::once(data_home)
        .chain(data_dirs.iter().map(PathBuf::as_path))
        .map(|dir| dir.join("applications").join(&id))
        .find(|file| file.is_file())
        .map(|file| Browser {
            program: "gio".into(),
            args: vec!["launch".into(), file.into()],
        })
        .ok_or_else(|| could_not(format!("{id} was not found")))
}
