//! Opening a launch file in the person's default browser for `http`, never in the default app for
//! `.html`, which can be an editor.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How the system's default browser for `http` is started: `program`, then `args`, then the file.
#[derive(Debug)]
pub struct Browser {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

fn could_not(why: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("could not open your browser: {why}"))
}

/// Runs `program` with `args` and gives its output, naming the program if it cannot start.
#[cfg(not(windows))]
fn output(program: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| could_not(format!("{}: {e}", program.display())))
}

/// Opens `file` in the default browser for `http`. The file's path is the only argument that
/// names it, so whatever it holds is on no command line. A debug build with
/// `BRAIN_BROWSER=<program>` runs that program in the browser's place, with the file as its one
/// argument. The browser's standard streams are null. On macOS and Linux it gets none of the
/// caller's, so a caller whose output is captured, or is a protocol, neither waits for the browser
/// to close nor reads what it prints. On Windows `Command` starts it with handle inheritance on,
/// and nothing here starts a process that inherits nothing, so it may hold brain's own stdout and
/// stderr where those are inheritable, and a shell capturing `brain open` can wait until it
/// closes. Untried on Windows, as the spec says.
pub fn open(file: &Path) -> io::Result<()> {
    let stand_in = crate::debug::var("BRAIN_BROWSER").map(PathBuf::from);
    let browser = match stand_in {
        Some(program) => Browser {
            program,
            args: Vec::new(),
        },
        None => sys::default_for_http()?,
    };
    let mut command = Command::new(&browser.program);
    command
        .args(&browser.args)
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let named = |e: io::Error| could_not(format!("{}: {e}", browser.program.display()));
    // A browser run by its own program on Windows may stay in the foreground until it is closed.
    if cfg!(windows) {
        return command.spawn().map(drop).map_err(named);
    }
    let status = command.status().map_err(named)?;
    if status.success() {
        Ok(())
    } else {
        Err(could_not(format!(
            "{} failed ({status})",
            browser.program.display()
        )))
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{Browser, could_not, output};
    use std::io;
    use std::path::Path;

    /// Asks `NSWorkspace` which application opens an `http` address. Nothing that does prints an
    /// empty line.
    const ASK: &str = "ObjC.import('AppKit'); \
        var app = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL(\
        $.NSURL.URLWithString('http://127.0.0.1/')); \
        app.isNil() ? '' : app.path.js";

    pub fn default_for_http() -> io::Result<Browser> {
        let program = Path::new("/usr/bin/osascript");
        let out = output(program, &["-l", "JavaScript", "-e", ASK])?;
        if !out.status.success() {
            return Err(could_not(format!(
                "{} failed ({}): {}",
                program.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        let app = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if app.is_empty() {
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

    use windows_sys::Win32::Foundation::E_POINTER;
    use windows_sys::Win32::UI::Shell::{
        ASSOCF_IS_PROTOCOL, ASSOCF_NOTRUNCATE, ASSOCSTR_EXECUTABLE, AssocQueryStringW,
    };
    use windows_sys::core::HRESULT;

    /// The program registered for `http`, run with the file alone. This drops the rest of the
    /// registered command: its arguments (a profile, `-osint -url`) and what a launcher stub is
    /// told to start. A Store browser registers an app id and may name no program that runs.
    /// Both are to be tried on a Windows computer before `brain open` ships.
    pub fn default_for_http() -> io::Result<Browser> {
        let scheme: Vec<u16> = "http".encode_utf16().chain([0]).collect();
        let mut buffer = vec![0u16; 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: `scheme` is NUL-terminated and `buffer` holds `len` characters.
        let status = unsafe {
            AssocQueryStringW(
                // A path longer than the buffer is an error, never a part of it.
                ASSOCF_IS_PROTOCOL | ASSOCF_NOTRUNCATE,
                ASSOCSTR_EXECUTABLE,
                scheme.as_ptr(),
                null(),
                buffer.as_mut_ptr(),
                &mut len,
            )
        };
        named(status, &buffer)
    }

    /// The browser named by `wide`, a program's path up to its first NUL, once Windows says with
    /// `status` that it is there whole. An empty one, which a registration with no program gives,
    /// is no browser.
    pub(super) fn named(status: HRESULT, wide: &[u16]) -> io::Result<Browser> {
        // What a buffer too small for the path is said with.
        if status == E_POINTER {
            return Err(could_not("its path is too long to read"));
        }
        if status != 0 {
            return Err(could_not(format!(
                "no program opens http addresses ({status:#x})"
            )));
        }
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        if end == 0 {
            return Err(could_not("no program opens http addresses"));
        }
        Ok(Browser {
            program: std::ffi::OsString::from_wide(&wide[..end]).into(),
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
            .map(PathBuf::from)
            .filter(|d| d.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let data_dirs: Vec<PathBuf> = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
            .split(':')
            .map(PathBuf::from)
            .collect();
        super::default_for_http_in(Path::new("xdg-settings"), &data_home, &data_dirs)
    }
}

/// The default browser for `http` as `xdg-settings` names it: its desktop file found under
/// `applications/` in `data_home`, then each of `data_dirs`, started by `gio launch` with the
/// file's full path. A folder that is not a full path is skipped, as the XDG base directory rules
/// say, so no file in whatever folder brain runs from is ever started.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn default_for_http_in(
    xdg_settings: &Path,
    data_home: &Path,
    data_dirs: &[PathBuf],
) -> io::Result<Browser> {
    let out = output(xdg_settings, &["get", "default-web-browser"])?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || id.is_empty() || id.contains('/') {
        return Err(could_not("no default browser is set"));
    }
    std::iter::once(data_home)
        .chain(data_dirs.iter().map(PathBuf::as_path))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("applications").join(&id))
        .find(|file| file.is_file())
        .map(|file| Browser {
            program: "gio".into(),
            args: vec!["launch".into(), file.into()],
        })
        .ok_or_else(|| could_not(format!("{id} was not found")))
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::Foundation::{E_FAIL, E_POINTER};

    use super::sys::named;

    #[test]
    fn an_empty_program_name_is_no_browser() {
        let err = named(0, &[0, 0]).unwrap_err();
        assert!(
            err.to_string().contains("no program opens http addresses"),
            "{err}"
        );
        let wide: Vec<u16> = "C:\\b.exe\0junk".encode_utf16().collect();
        let browser = named(0, &wide).unwrap();
        assert_eq!(browser.program, std::path::Path::new("C:\\b.exe"));
        // What Windows did not say is whole is never read, whatever the buffer holds.
        for (status, why) in [
            (E_POINTER, "its path is too long to read"),
            (E_FAIL, "no program opens http addresses (0x80004005)"),
        ] {
            let err = named(status, &wide).unwrap_err();
            assert!(err.to_string().ends_with(why), "{err}");
        }
    }
}
