//! Reading a line the person types without showing it, such as a key pasted into a terminal.

use std::io::{self, BufRead, IsTerminal};

use zeroize::Zeroizing;

/// One line of standard input, its buffer wiped when dropped. When standard input is a terminal
/// the typing is not shown, and echo comes back however the read ends; piped input is read as it
/// is.
pub fn read_line_hidden() -> io::Result<Zeroizing<String>> {
    let stdin = io::stdin();
    let mut line = Zeroizing::new(String::new());
    if !stdin.is_terminal() {
        stdin.lock().read_line(&mut line)?;
        return Ok(line);
    }
    let echo = EchoOff::new()?;
    let read = stdin.lock().read_line(&mut line);
    drop(echo);
    // The Enter that ended the line was not shown either.
    eprintln!();
    read?;
    Ok(line)
}

/// Echo off on standard input until dropped.
#[cfg(unix)]
struct EchoOff(rustix::termios::Termios);

#[cfg(unix)]
impl EchoOff {
    fn new() -> io::Result<EchoOff> {
        use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
        let before = tcgetattr(io::stdin())?;
        let mut quiet = before.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        tcsetattr(io::stdin(), OptionalActions::Now, &quiet)?;
        Ok(EchoOff(before))
    }
}

#[cfg(unix)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        use rustix::termios::{OptionalActions, tcsetattr};
        let _ = tcsetattr(io::stdin(), OptionalActions::Now, &self.0);
    }
}

#[cfg(windows)]
struct EchoOff(windows_sys::Win32::Foundation::HANDLE, u32);

#[cfg(windows)]
impl EchoOff {
    fn new() -> io::Result<EchoOff> {
        use windows_sys::Win32::System::Console::{
            ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
        };
        // SAFETY: the standard input handle of this process, and a mode read into a local.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            if GetConsoleMode(handle, &mut mode) == 0
                || SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(EchoOff(handle, mode))
        }
    }
}

#[cfg(windows)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::SetConsoleMode;
        // SAFETY: the handle and mode `new` read.
        unsafe {
            SetConsoleMode(self.0, self.1);
        }
    }
}

/// A system with no way brain knows to turn echo off: the line is read as it is typed.
#[cfg(not(any(unix, windows)))]
struct EchoOff;

#[cfg(not(any(unix, windows)))]
impl EchoOff {
    fn new() -> io::Result<EchoOff> {
        Ok(EchoOff)
    }
}
