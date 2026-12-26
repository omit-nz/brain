//! Reading a line the person types without showing it, such as a key pasted into a terminal.

use std::io::{self, BufRead, IsTerminal, Read};

use zeroize::{Zeroize, Zeroizing};

/// One line of standard input, held in a buffer that is zeroed when it is dropped (copies the
/// system or the terminal made along the way are not). When standard input is a terminal the
/// typing is not shown, and the terminal is put back as it was however the read ends: Enter,
/// end of input, an error, or Ctrl-C, which ends the read with `ErrorKind::Interrupted` instead of
/// stopping the process with echo still off. Piped input is read as it is, and a piped line longer
/// than `LINE_MOST` bytes grows the buffer, which leaves the smaller one before it not zeroed.
pub fn read_line_hidden() -> io::Result<Zeroizing<String>> {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        let mut line = Zeroizing::new(String::with_capacity(LINE_MOST));
        stdin.lock().read_line(&mut line)?;
        return Ok(line);
    }
    let quiet = Quiet::new(&stdin)?;
    let read = take_line(stdin.lock());
    drop(quiet);
    // The Enter that ended the line was not shown either.
    eprintln!();
    read
}

/// The longest line `take_line` takes, and the room a piped one is given, in bytes.
const LINE_MOST: usize = 4096;

/// Cuts `bytes` to its first `keep`, zeroing the rest: a shorter `Vec` alone leaves them in the
/// buffer until the line is dropped, however long its caller holds it.
fn cut(bytes: &mut Vec<u8>, keep: usize) {
    bytes[keep..].zeroize();
    bytes.truncate(keep);
}

/// Bytes up to Enter, read one at a time as a terminal with line editing off sends them. Backspace
/// takes back one character and Ctrl-U the whole line; Ctrl-C stops the read, and Ctrl-D ends it
/// only on an empty line that has not run over. The buffer has room for `LINE_MOST` bytes from the
/// start and a longer line is refused, so it never grows and leaves no copy that is not zeroed. The
/// refusal waits for Enter, with the bytes past the room dropped: stopping in the middle would
/// leave the rest of a paste for the shell once the terminal is put back, shown and run. Ctrl-U
/// clears the overflow with the line.
fn take_line(mut from: impl Read) -> io::Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(LINE_MOST));
    let mut over = false;
    let mut one = [0u8; 1];
    loop {
        match from.read(&mut one) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
        match one[0] {
            b'\r' | b'\n' => break,
            0x03 => {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "stopped with Ctrl-C",
                ));
            }
            0x04 if bytes.is_empty() && !over => break,
            0x04 => {}
            0x7f | 0x08 => {
                // One character, which in UTF-8 is its continuation bytes and the byte before.
                let start = bytes.iter().rposition(|b| b & 0xc0 != 0x80);
                cut(&mut bytes, start.unwrap_or(0));
            }
            0x15 => {
                cut(&mut bytes, 0);
                over = false;
            }
            _ if over || bytes.len() >= LINE_MOST => over = true,
            b => bytes.push(b),
        }
        one[0] = 0;
    }
    if over {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the line typed is longer than {LINE_MOST} bytes"),
        ));
    }
    let text = String::from_utf8(std::mem::take(&mut *bytes)).map_err(|e| {
        // Zeroed before it is dropped, as `bytes` would have been.
        let _ = Zeroizing::new(e.into_bytes());
        io::Error::new(io::ErrorKind::InvalidData, "the line typed is not UTF-8")
    })?;
    Ok(Zeroizing::new(text))
}

/// The terminal on `fd` with echo, line editing and signal keys off until dropped, so a Ctrl-C
/// reaches `take_line` as a byte and the terminal is put back by this drop, not left as it was.
#[cfg(unix)]
struct Quiet<F: rustix::fd::AsFd> {
    fd: F,
    before: rustix::termios::Termios,
}

