//! A file someone asked to have read: a path as bytes, and its content only when it is a regular
//! file, never what a link points at and never by waiting on a pipe.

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
    let mut file = open_itself(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || is_reparse_point(&meta) {
        return Err(io::Error::other("not a regular file"));
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content)?;
    Ok(content)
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
