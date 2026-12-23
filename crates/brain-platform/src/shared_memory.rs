//! SQLite's `SetEndOfFile` on Windows, for the shared memory of a database whose last writer was
//! killed.
//!
//! The first process to open a database in WAL mode cuts its `-shm` to nothing, and Windows
//! refuses to cut a file that is still mapped anywhere, as a killed process's can be for a moment
//! after its locks have gone. SQLite 3.54 then zeroes the start of the file instead
//! (`winZeroSharedMemory`), which makes every reader build the index again from the log; the
//! 3.53.4 inside SQLCipher 4.19 returns the error, and the open fails. This is 3.54's answer, put
//! in through the system call table SQLite keeps for it. Remove it once the bundled SQLite is
//! 3.54 or later: rusqlite 0.42, which `ll-core` and `omit-agent-trace` have to allow first.

/// A system call as SQLite's `xSetSystemCall` takes one.
pub type SystemCall = unsafe extern "C" fn();

/// The system calls SQLite is to make through brain, by SQLite's names for them.
pub fn system_calls() -> Vec<(&'static std::ffi::CStr, SystemCall)> {
    #[cfg(windows)]
    {
        type Real = unsafe extern "system" fn(windows_sys::Win32::Foundation::HANDLE) -> i32;
        // SAFETY: SQLite calls the pointer back as the `SetEndOfFile` it is named for.
        let call = unsafe { std::mem::transmute::<Real, SystemCall>(windows::set_end_of_file) };
        vec![(c"SetEndOfFile", call)]
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Whether the first `len` units of `name`, a path as Windows gives one, end in `-shm`, in any
/// case, as Windows names files. A `len` that did not fit in `name` is the size Windows asks for,
/// not a name.
#[cfg(any(windows, test))]
fn names_shared_memory(name: &[u16], len: usize) -> bool {
    let shm = "-shm".encode_utf16();
    len < name.len()
        && len >= 4
        && name[len - 4..len].iter().zip(shm).all(|(&unit, want)| {
            u8::try_from(unit).is_ok_and(|b| b.to_ascii_lowercase() as u16 == want)
        })
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::{
        ERROR_USER_MAPPED_FILE, GetLastError, HANDLE, SetLastError,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_CURRENT, FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, SetEndOfFile,
        SetFilePointerEx, WriteFile,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    /// `SetEndOfFile`, but a `-shm` cut to nothing while it is mapped has its header zeroed.
    ///
    /// # Safety
    ///
    /// `handle` is an open file, as `SetEndOfFile` asks. SQLite holds the lock that makes it the
    /// `-shm`'s only user whenever it cuts one to nothing.
    pub unsafe extern "system" fn set_end_of_file(handle: HANDLE) -> i32 {
        // SAFETY: the caller's handle, passed on.
        unsafe {
            if SetEndOfFile(handle) != 0 {
                return 1;
            }
            let error = GetLastError();
            if error == ERROR_USER_MAPPED_FILE
                && at_the_start(handle)
                && is_shared_memory(handle)
                && zero_header(handle)
            {
                return 1;
            }
            SetLastError(error);
            0
        }
    }

    /// Whether the file is being cut to nothing: a cut is made at the handle's position.
    unsafe fn at_the_start(handle: HANDLE) -> bool {
        let mut at = -1;
        // SAFETY: the caller's handle, and `at` outlives the call.
        unsafe { SetFilePointerEx(handle, 0, &mut at, FILE_CURRENT) != 0 && at == 0 }
    }

    /// Only a `-shm` can be built again: zeroes over any other file would be a loss.
    unsafe fn is_shared_memory(handle: HANDLE) -> bool {
        // The longest path Windows has, in UTF-16 units.
        let mut name = vec![0u16; 32_768];
        // SAFETY: `name` holds the number of units given.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                name.as_mut_ptr(),
                name.len() as u32,
                FILE_NAME_NORMALIZED,
            )
        } as usize;
        super::names_shared_memory(&name, len)
    }

    /// The first 8 bytes, as SQLite 3.54 zeroes them.
    unsafe fn zero_header(handle: HANDLE) -> bool {
        let zeroes = [0u8; 8];
        let mut wrote = 0;
        let mut start = OVERLAPPED::default();
        // SAFETY: SQLite opens a `-shm` for calls that finish before they return, so nothing here
        // is used after it.
        let ok = unsafe {
            WriteFile(
                handle,
                zeroes.as_ptr(),
                zeroes.len() as u32,
                &mut wrote,
                &mut start,
            )
        };
        ok != 0 && wrote as usize == zeroes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::names_shared_memory;

    fn named(path: &str, room: usize) -> bool {
        let mut name: Vec<u16> = path.encode_utf16().collect();
        let len = name.len();
        name.resize(room.max(len), 0);
        names_shared_memory(&name, len)
    }

    #[test]
    fn only_a_name_ending_in_shm_in_any_case_is_shared_memory() {
        assert!(named(r"C:\data\brain.db-shm", 64));
        assert!(named(r"C:\data\BRAIN.DB-SHM", 64));
        assert!(named(r"C:\data\brain.db-Shm", 64));
        assert!(!named(r"C:\data\brain.db", 64));
        assert!(!named(r"C:\data\brain.db-wal", 64));
        assert!(!named("shm", 64));
        // A length that did not fit the buffer is the size Windows asks for, not a name.
        let name: Vec<u16> = "x-shm".encode_utf16().collect();
        assert!(!names_shared_memory(&name, name.len()));
        assert!(!names_shared_memory(&name, name.len() + 9));
    }
}
