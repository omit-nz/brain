//! A file someone asked to have read: a path as bytes, and its content only when it is a regular
//! file, never what a link points at and, shown for Unix only, never by waiting on a pipe.

use std::io::{self, Read};

use crate::fs::open_itself;
use std::path::{Path, PathBuf};

/// The path `bytes` spell, or `None` where the system's paths cannot hold them.
#[cfg(unix)]
pub fn path(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(std::ffi::OsStr::from_bytes(bytes).into())
}

/// The path `bytes` spell, or `None` where the system's paths cannot hold them.
#[cfg(windows)]
pub fn path(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

/// The content of the regular file at `path`, checked on the handle that is read.
pub fn read_regular(path: &Path) -> io::Result<Vec<u8>> {
    read_regular_at_most(path, u64::MAX)
}

/// `read_regular`, reading no more than the first `most` bytes.
pub fn read_regular_at_most(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut content = Vec::new();
    open_regular(path)?.take(most).read_to_end(&mut content)?;
    Ok(content)
}

/// Opens the regular file at `path`, checked on the handle, and nothing a link there names.
pub(crate) fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    let file = open_itself(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || is_reparse_point(&meta) {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

#[cfg(unix)]
fn is_reparse_point(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(test)]
mod at_most_tests {
    use super::*;
    use crate::fs::{Privacy, write_atomic};

    #[test]
    fn a_bounded_read_stops_at_its_bound() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("a");
        let name = Path::new("a");
        write_atomic(dir.path(), name, b"0123456789", Privacy::Private).unwrap();
        assert_eq!(read_regular_at_most(&at, 4).unwrap(), b"0123");
        assert_eq!(read_regular(&at).unwrap(), b"0123456789");
    }
}