#[cfg(unix)]
impl<F: rustix::fd::AsFd> Quiet<F> {
    fn new(fd: F) -> io::Result<Quiet<F>> {
        use rustix::termios::{
            LocalModes, OptionalActions, SpecialCodeIndex, tcgetattr, tcsetattr,
        };
        let before = tcgetattr(&fd)?;
        let mut quiet = before.clone();
        quiet
            .local_modes
            .remove(LocalModes::ECHO | LocalModes::ICANON | LocalModes::ISIG);
        quiet.special_codes[SpecialCodeIndex::VMIN] = 1;
        quiet.special_codes[SpecialCodeIndex::VTIME] = 0;
        tcsetattr(&fd, OptionalActions::Now, &quiet)?;
        Ok(Quiet { fd, before })
    }
}

#[cfg(unix)]
impl<F: rustix::fd::AsFd> Drop for Quiet<F> {
    fn drop(&mut self) {
        use rustix::termios::{OptionalActions, tcsetattr};
        let _ = tcsetattr(&self.fd, OptionalActions::Now, &self.before);
    }
}

#[cfg(windows)]
struct Quiet(windows_sys::Win32::Foundation::HANDLE, u32);

#[cfg(windows)]
impl Quiet {
    fn new(_: &io::Stdin) -> io::Result<Quiet> {
        use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
        // SAFETY: asks for the standard input handle of this process.
        Quiet::of(unsafe { GetStdHandle(STD_INPUT_HANDLE) })
    }

    /// `handle` with echo off, or a refusal: a terminal such as Git Bash's is a pipe with a
    /// terminal's name, whose echo brain cannot turn off, so nothing is read from it.
    fn of(handle: windows_sys::Win32::Foundation::HANDLE) -> io::Result<Quiet> {
        use windows_sys::Win32::System::Console::{
            ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, GetConsoleMode,
            SetConsoleMode,
        };
        let off = ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT;
        // SAFETY: a mode read into a local; a handle that is no console's is refused by the call.
        unsafe {
            let mut mode = 0;
            if GetConsoleMode(handle, &mut mode) == 0 || SetConsoleMode(handle, mode & !off) == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "brain cannot hide what you type in this terminal, so it reads nothing here: \
                     use PowerShell or Windows Terminal",
                ));
            }
            Ok(Quiet(handle, mode))
        }
    }
}

