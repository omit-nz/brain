//! Whether another screen capture runs on this Mac. The capture whose segment file
//! `[hours] old_capture` names holds that file open for as long as it records, paused or not, so
//! a process other than this one holding it is a second capturer. Each process's open files are
//! asked for, and nothing else of it: libproc's own search by path also walks every process's
//! memory, too slow to run at each sample.

use std::ffi::{c_int, c_void};
use std::io::{self, ErrorKind};
use std::mem;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::ptr;

// libproc's numbers, which `libc` does not declare.
const PROC_UID_ONLY: u32 = 4;
const PROC_PIDFDVNODEINFO: c_int = 1;

/// libproc's `struct vnode_fdinfo`: what it says of the descriptor, then of the file.
#[repr(C)]
struct VnodeFd {
    descriptor: [u64; 3],
    vnode: libc::vnode_info,
}

/// Whether a process other than this one holds `segments` open; `true` when that can't be told.
/// A file that is not there is held by nobody.
pub(in crate::screen) fn held_by_another(segments: &Path) -> bool {
    match std::fs::metadata(segments) {
        Err(e) => e.kind() != ErrorKind::NotFound,
        // A device number is 32 bits wide here; `Metadata` widens it.
        Ok(file) => any_other(&my_processes(), std::process::id(), |pid| {
            holds(pid, file.dev() as u32, file.ino())
        }),
    }
}

/// Whether one of `processes` other than `own` holds the file. A list with nobody on it is one
/// macOS did not give, since this process is always among this user's.
fn any_other(processes: &[i32], own: u32, holds: impl Fn(i32) -> bool) -> bool {
    processes.is_empty()
        || processes
            .iter()
            .any(|&pid| u32::try_from(pid) != Ok(own) && holds(pid))
}

/// This user's processes; none when macOS does not say.
fn my_processes() -> Vec<i32> {
    let user = rustix::process::geteuid().as_raw();
    listed(0, |buffer, size| {
        // SAFETY: `listed` gives a buffer of `size` bytes, or a null one of none.
        said(|| unsafe { libc::proc_listpids(PROC_UID_ONLY, user, buffer, size) })
    })
    .unwrap_or_default()
}

/// Whether `pid` has the file open. A descriptor macOS will not say this of, as one closed since
/// it was listed (ENOENT) or one it refuses (EPERM), is taken not to be the file: an ordinary
/// Mac has dozens of them, so counting them as held would stop capture for good.
fn holds(pid: i32, device: u32, inode: u64) -> bool {
    let none = libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    };
    let descriptors = listed(none, |buffer, size| {
        // SAFETY: as in `my_processes`.
        said(|| unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, buffer, size) })
    });
    has_file(descriptors, |fd| {
        // SAFETY: the struct is plain numbers, for which all zeroes is a value.
        let mut info: VnodeFd = unsafe { mem::zeroed() };
        let size = size_of::<VnodeFd>() as c_int;
        // SAFETY: `info` holds `size` bytes.
        let read = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd,
                PROC_PIDFDVNODEINFO,
                ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        let file = info.vnode.vi_stat;
        read == size && file.vst_dev == device && file.vst_ino == inode
    })
}

/// Whether a process's listing has the file, as `is_it` says of each descriptor that is a
/// file's. A list macOS refuses counts as having it, since that can't be told; a process gone
/// since it was listed (ESRCH) has nothing open.
fn has_file(listing: io::Result<Vec<libc::proc_fdinfo>>, is_it: impl Fn(c_int) -> bool) -> bool {
    match listing {
        Ok(descriptors) => descriptors
            .iter()
            .any(|d| d.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32 && is_it(d.proc_fd)),
        Err(e) => e.raw_os_error() != Some(libc::ESRCH),
    }
}

/// What one of libproc's list calls says it gave, in bytes. It says none both when it fails and
/// when there is nothing to give, which only `errno` tells apart.
fn said(call: impl FnOnce() -> c_int) -> io::Result<usize> {
    // SAFETY: errno is this thread's own.
    unsafe { *libc::__error() = 0 };
    let bytes = usize::try_from(call()).unwrap_or(0);
    let error = io::Error::last_os_error();
    match (bytes, error.raw_os_error()) {
        (0, Some(code)) if code != 0 => Err(error),
        _ => Ok(bytes),
    }
}

/// What one of libproc's list calls gives: asked with no buffer for the room the list takes,
/// then filled.
fn listed<T: Clone>(
    zero: T,
    list: impl Fn(*mut c_void, c_int) -> io::Result<usize>,
) -> io::Result<Vec<T>> {
    // One more than was said, so a list of just that length leaves the buffer unfilled.
    let mut room = list(ptr::null_mut(), 0)? / size_of::<T>() + 1;
    loop {
        let mut items = vec![zero.clone(); room];
        let size = size_of_val(items.as_slice());
        let given = c_int::try_from(size).map_err(io::Error::other)?;
        let filled = list(items.as_mut_ptr().cast(), given)?;
        // A filled buffer may have cut the list short.
        if filled < size {
            items.truncate(filled / size_of::<T>());
            return Ok(items);
        }
        room *= 2;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::{c_int, c_void};
    use std::io;

    use super::{any_other, has_file, listed, said};

    #[test]
    fn a_process_macos_will_not_list_counts_as_another() {
        let failed = |code| Err(io::Error::from_raw_os_error(code));
        assert!(has_file(failed(libc::EPERM), |_| false));
        assert!(!has_file(failed(libc::ESRCH), |_| false));
    }

    #[test]
    fn only_a_files_descriptor_is_asked_about() {
        let open = |proc_fd, kind: c_int| libc::proc_fdinfo {
            proc_fd,
            proc_fdtype: kind as u32,
        };
        let listing = || {
            Ok(vec![
                open(3, libc::PROX_FDTYPE_SOCKET),
                open(4, libc::PROX_FDTYPE_VNODE),
            ])
        };
        assert!(!has_file(listing(), |fd| fd == 3));
        assert!(has_file(listing(), |fd| fd == 4));
    }

    /// Ten entries, where the size asked first said two: the list grew in between.
    #[test]
    fn a_list_that_filled_its_buffer_is_asked_for_again() {
        let each = size_of::<i32>();
        let items = listed(0_i32, |buffer: *mut c_void, size| {
            Ok(if buffer.is_null() {
                2 * each
            } else {
                (10 * each).min(size as usize)
            })
        });
        assert_eq!(items.unwrap().len(), 10);
    }

    #[test]
    fn a_list_of_the_length_said_is_asked_for_once() {
        let fills = Cell::new(0);
        let items = listed(0_i32, |buffer: *mut c_void, _| {
            fills.set(fills.get() + u32::from(!buffer.is_null()));
            Ok(2 * size_of::<i32>())
        });
        assert_eq!((items.unwrap().len(), fills.get()), (2, 1));
    }

    #[test]
    fn a_refused_call_is_an_error_and_an_empty_answer_is_not() {
        // SAFETY: errno is this thread's own.
        let set = |code| unsafe { *libc::__error() = code };
        let refused = said(|| {
            set(libc::EPERM);
            0
        });
        assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::EPERM));
        // What an earlier call left behind says nothing about this one.
        set(libc::EPERM);
        assert_eq!(said(|| 0).unwrap(), 0);
    }

    #[test]
    fn a_list_macos_does_not_give_counts_as_another() {
        assert!(any_other(&[], 7, |_| false));
        assert!(any_other(&[7, 8], 7, |_| true));
        assert!(!any_other(&[7], 7, |_| true));
        assert!(!any_other(&[8], 7, |_| false));
    }
}
