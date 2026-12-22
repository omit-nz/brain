//! Whether another screen capture runs on this Mac. The capture whose segment file
//! `[hours] old_capture` names holds that file open for as long as it records, paused or not, so
//! a process other than this one holding it is a second capturer. Each process's open files are
//! asked for, and nothing else of it: libproc's own search by path also walks every process's
//! memory, too slow to run at each sample.

use std::ffi::{c_int, c_void};
use std::io::ErrorKind;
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
        unsafe { libc::proc_listpids(PROC_UID_ONLY, user, buffer, size) }
    })
}

/// Whether `pid` has the file open. A process or descriptor gone since it was listed has not,
/// and neither has a descriptor that is no file, which macOS refuses to say this of.
fn holds(pid: i32, device: u32, inode: u64) -> bool {
    let none = libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    };
    let descriptors = listed(none, |buffer, size| {
        // SAFETY: as in `my_processes`.
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, buffer, size) }
    });
    descriptors.iter().any(|d| {
        // SAFETY: the struct is plain numbers, for which all zeroes is a value.
        let mut info: VnodeFd = unsafe { mem::zeroed() };
        let size = size_of::<VnodeFd>() as c_int;
        // SAFETY: `info` holds `size` bytes.
        let read = unsafe {
            libc::proc_pidfdinfo(
                pid,
                d.proc_fd,
                PROC_PIDFDVNODEINFO,
                ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        let file = info.vnode.vi_stat;
        read == size && file.vst_dev == device && file.vst_ino == inode
    })
}

/// What one of libproc's list calls gives: asked with no buffer for the room the list takes,
/// then filled. Empty when the call fails.
fn listed<T: Clone>(zero: T, list: impl Fn(*mut c_void, c_int) -> c_int) -> Vec<T> {
    let bytes = |said: c_int| usize::try_from(said).unwrap_or(0);
    // macOS's answer has room to spare for what appears in between.
    let mut items = vec![zero; bytes(list(ptr::null_mut(), 0)) / size_of::<T>()];
    let size = c_int::try_from(size_of_val(items.as_slice())).unwrap_or(0);
    let filled = bytes(list(items.as_mut_ptr().cast(), size));
    items.truncate(filled / size_of::<T>());
    items
}

#[cfg(test)]
mod tests {
    use super::any_other;

    #[test]
    fn a_list_macos_does_not_give_counts_as_another() {
        assert!(any_other(&[], 7, |_| false));
        assert!(any_other(&[7, 8], 7, |_| true));
        assert!(!any_other(&[7], 7, |_| true));
        assert!(!any_other(&[8], 7, |_| false));
    }
}