#[cfg(windows)]
impl Drop for Quiet {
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
struct Quiet;

#[cfg(not(any(unix, windows)))]
impl Quiet {
    fn new(_: &io::Stdin) -> io::Result<Quiet> {
        Ok(Quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handle that is no console's, as Git Bash's terminal gives: refused, with what to do.
    #[cfg(windows)]
    #[test]
    fn a_terminal_brain_cannot_quiet_is_refused_with_what_to_use() {
        use std::os::windows::io::AsRawHandle;
        let file = tempfile::tempfile().unwrap();
        let e = Quiet::of(file.as_raw_handle()).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(
            e.to_string().contains("use PowerShell or Windows Terminal"),
            "{e}"
        );
    }

    #[test]
    fn a_line_too_long_is_read_to_its_enter_before_it_is_refused() {
        let mut typed = vec![b'a'; 5000];
        typed.extend_from_slice(b"\nnext");
        let mut from = &typed[..];
        let e = take_line(&mut from).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(from, b"next");
        let mut typed = vec![b'a'; 5000];
        typed.extend_from_slice(b"\x15right\n");
        let got = take_line(&typed[..]).unwrap();
        assert_eq!(got.as_str(), "right");
        assert_eq!(got.capacity(), LINE_MOST);
        let mut typed = vec![b'a'; 5000];
        typed.extend_from_slice(b"\x03\n");
        let e = take_line(&typed[..]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn ctrl_d_on_a_line_that_ran_over_and_was_rubbed_out_is_ignored() {
        // Over the room, then every byte in the buffer taken back: the line still ran over.
        let mut typed = vec![b'a'; LINE_MOST + 10];
        typed.extend(std::iter::repeat_n(0x7f, LINE_MOST));
        typed.extend_from_slice(b"\x04\nnext");
        let mut from = &typed[..];
        let e = take_line(&mut from).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(from, b"next", "the read stopped before its Enter");
    }

    #[test]
    fn ctrl_d_inside_a_line_is_not_put_into_it() {
        let got = take_line(&b"ab\x04cd\n"[..]).unwrap();
        assert_eq!(got.as_str(), "abcd");
        assert_eq!(take_line(&b"\x04rest"[..]).unwrap().as_str(), "");
    }

    #[test]
    fn a_line_longer_than_the_buffer_is_refused_and_the_buffer_never_grows() {
        let mut most = vec![b'a'; LINE_MOST];
        most.push(b'\n');
        let got = take_line(&most[..]).unwrap();
        assert_eq!(got.len(), LINE_MOST);
        assert_eq!(got.capacity(), LINE_MOST);
        assert_eq!(take_line(&b"short\n"[..]).unwrap().capacity(), LINE_MOST);
        let mut over = vec![b'a'; LINE_MOST + 1];
        over.push(b'\n');
        let e = take_line(&over[..]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_line_ends_at_enter_and_takes_back_what_was_rubbed_out() {
        let got = take_line(&b"ab\x7fc\xc3\xa9\x7fd\rrest"[..]).unwrap();
        assert_eq!(got.as_str(), "acd");
        let got = take_line(&b"wrong\x15right\n"[..]).unwrap();
        assert_eq!(got.as_str(), "right");
    }

    #[test]
    fn what_is_taken_back_is_zeroed_in_the_buffer() {
        // Each with how many bytes the line held at its longest.
        for (typed, most) in [
            (&b"ab-secret\x15ab\n"[..], 9),
            (b"abcd\xc3\xa9f\x7f\x7f\x08\x7f\n", 7),
        ] {
            let mut got = take_line(typed).unwrap();
            assert_eq!(got.as_str(), "ab");
            // SAFETY: nothing is written, so the text stays UTF-8.
            let rest = unsafe { got.as_mut_vec() }.spare_capacity_mut();
            let left: Vec<u8> = rest[..most - 2]
                .iter()
                // SAFETY: `take_line` wrote a byte in each of the first `most` places.
                .map(|b| unsafe { b.assume_init() })
                .collect();
            assert!(left.iter().all(|b| *b == 0), "{left:?}");
        }
    }

    #[test]
    fn ctrl_c_stops_the_read() {
        let e = take_line(&b"half a key\x03more\n"[..]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    /// The old guard turned echo off and left Ctrl-C to the terminal, whose signal ends the process
    /// before any drop runs. Here Ctrl-C is a byte the read stops at, and the drop that follows
    /// puts every mode back, on a real terminal's modes. Runs on the Linux and macOS runners.
    #[cfg(unix)]
    #[test]
    fn ctrl_c_at_the_hidden_prompt_puts_echo_back() {
        use rustix::fs::{Mode, OFlags, open};
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use rustix::termios::{LocalModes, tcgetattr};

        let main = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&main).unwrap();
        unlockpt(&main).unwrap();
        let name = ptsname(&main, Vec::new()).unwrap();
        let side = open(
            name.as_c_str(),
            OFlags::RDWR | OFlags::NOCTTY,
            Mode::empty(),
        )
        .unwrap();
        let before = tcgetattr(&side).unwrap();
        let on = LocalModes::ECHO | LocalModes::ICANON | LocalModes::ISIG;
        assert!(before.local_modes.contains(on), "{:?}", before.local_modes);

        let quiet = Quiet::new(&side).unwrap();
        let during = tcgetattr(&side).unwrap();
        assert!(
            !during.local_modes.intersects(on),
            "{:?}",
            during.local_modes
        );
        rustix::io::write(&main, b"zk_half\x03").unwrap();
        let read = take_line(std::fs::File::from(side.try_clone().unwrap()));
        assert_eq!(read.unwrap_err().kind(), io::ErrorKind::Interrupted);
        drop(quiet);

        // PENDIN is a status the kernel keeps, not a mode brain sets: macOS raises it when line
        // editing comes back on, so it is left out of the comparison.
        let after = tcgetattr(&side).unwrap();
        assert_eq!(
            after.local_modes - LocalModes::PENDIN,
            before.local_modes - LocalModes::PENDIN,
            "the terminal was not put back"
        );
    }
}
