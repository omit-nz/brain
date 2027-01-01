//! Every file write and move brain makes, and who a file is. Nothing here deletes a note: taking
//! one away is a move into the archive, so nothing is lost without its owner saying so. `remove`
//! is for brain's own files: leftovers and old copies of its stores. The one exception is
//! `remove_unchanged`: after a verified removal from a team, it deletes a copy of a teammate's note
//! that sync received, and only while the file still holds the bytes sync wrote.

mod backup;

pub use backup::exclude_from_backup;

use std::fmt;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub enum Privacy {
    /// Owner-only (`0600` on Unix): stores, ledgers, keys. On Windows the file takes the ACL of
    /// its folder, which is owner-only under the person's profile and not promised elsewhere.
    Private,
    /// Whatever the process umask allows for a new file; a file that exists keeps its mode, so a
    /// note its owner locked down stays that way.
    Normal,
}

/// A symlink, or on Windows a junction or other name-surrogate reparse point; std's `is_symlink`
/// covers both. Cloud placeholders (OneDrive, iCloud) are reparse points too but are not links.
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// A folder at `path` itself: a link there is not the folder, which may have moved and left it
/// behind, and may lead anywhere.
pub fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether the file at `path` may be written, found by opening it to write and writing nothing.
/// One that is not there has nothing to refuse.
pub fn can_write(path: &Path) -> io::Result<()> {
    match fs::OpenOptions::new().write(true).open(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Every entry of `dir` that is not a plain file: a folder, a link whatever it leads to, or
/// anything else. A caller that needs a file in each folder misses none this way.
pub fn entries_but_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Refuses a relative path that leaves `root` or passes through a link on the way, so a vault
/// another app can write cannot redirect a read or a write elsewhere. `root` itself is not checked:
/// a caller that must not start from a link checks it first. A `rel` that starts with `.` is
/// refused as if it left `root`.
pub fn checked(root: &Path, rel: &Path) -> io::Result<PathBuf> {
    let mut at = root.to_path_buf();
    for c in rel.components() {
        match c {
            Component::Normal(part) => {
                at.push(part);
                if is_link(&at) {
                    return Err(io::Error::new(
                        ErrorKind::InvalidInput,
                        format!("{} is a link", at.display()),
                    ));
                }
            }
            _ => {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    format!("{} leaves its root", rel.display()),
                ));
            }
        }
    }
    Ok(at)
}

/// Whether the file at `rel` is itself a link, asked only once no folder on the way is one, so a
/// linked folder is an error here as it is in `read_in`, and nothing is looked at through it.
pub fn is_link_in(root: &Path, rel: &Path) -> io::Result<bool> {
    let (Some(parent), Some(name)) = (rel.parent(), rel.file_name()) else {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} names no file under its root", rel.display()),
        ));
    };
    Ok(is_link(&checked(root, parent)?.join(name)))
}

/// The folder `path` goes in, made a level at a time below `root`. `root` itself is never made: a
/// notes folder moved away a moment ago must stay away, not come back empty.
fn parent_dirs<'a>(root: &Path, path: &'a Path) -> io::Result<&'a Path> {
    let outside = || io::Error::new(ErrorKind::InvalidInput, "no folder under its root");
    let parent = path.parent().ok_or_else(outside)?;
    let mut at = root.to_path_buf();
    for part in parent
        .strip_prefix(root)
        .map_err(|_| outside())?
        .components()
    {
        at.push(part);
        match fs::create_dir(&at) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    Ok(parent)
}

/// Stamps the file at `rel` as last changed at `at`.
pub fn set_modified(root: &Path, rel: &Path, at: SystemTime) -> io::Result<()> {
    let path = checked(root, rel)?;
    // Unix takes a time through a handle opened to read, so a read-only file keeps its time too.
    let mut open = fs::File::options();
    if cfg!(unix) {
        open.read(true);
    } else {
        open.write(true);
    }
    open.open(path)?.set_modified(at)
}

/// The bytes of the file at `rel`, or `None` when there is none, read only when no part of the
/// path, the file included, is a link: a vault another app can write cannot point a read outside
/// it.
pub fn read_in(root: &Path, rel: &Path) -> io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let path = checked(root, rel)?;
    let mut open = fs::File::options();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A link put there after the check is refused by the open itself.
        open.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let mut file = match open.open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// `write_atomic`, but only when `unchanged` accepts the file as it is (`None` when there is
/// none), both before anything is made and once the new bytes are on disk, so brain never writes
/// over a save made since it read the file. The check and the rename are two steps; the window
/// between them is what a file system allows without a lock.
pub fn replace_unchanged(
    root: &Path,
    rel: &Path,
    unchanged: impl Fn(Option<&[u8]>) -> bool,
    bytes: &[u8],
    privacy: Privacy,
) -> io::Result<()> {
    write_checked(root, rel, bytes, privacy, true, |path| {
        let now = match fs::read(path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if unchanged(now.as_deref()) {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "{} changed since it was read; nothing written",
            rel.display()
        )))
    })
}

/// One file of a `replace_unchanged_batch`: what `replace_unchanged` takes for a single file.
pub struct BatchWrite<'a> {
    pub rel: &'a Path,
    pub unchanged: &'a dyn Fn(Option<&[u8]>) -> bool,
    pub bytes: &'a [u8],
}

/// `replace_unchanged` over many files, with one result each: a file whose check refuses is left
/// as it was, and the others are written. Every file reported written is durable under its name
/// when this returns, without one flush for each.
pub fn replace_unchanged_batch(
    root: &Path,
    writes: &[BatchWrite<'_>],
    privacy: Privacy,
) -> Vec<io::Result<()>> {
    let _ = (root, writes, privacy);
    todo!("Task 8")
}

/// Removes `rel` only when `unchanged` accepts the bytes it holds, after checking that no part of
/// the path above it is a link.
pub fn remove_unchanged(
    root: &Path,
    rel: &Path,
    unchanged: &dyn Fn(&[u8]) -> bool,
) -> io::Result<()> {
    let _ = (root, rel, unchanged);
    todo!("Task 14")
}

#[cfg(any(test, feature = "count-syncs"))]
thread_local! {
    static SYNCS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How many writes on this thread flushed their bytes to disk. A test of another crate reads it
/// before and after a call to see whether that call wrote durably.
#[cfg(any(test, feature = "count-syncs"))]
#[doc(hidden)]
pub fn syncs_on_this_thread() -> u32 {
    SYNCS.with(std::cell::Cell::get)
}

pub fn write_atomic(root: &Path, rel: &Path, bytes: &[u8], privacy: Privacy) -> io::Result<()> {
    write_checked(root, rel, bytes, privacy, true, |_| Ok(()))
}

/// Flushes the folder `dir` itself, so a file renamed into it is still there after a power cut.
/// Windows gives no such call on a folder, so there it does nothing.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        #[cfg(any(test, feature = "count-syncs"))]
        SYNCS.with(|s| s.set(s.get() + 1));
        fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// `write_atomic` without the flush to disk: the rename still lands whole or not at all, the file
/// is as private and links are refused the same, but a crash may leave the file empty. For soft
/// liveness stamps such as a reader's `.read`, where `asks::Readers::load` skips an empty stamp
/// and the next read writes it again; saved reads, notes and ledgers keep using `write_atomic`.
pub fn write_atomic_unsynced(
    root: &Path,
    rel: &Path,
    bytes: &[u8],
    privacy: Privacy,
) -> io::Result<()> {
    write_checked(root, rel, bytes, privacy, false, |_| Ok(()))
}

/// Writes `bytes` to a temporary file, flushes it, and renames it to `rel`. `check` is asked
/// before any folder is made and again before each try at the rename. `sync` flushes the bytes
/// to disk before the rename.
fn write_checked(
    root: &Path,
    rel: &Path,
    bytes: &[u8],
    privacy: Privacy,
    sync: bool,
    check: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let path = checked(root, rel)?;
    let existing = match privacy {
        Privacy::Normal => fs::metadata(&path).ok().map(|m| m.permissions()),
        Privacy::Private => None,
    };
    check(&path)?;
    let parent = parent_dirs(root, &path)?;
    let tmp = temp_in(parent, privacy, |file| {
        file.write_all(bytes)?;
        // Set on the open file, after the write: the create mode is masked by the umask, this is
        // not.
        if let Some(p) = &existing {
            file.set_permissions(p.clone())?;
        }
        if sync {
            #[cfg(any(test, feature = "count-syncs"))]
            SYNCS.with(|s| s.set(s.get() + 1));
            file.sync_all()?;
        }
        Ok(())
    })?;
    let (file, from) = tmp.keep().map_err(|e| e.error)?;
    drop(file);
    rename_when_free(&from, &path, || check(&path)).inspect_err(|_| {
        let _ = fs::remove_file(&from);
    })
}

/// Writes a new file at `rel`, whole or not at all, and never over one that exists: a file that
/// appeared at `rel` first is `AlreadyExists`, so two writers choosing one name both keep their
/// bytes once the second picks another.
pub fn create_new(root: &Path, rel: &Path, bytes: &[u8], privacy: Privacy) -> io::Result<()> {
    let path = checked(root, rel)?;
    let tmp = temp_in(parent_dirs(root, &path)?, privacy, |file| {
        file.write_all(bytes)?;
        file.sync_all()
    })?;
    persist_new(tmp, &path)
}

/// Renames `tmp` to `path` unless a file is there (`AlreadyExists`). Windows can deny this rename
/// for a moment with "access denied" or a sharing violation for no cause brain can see (sixteen
/// `brain add` processes with one title met it on CI, 10 Dec 2026), so it is tried again for up to
/// five seconds.
fn persist_new(mut tmp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        let e = match injected() {
            Err(e) => e,
            Ok(()) => match tmp.persist_noclobber(path) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    tmp = e.file;
                    e.error
                }
            },
        };
        if !wait_if_denied(&e, &mut tries) {
            return Err(e);
        }
    }
}

/// How the name of every temporary file starts.
const TEMP: &str = ".brain-";

/// A temporary file beside its target, created with the mode `privacy` asks for and filled by
/// `fill`. Windows can deny creating or writing it for a moment for no cause brain can see (a
/// capture on CI, PR 406, 21 Dec 2026), so a denial drops the file and both are tried again, as a
/// rename is. The file is opened and filled as a plain `File`, not by `tempfile`, whose errors
/// keep no OS code for `denied` to read.
fn temp_in(
    parent: &Path,
    privacy: Privacy,
    fill: impl Fn(&mut fs::File) -> io::Result<()>,
) -> io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(TEMP);
    let options = new_file(privacy);
    let mut tries = 0;
    loop {
        let made = builder
            .make_in(parent, |path| {
                injected_at_create().and_then(|()| options.open(path))
            })
            .and_then(|mut tmp| fill(tmp.as_file_mut()).map(|()| tmp));
        match made {
            Err(e) if wait_if_denied(&e, &mut tries) => {}
            r => return r,
        }
    }
}

/// How a temporary file is opened: a new one, never one that is there, with the mode `privacy`
/// asks for. Windows files inherit the ACL of their folder; see `Privacy::Private`.
fn new_file(privacy: Privacy) -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // open(2) masks the mode with the umask, so Normal ends up as a plain file would.
        options.mode(match privacy {
            Privacy::Private => 0o600,
            Privacy::Normal => 0o666,
        });
    }
    #[cfg(not(unix))]
    let _ = privacy;
    options
}

/// Opens the file at `path`, which must be there, to write at its end only.
pub fn append_to(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new().append(true).open(path)
}

/// Writes at the end of `file`, which `append_to(path)` opened, all or nothing: what a failed
/// write left is cut off again. The cut goes through a handle of its own, since Windows gives a
/// handle opened to append no right to shorten its file.
pub fn append_whole(
    file: &mut fs::File,
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let len = file.metadata()?.len();
    let Err(failed) = write(file) else {
        return Ok(());
    };
    fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .set_len(len)?;
    Err(failed)
}

/// Makes `rel` an owner-only file: created empty when absent, never replacing one that exists (so
/// processes creating it at once all end up with the same file), and an existing one's mode
/// tightened to `0600` on Unix.
pub fn ensure_private_file(root: &Path, rel: &Path) -> io::Result<()> {
    let path = checked(root, rel)?;
    let parent = parent_dirs(root, &path)?;
    match persist_new(temp_in(parent, Privacy::Private, |_| Ok(()))?, &path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        }
        r => r,
    }
}

/// Makes the file at `path` owner-only, as `ensure_private_file` does one that is there, but never
/// makes it: `false` when there is none. A link, at the file or at its folder, and anything that
/// is not a file are refused. The check and the change are two steps, so a link planted between
/// them has its target changed; brain's own folders are not shared with other users, so that race
/// is accepted.
pub fn tighten_private_file(path: &Path) -> io::Result<bool> {
    for at in [path, path.parent().unwrap_or(path)] {
        if is_link(at) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("{} is a link", at.display()),
            ));
        }
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() => {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("{} is not a file", path.display()),
            ));
        }
        Ok(_) => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            r => r?,
        }
    }
    Ok(true)
}

/// Creates `path` and any missing parents owner-only (`0700` on Unix) from the start, and makes an
/// existing `path` owner-only. Refuses a `path` that is a link. The check and the create are two
/// steps, so a process racing to plant a link between them wins; brain's own folders are not
/// shared with other users, so that race is accepted.
pub fn create_dir_private(path: &Path) -> io::Result<()> {
    if is_link(path) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is a link", path.display()),
        ));
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700).create(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    builder.create(path)?;
    Ok(())
}

pub fn rename_within(root: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let src = checked(root, from)?;
    let dst = checked(root, to)?;
    fs::symlink_metadata(&src)?;
    if fs::symlink_metadata(&dst).is_ok() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("{} exists", dst.display()),
        ));
    }
    parent_dirs(root, &dst)?;
    fs::rename(src, dst)
}

#[cfg(debug_assertions)]
thread_local! {
    static GATES: std::cell::RefCell<Vec<(String, PathBuf)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A gate set for one thread, until it is dropped. Not `Send`: it truncates its own thread's list.
#[cfg(debug_assertions)]
#[must_use]
pub struct ThreadGate(usize, std::marker::PhantomData<*const ()>);

#[cfg(debug_assertions)]
impl Drop for ThreadGate {
    fn drop(&mut self) {
        GATES.with(|g| g.borrow_mut().truncate(self.0));
    }
}

#[cfg(debug_assertions)]
/// Gates `var` for the calling thread only, to the file `gate`, so tests that share a process
/// each hold their own run at a gate, where the environment would be every test's.
pub fn gate_this_thread(var: &str, gate: &Path) -> ThreadGate {
    GATES.with(|g| {
        let mut g = g.borrow_mut();
        g.push((var.to_string(), gate.to_path_buf()));
        ThreadGate(g.len() - 1, std::marker::PhantomData)
    })
}

/// A test that acts while a run is part-way makes the file `var` names: the run renames it to
/// `<name>.waiting` to say it is there, and waits until that is gone. A gate set for the thread
/// by `gate_this_thread` is the one a run on that thread meets; otherwise it is the environment's.
#[cfg(debug_assertions)]
pub fn wait_at_gate(var: &str) {
    let here = GATES.with(|g| {
        g.borrow()
            .iter()
            .rev()
            .find(|(v, _)| v == var)
            .map(|(_, gate)| gate.clone())
    });
    let Some(gate) = here.or_else(|| std::env::var_os(var).map(PathBuf::from)) else {
        return;
    };
    let waiting = gate.with_extension("waiting");
    let (Some(folder), Some(from), Some(to)) =
        (gate.parent(), gate.file_name(), waiting.file_name())
    else {
        return;
    };
    if rename_within(folder, Path::new(from), Path::new(to)).is_ok() {
        while waiting.exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// A release build has no gates: the test seam compiles, and holds nothing.
#[cfg(not(debug_assertions))]
#[must_use]
pub struct ThreadGate(std::marker::PhantomData<*const ()>);

#[cfg(not(debug_assertions))]
impl Drop for ThreadGate {
    fn drop(&mut self) {}
}

#[cfg(not(debug_assertions))]
pub fn gate_this_thread(_var: &str, _gate: &Path) -> ThreadGate {
    ThreadGate(std::marker::PhantomData)
}

#[cfg(not(debug_assertions))]
pub fn wait_at_gate(_var: &str) {}

/// Puts `from` in place of `to`, replacing a file there: a reader sees the old file or the new
/// one, never a mix. A link at `to` is replaced, never followed. On Windows a file another
/// process holds open cannot be replaced, so the rename is tried again for up to five seconds.
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    rename_when_free(from, to, || Ok(()))
}

/// `replace_file`, asking `check` before every try: the file may be saved while brain waits.
fn rename_when_free(from: &Path, to: &Path, check: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut tries = 0;
    loop {
        check()?;
        match injected().and_then(|()| fs::rename(from, to)) {
            Err(e) if wait_if_denied(&e, &mut tries) => {}
            r => return r,
        }
    }
}

/// Whether `e` refuses permission in a way that waiting does not change. Windows also refuses a file
/// that another process is still letting go of, so there it may pass.
pub fn denied_for_good(e: &io::Error) -> bool {
    !cfg!(windows) && e.kind() == ErrorKind::PermissionDenied
}

/// Whether a Windows denial is worth another try, waiting 100 ms before it, fifty at most.
fn wait_if_denied(e: &io::Error, tries: &mut u32) -> bool {
    if !denied(e) || *tries >= 50 {
        return false;
    }
    *tries += 1;
    // The unit tests count the tries; nothing they stand in for passes with time.
    if !cfg!(test) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    true
}

/// Whether Windows refused a file step for now: "access denied" (os error 5), or a sharing
/// violation (os error 32), which std gives no kind of its own, so it is known by the OS code.
/// A unit test stands in for Windows.
fn denied(e: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    (cfg!(windows) || cfg!(test))
        && (e.kind() == ErrorKind::PermissionDenied || e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// What the OS says before a rename is tried: nothing in a build; in a unit test, the denials the
/// test asked for, one per rename.
fn injected() -> io::Result<()> {
    #[cfg(test)]
    if tests::DENIALS.with(|d| d.replace(d.get().saturating_sub(1))) > 0 {
        return Err(tests::denial());
    }
    Ok(())
}

/// What the OS says before a temporary file is created: nothing in a build; in a unit test, the
/// denials the test asked for, one per creation.
fn injected_at_create() -> io::Result<()> {
    #[cfg(test)]
    if tests::CREATE_DENIALS.with(|d| d.replace(d.get().saturating_sub(1))) > 0 {
        return Err(tests::denial());
    }
    Ok(())
}

/// Opens `path` without following a link at its end and without waiting for a pipe's writer.
#[cfg(unix)]
pub(crate) fn open_itself(path: &Path) -> io::Result<fs::File> {
    use rustix::fs::OFlags;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
}

/// Opens a reparse point as itself, so that it can be refused.
#[cfg(windows)]
pub(crate) fn open_itself(path: &Path) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Removes the file at `path`; one already gone is no error, so processes clearing the same
/// leftover at once all succeed.
pub fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Removes what a killed write left in `dir` and the folders in it. A write still running has
/// such a file too, so only for a folder the caller alone writes to. An empty one stays: whoever
/// tries for a lock makes one before holding it. Links are not followed, and what can't be
/// removed waits for the next call.
pub fn remove_leftovers(dir: &Path) {
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            remove_leftovers(&entry.path());
        } else if kind.is_file()
            && entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(TEMP.as_bytes())
            && entry.metadata().is_ok_and(|m| m.len() > 0)
        {
            let _ = remove(&entry.path());
        }
    }
}

/// Removes the folder at `path` only if it is empty; a folder that still holds anything, or is
/// not there, is left as it is.
pub fn remove_empty_dir(path: &Path) -> io::Result<()> {
    match fs::remove_dir(path) {
        Err(e) if e.kind() == ErrorKind::NotFound || e.kind() == ErrorKind::DirectoryNotEmpty => {
            Ok(())
        }
        r => r,
    }
}

/// Removes whatever is at `path`, a folder with all in it, and following no link.
pub fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        _ => remove(path),
    }
}

/// Moves `rel` under `archive_dir`, keeping its relative path and adding `-1`, `-2` on a clash.
/// Returns the new path relative to `root`.
pub fn archive(root: &Path, rel: &Path, archive_dir: &Path) -> io::Result<PathBuf> {
    let target = archive_name(root, rel, archive_dir, |_| false);
    rename_within(root, rel, &target)?;
    Ok(target)
}

/// Where `archive` would put `rel`, passing over a name `taken` says is already promised. For a
/// caller that must record the path before it moves the file there with `rename_within`.
pub fn archive_name(
    root: &Path,
    rel: &Path,
    archive_dir: &Path,
    taken: impl Fn(&Path) -> bool,
) -> PathBuf {
    let base = archive_dir.join(rel);
    let stem = base
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = base
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut target = base.clone();
    let mut n = 0;
    while fs::symlink_metadata(root.join(&target)).is_ok() || taken(&target) {
        n += 1;
        target = base.with_file_name(format!("{stem}-{n}{ext}"));
    }
    target
}

/// An exclusive lock on an owner-only file, held until it is dropped or its process dies (`flock`
/// on Unix, `LockFileEx` on Windows). One process writes the index; others only probe.
pub struct Lock {
    _file: fs::File,
}

impl Lock {
    /// Waits for the lock.
    pub fn acquire(path: &Path) -> io::Result<Lock> {
        let file = lock_file(path)?;
        file.lock()?;
        Ok(Lock { _file: file })
    }

    /// Takes the lock, or `None` while a writer holds it. A reader's probe holds the lock shared
    /// for an instant, so a refusal while a shared lock can still be taken is a probe, not a
    /// writer, and the lock is tried again.
    pub fn try_acquire(path: &Path) -> io::Result<Option<Lock>> {
        let file = lock_file(path)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(Lock { _file: file })),
                Err(fs::TryLockError::Error(e)) => return Err(e),
                Err(fs::TryLockError::WouldBlock) => {
                    let probe = fs::File::open(path)?;
                    if probe.try_lock_shared().is_err() || std::time::Instant::now() > deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
    }

    /// Whether a writer holds the lock, by a shared probe that never blocks one.
    pub fn is_held(path: &Path) -> bool {
        match fs::File::open(path) {
            Ok(file) => matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock)),
            Err(_) => false,
        }
    }
}

fn lock_file(path: &Path) -> io::Result<fs::File> {
    let (dir, name) = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => (dir, name),
        _ => return Err(io::Error::new(ErrorKind::InvalidInput, "not a file path")),
    };
    fs::create_dir_all(dir)?;
    ensure_private_file(dir, Path::new(name))?;
    fs::OpenOptions::new().read(true).write(true).open(path)
}

/// Who a file is apart from its name and bytes: its volume, its id on that volume and its birth
/// time. A rename within the volume keeps all three; a copy, or an editor that saves by replacing
/// the file, makes a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    pub volume: u64,
    pub file: u128,
    pub birth_ns: i128,
}

/// File systems whose ids do not survive a rename: FAT, FAT32 and exFAT take them from the
/// directory entry, and a network share's server may not keep them.
const NO_STABLE_IDS: &[&str] = &[
    "msdos", "exfat", "fat", "fat32", "smbfs", "cifs", "nfs", "webdav",
];

/// Whether a file system's ids follow a file through a rename, by its name, in any case.
pub fn stable_ids(file_system: &str) -> bool {
    !NO_STABLE_IDS
        .iter()
        .any(|n| n.eq_ignore_ascii_case(file_system))
}

/// The identity of the file at `path`, never following a link there. `None` when the platform
/// cannot give one that lasts: no birth time, no volume id, or a file system without stable ids.
pub fn file_id(path: &Path) -> io::Result<Option<FileId>> {
    let meta = fs::symlink_metadata(path)?;
    let Some(birth_ns) = birth_ns(&meta) else {
        return Ok(None);
    };
    let (volume, file, file_system) = volume_and_file(path, &meta)?;
    Ok((volume != 0 && stable_ids(&file_system)).then_some(FileId {
        volume,
        file,
        birth_ns,
    }))
}

/// Who a file is and when it last changed, read through any link to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub id: Option<FileId>,
    pub modified: Option<SystemTime>,
    pub len: u64,
}

/// The stamp of the file `path` leads to: a write in place, a file renamed over it, or a link
/// pointed elsewhere each change it. An error when the file or a link's target is missing.
pub fn file_stamp(path: &Path) -> io::Result<FileStamp> {
    let meta = fs::metadata(path)?;
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(FileStamp {
        id: file_id(&target).ok().flatten(),
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

/// A folder's identity, which follows it through a rename on its volume. Its text is only ever
/// compared with another of this machine's, or read back to find the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirId {
    Mac {
        fsid: [i32; 2],
        inode: u64,
        birth_ns: i128,
    },
    /// With no birth time, as `FileId` there.
    Windows { volume: u64, file: u128 },
    Linux {
        volume: u64,
        inode: u64,
        birth_ns: i128,
    },
}

/// `m:`, `w:` or `l:`, then the ids as the hex of their bits and the birth time in decimal.
impl fmt::Display for DirId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            DirId::Mac {
                fsid: [a, b],
                inode,
                birth_ns,
            } => write!(f, "m:{a:x}:{b:x}:{inode:x}:{birth_ns}"),
            DirId::Windows { volume, file } => write!(f, "w:{volume:x}:{file:x}:0"),
            DirId::Linux {
                volume,
                inode,
                birth_ns,
            } => write!(f, "l:{volume:x}:{inode:x}:{birth_ns}"),
        }
    }
}

impl std::str::FromStr for DirId {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<DirId> {
        let hex = |s: &str| u64::from_str_radix(s, 16);
        let word = |s: &str| u32::from_str_radix(s, 16).map(|w| w as i32);
        Ok(match text.split(':').collect::<Vec<_>>()[..] {
            ["m", a, b, inode, birth] => DirId::Mac {
                fsid: [word(a)?, word(b)?],
                inode: hex(inode)?,
                birth_ns: birth.parse()?,
            },
            ["w", volume, file, "0"] => DirId::Windows {
                volume: hex(volume)?,
                file: u128::from_str_radix(file, 16)?,
            },
            ["l", volume, inode, birth] => DirId::Linux {
                volume: hex(volume)?,
                inode: hex(inode)?,
                birth_ns: birth.parse()?,
            },
            _ => anyhow::bail!("{text:?} is no folder identity"),
        })
    }
}

impl DirId {
    /// Where the folder is now, when the system can find it again: macOS, on the volume it was
    /// on. `None` off macOS, and for a folder that is deleted or left its volume. What is found
    /// has to be this very folder: an inode taken over by another has another birth time.
    pub fn resolve(&self) -> Option<PathBuf> {
        let found = find(self)?;
        (dir_id(&found).ok().flatten() == Some(*self)).then_some(found)
    }
}

#[cfg(target_os = "macos")]
fn find(id: &DirId) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    unsafe extern "C" {
        fn fsgetpath(buf: *mut u8, len: usize, fsid: *const [i32; 2], obj_id: u64) -> isize;
    }
    let DirId::Mac { fsid, inode, .. } = *id else {
        return None;
    };
    let mut buf = vec![0u8; 1024];
    // SAFETY: the buffer is as long as it is said to be, `fsid` has the two words of `fsid_t`,
    // and the call writes only into the buffer.
    let wrote = unsafe { fsgetpath(buf.as_mut_ptr(), buf.len(), &fsid, inode) };
    if wrote <= 0 {
        return None;
    }
    buf.truncate(buf.iter().position(|b| *b == 0)?);
    Some(OsString::from_vec(buf).into())
}

#[cfg(not(target_os = "macos"))]
fn find(_: &DirId) -> Option<PathBuf> {
    None
}

/// The identity of the folder at `path`, never following a link there. `None` when it is no
/// folder or the platform cannot give one that lasts, as for `file_id`.
pub fn dir_id(path: &Path) -> io::Result<Option<DirId>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Ok(None);
    }
    own_id(path, &meta)
}

#[cfg(target_os = "macos")]
fn own_id(path: &Path, meta: &fs::Metadata) -> io::Result<Option<DirId>> {
    use std::os::unix::fs::MetadataExt;
    let stat = rustix::fs::statfs(path)?;
    // SAFETY: `fsid_t` is two `i32` words and nothing else; `libc` keeps its field private.
    let fsid: [i32; 2] = unsafe { std::mem::transmute(stat.f_fsid) };
    Ok(birth_ns(meta)
        .filter(|_| stable_ids(&file_system_name(&stat)))
        .map(|birth_ns| DirId::Mac {
            fsid,
            inode: meta.ino(),
            birth_ns,
        }))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn own_id(path: &Path, meta: &fs::Metadata) -> io::Result<Option<DirId>> {
    use std::os::unix::fs::MetadataExt;
    let volume = rustix::fs::statvfs(path)?.f_fsid;
    let file_system = file_system_name(&rustix::fs::statfs(path)?);
    Ok(birth_ns(meta)
        .filter(|_| volume != 0 && stable_ids(&file_system))
        .map(|birth_ns| DirId::Linux {
            volume,
            inode: meta.ino(),
            birth_ns,
        }))
}

#[cfg(windows)]
fn own_id(path: &Path, meta: &fs::Metadata) -> io::Result<Option<DirId>> {
    let (volume, file, file_system) = volume_and_file(path, meta)?;
    Ok((volume != 0 && stable_ids(&file_system)).then_some(DirId::Windows { volume, file }))
}

/// The birth time tells a reused inode from the file that had it.
#[cfg(unix)]
fn birth_ns(meta: &fs::Metadata) -> Option<i128> {
    Some(
        match meta.created().ok()?.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(after) => after.as_nanos() as i128,
            Err(before) => -(before.duration().as_nanos() as i128),
        },
    )
}

/// Always 0 on Windows: NTFS gives a file renamed to a name freed in the last 15 seconds that name's
/// old creation time (tunneling), so a swap would trade it, and a file id there already changes
/// when its slot is reused (NTFS keeps a sequence number in it, ReFS never reuses one).
#[cfg(windows)]
fn birth_ns(_: &fs::Metadata) -> Option<i128> {
    Some(0)
}

/// The volume id, the file's id on it, and the file system's name. The volume calls follow
/// links, so they ask about the parent folder, which the walk has checked is no link.
#[cfg(unix)]
fn volume_and_file(path: &Path, meta: &fs::Metadata) -> io::Result<(u64, u128, String)> {
    use std::os::unix::fs::MetadataExt;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let volume = rustix::fs::statvfs(parent)?.f_fsid;
    let file_system = file_system_name(&rustix::fs::statfs(parent)?);
    Ok((volume, u128::from(meta.ino()), file_system))
}

#[cfg(target_os = "macos")]
fn file_system_name(stat: &rustix::fs::StatFs) -> String {
    let name: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&name).into_owned()
}

/// Linux gives a magic number, not a name: the ones without stable ids are named, the rest are
/// all one name `stable_ids` accepts.
#[cfg(all(unix, not(target_os = "macos")))]
fn file_system_name(stat: &rustix::fs::StatFs) -> String {
    match stat.f_type as u32 {
        0x4d44 => "msdos",
        0x2011_bab0 => "exfat",
        0x517b => "smbfs",
        0xff53_4d42 | 0xfe53_4d42 => "cifs",
        0x6969 => "nfs",
        _ => "linux",
    }
    .into()
}

#[cfg(windows)]
fn volume_and_file(path: &Path, _: &fs::Metadata) -> io::Result<(u64, u128, String)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_128, FILE_ID_INFO,
        FileIdInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
    };
    // Attributes only, and a link read as itself.
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let handle = file.as_raw_handle();
    let mut info = FILE_ID_INFO {
        VolumeSerialNumber: 0,
        FileId: FILE_ID_128 {
            Identifier: [0; 16],
        },
    };
    // SAFETY: `handle` is open for the life of `file`, and `info` is a FILE_ID_INFO of the size
    // given, as FileIdInfo requires.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = [0u16; 64];
    // SAFETY: `name` holds the number of UTF-16 units given; every other out pointer is null,
    // which the call allows.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            handle,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    Ok((
        info.VolumeSerialNumber,
        u128::from_le_bytes(info.FileId.Identifier),
        String::from_utf16_lossy(&name[..len]),
    ))
}

/// Makes `path`, a file or a folder, this user's alone: `0600` or `0700` on Unix; on Windows an
/// access list of one rule, full control for this user, inheriting nothing, which a folder hands
/// to what is made in it. A link is refused.
pub fn lock_to_user(path: &Path) -> io::Result<()> {
    if is_link(path) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is a link", path.display()),
        ));
    }
    let folder = fs::symlink_metadata(path)?.is_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if folder { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        acl::lock(path, folder)
    }
}

/// Makes the folder `path` and its parents, and makes `path` this user's alone (`lock_to_user`).
pub fn create_dir_user_only(path: &Path) -> io::Result<()> {
    create_dir_private(path)?;
    lock_to_user(path)
}

/// Writes `bytes` to `name` in `dir` whole, in a file that is this user's alone from before the
/// first byte: `dir` is locked first, so the new file takes its one rule, and the file is locked
/// again in its own name once in place. A failure before the new file is in place leaves any file
/// that was there as it was; if only the last lock fails, the new file is in place, still this
/// user's alone through its folder, and the error comes back.
pub fn write_user_only(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    create_dir_user_only(dir)?;
    write_atomic(dir, Path::new(name), bytes, Privacy::Private)?;
    lock_to_user(&dir.join(name))
}

/// The SID of the user this process runs as, in its `S-1-5-...` form.
#[cfg(windows)]
pub(crate) fn current_user_sid() -> io::Result<String> {
    acl::current_user_sid()
}

#[cfg(windows)]
mod acl {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
        PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    pub fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = null_mut();
        // SAFETY: the pseudo handle of this process, and a valid out pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid = (|| {
            let mut size = 0u32;
            // SAFETY: asks only for the size the next call needs.
            unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size) };
            // u64 words, so the buffer is aligned for TOKEN_USER.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: `buf` holds `size` bytes.
            if unsafe {
                GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size)
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the call filled `buf` with a TOKEN_USER.
            let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
            let mut text = null_mut();
            // SAFETY: the SID inside `buf`, which is alive for the call.
            if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a NUL-terminated string the call allocated, freed once read.
            let s = unsafe {
                let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
                LocalFree(text.cast());
                s
            };
            Ok(s)
        })();
        // SAFETY: the token opened above.
        unsafe { CloseHandle(token) };
        sid
    }

    pub fn lock(path: &Path, folder: bool) -> io::Result<()> {
        let inherit = if folder { "OICI" } else { "" };
        let sddl: Vec<u16> = format!("D:P(A;{inherit};FA;;;{})", current_user_sid()?)
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = null_mut();
        // SAFETY: `sddl` is NUL-terminated and `descriptor` is a valid out pointer.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let (mut present, mut defaulted) = (0, 0);
            let mut dacl: *mut ACL = null_mut();
            // SAFETY: the descriptor made above, and valid out pointers.
            if unsafe {
                GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted)
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let name = wide(path.as_os_str());
            // SAFETY: a NUL-terminated path and the access list inside the descriptor.
            let err = unsafe {
                SetNamedSecurityInfoW(
                    name.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null_mut(),
                )
            };
            if err != 0 {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            Ok(())
        })();
        // SAFETY: the descriptor `ConvertStringSecurityDescriptorToSecurityDescriptorW` made.
        unsafe { LocalFree(descriptor) };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_a_killed_writes_words_are_cleared() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("own");
        let deep = dir.join("media").join(".brain-folder");
        fs::create_dir_all(&deep).unwrap();
        let goes = [dir.join(".brain-a"), deep.join(".brain-b")];
        let stays = [dir.join("spool"), dir.join("media").join("a.ogg")];
        for file in goes.iter().chain(&stays) {
            fs::write(file, "words").unwrap();
        }
        let being_made = dir.join(".brain-empty");
        fs::write(&being_made, "").unwrap();
        #[cfg(unix)]
        let outside = {
            let other = root.path().join("other");
            fs::create_dir(&other).unwrap();
            fs::write(other.join(".brain-c"), "words").unwrap();
            std::os::unix::fs::symlink(&other, dir.join("linked")).unwrap();
            std::os::unix::fs::symlink(&other, root.path().join("a-link")).unwrap();
            std::os::unix::fs::symlink(other.join(".brain-c"), dir.join(".brain-link")).unwrap();
            remove_leftovers(&root.path().join("a-link"));
            other.join(".brain-c")
        };

        remove_leftovers(&dir);

        assert!(goes.iter().all(|f| !f.exists()));
        assert!(stays.iter().all(|f| f.exists()));
        assert!(being_made.exists(), "a lock is being tried for");
        assert!(deep.exists());
        #[cfg(unix)]
        assert!(outside.exists(), "a link is not followed");
        #[cfg(unix)]
        assert!(
            dir.join(".brain-link").is_symlink(),
            "a link to a file stays"
        );
    }

    #[test]
    fn entries_but_files_keeps_folders_and_every_link() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("folder")).unwrap();
        fs::write(root.path().join("file"), "x").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path().join("gone"), root.path().join("dangling"))
                .unwrap();
            std::os::unix::fs::symlink(root.path().join("file"), root.path().join("to-file"))
                .unwrap();
        }
        let mut found: Vec<String> = super::entries_but_files(root.path())
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        #[cfg(unix)]
        assert_eq!(found, ["dangling", "folder", "to-file"]);
        #[cfg(windows)]
        assert_eq!(found, ["folder"]);
    }

    thread_local! {
        pub(super) static DENIALS: Cell<u32> = const { Cell::new(0) };
        pub(super) static DENIED_AS: Cell<Option<i32>> = const { Cell::new(None) };
        pub(super) static CREATE_DENIALS: Cell<u32> = const { Cell::new(0) };
    }

    /// Everywhere but Windows, where a refusal may pass, and of no other error.
    #[test]
    fn only_a_refusal_off_windows_is_for_good() {
        let denied = ErrorKind::PermissionDenied.into();
        assert_eq!(denied_for_good(&denied), !cfg!(windows));
        assert!(!denied_for_good(&ErrorKind::NotFound.into()));
    }

    /// The denial a test asked for, as the OS gives it: "access denied", or the raw OS error the
    /// test names.
    pub(super) fn denial() -> io::Error {
        match DENIED_AS.with(Cell::get) {
            Some(code) => io::Error::from_raw_os_error(code),
            None => io::Error::from(ErrorKind::PermissionDenied),
        }
    }

    const SHARING_VIOLATION: i32 = 32;

    /// Every write that goes through a temporary file beside its target.
    const WRITES: [fn(&Path, &Path) -> io::Result<()>; 4] = [
        |root, rel| create_new(root, rel, b"new", Privacy::Normal),
        ensure_private_file,
        |root, rel| write_atomic(root, rel, b"new", Privacy::Normal),
        |root, rel| write_atomic_unsynced(root, rel, b"new", Privacy::Normal),
    ];

    /// Windows can deny creating or writing the temporary file for a moment, as it denied a
    /// capture's on CI (PR 406, "Access is denied. (os error 5) at path ...\\.brain-6tVqLx"). The
    /// denial, as access denied or as a sharing violation, is waited out for every write, and the
    /// file lands.
    #[test]
    fn a_temp_file_denied_for_a_moment_is_tried_again() {
        let root = tempfile::tempdir().unwrap();
        for denied_as in [None, Some(SHARING_VIOLATION)] {
            for (n, write) in WRITES.into_iter().enumerate() {
                let rel = PathBuf::from(format!("{n}-{denied_as:?}.md"));
                DENIED_AS.with(|d| d.set(denied_as));
                CREATE_DENIALS.with(|d| d.set(3));
                let wrote = write(root.path(), &rel);
                assert!(wrote.is_ok(), "write {n}, {denied_as:?}: {wrote:?}");
                assert_eq!(
                    CREATE_DENIALS.with(Cell::get),
                    0,
                    "write {n} never asked the OS"
                );
                assert!(root.path().join(&rel).is_file());
            }
        }
    }

    /// A temporary file the OS refuses to create keeps its OS code, by which `denied` knows a
    /// sharing violation. One of `tempfile`'s own errors would not.
    #[test]
    fn a_temp_file_not_created_keeps_its_os_code() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("gone");
        let os = fs::File::create_new(gone.join("x")).unwrap_err();
        let err = temp_in(&gone, Privacy::Normal, |_| Ok(())).unwrap_err();
        assert_eq!(err.raw_os_error(), os.raw_os_error(), "{err}");
    }

    #[test]
    fn a_temp_file_is_never_opened_over_one_that_is_there() {
        let root = tempfile::tempdir().unwrap();
        let there = root.path().join("there");
        fs::write(&there, b"first").unwrap();
        let err = new_file(Privacy::Normal).open(&there).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists, "{err}");
    }

    #[test]
    fn a_denied_partial_write_starts_over_in_a_fresh_file() {
        let root = tempfile::tempdir().unwrap();
        let first = Cell::new(true);
        let tmp = temp_in(root.path(), Privacy::Normal, |tmp| {
            if first.replace(false) {
                tmp.write_all(b"partial")?;
                return Err(io::Error::from_raw_os_error(SHARING_VIOLATION));
            }
            tmp.write_all(b"new")
        })
        .unwrap();
        assert_eq!(fs::read(tmp.path()).unwrap(), b"new");
        drop(tmp);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    /// A rename Windows denies for a moment (see `persist_new`), with access denied or a sharing
    /// violation, is waited out and lands, for every write.
    #[test]
    fn a_rename_denied_for_a_moment_is_tried_again() {
        let root = tempfile::tempdir().unwrap();
        for denied_as in [None, Some(SHARING_VIOLATION)] {
            for (n, write) in WRITES.into_iter().enumerate() {
                let rel = PathBuf::from(format!("{n}-{denied_as:?}.md"));
                DENIED_AS.with(|d| d.set(denied_as));
                DENIALS.with(|d| d.set(3));
                let wrote = write(root.path(), &rel);
                assert!(wrote.is_ok(), "write {n}, {denied_as:?}: {wrote:?}");
                assert_eq!(DENIALS.with(Cell::get), 0, "write {n} never asked the OS");
                assert!(root.path().join(&rel).is_file());
            }
        }
    }
    /// A denial that outlasts the tries is the writer's error, and leaves no temp file behind.
    #[test]
    fn a_rename_denied_for_good_fails_and_leaves_nothing() {
        let root = tempfile::tempdir().unwrap();
        std::thread::scope(|s| {
            for (n, write) in WRITES.into_iter().enumerate() {
                let root = root.path();
                s.spawn(move || {
                    DENIALS.with(|d| d.set(u32::MAX));
                    let err = write(root, Path::new(&format!("{n}.md"))).unwrap_err();
                    assert_eq!(err.kind(), ErrorKind::PermissionDenied, "write {n}");
                });
            }
        });
        let left: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// A rename Windows denies for good is the writer's error even with a file at the name: the
    /// denial may be real, and calling the name taken would let `ensure_private_file` pass.
    #[test]
    fn a_rename_denied_for_good_over_a_file_is_still_the_denial() {
        let root = tempfile::tempdir().unwrap();
        let rel = Path::new("0.md");
        fs::write(root.path().join(rel), b"first").unwrap();
        for denied_as in [None, Some(SHARING_VIOLATION)] {
            // `create_new` and `ensure_private_file`, the two that never replace a file.
            for (n, write) in WRITES.into_iter().take(2).enumerate() {
                DENIED_AS.with(|d| d.set(denied_as));
                DENIALS.with(|d| d.set(51));
                let wrote = write(root.path(), rel).map_err(|e| e.kind());
                assert_eq!(wrote, Err(denial().kind()), "write {n}, {denied_as:?}");
                assert_eq!(DENIALS.with(Cell::get), 0, "write {n} gave up early");
            }
        }
        assert_eq!(fs::read(root.path().join(rel)).unwrap(), b"first");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    /// A temporary file Windows denies for good is the writer's error after fifty tries more.
    #[test]
    fn a_temp_file_denied_for_good_fails_and_leaves_nothing() {
        let root = tempfile::tempdir().unwrap();
        for denied_as in [None, Some(SHARING_VIOLATION)] {
            for (n, write) in WRITES.into_iter().enumerate() {
                DENIED_AS.with(|d| d.set(denied_as));
                CREATE_DENIALS.with(|d| d.set(51));
                let wrote = write(root.path(), Path::new("0.md")).map_err(|e| e.kind());
                assert_eq!(wrote, Err(denial().kind()), "write {n}, {denied_as:?}");
                assert_eq!(CREATE_DENIALS.with(Cell::get), 0, "write {n} gave up early");
            }
        }
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    /// The error of a real no-clobber rename comes through `tempfile` with its OS code, which
    /// `denied` needs for a sharing violation.
    #[test]
    fn a_rename_the_os_refuses_keeps_its_os_code() {
        let root = tempfile::tempdir().unwrap();
        let rel = Path::new("0.md");
        fs::write(root.path().join(rel), b"first").unwrap();
        let err = create_new(root.path(), rel, b"second", Privacy::Normal).unwrap_err();
        assert!(err.raw_os_error().is_some(), "{err}");
    }

    #[test]
    fn a_write_that_fails_halfway_is_cut_off_again() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        fs::write(&path, "kept\n").unwrap();
        let mut file = append_to(&path).unwrap();
        let err = append_whole(&mut file, &path, |f| {
            f.write_all(b"ha")?;
            Err(ErrorKind::StorageFull.into())
        })
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::StorageFull, "the write's own error");
        append_whole(&mut file, &path, |f| f.write_all(b"next\n")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept\nnext\n");
    }

    #[test]
    fn write_atomic_unsynced_replaces_atomically_and_refuses_links() {
        let root = tempfile::tempdir().unwrap();
        let rel = Path::new("sub/stamp.read");
        SYNCS.with(|s| s.set(0));
        write_atomic_unsynced(root.path(), rel, b"first\n", Privacy::Private).unwrap();
        assert_eq!(
            SYNCS.with(Cell::get),
            0,
            "unsynced write must not call sync_all"
        );
        assert_eq!(fs::read(root.path().join(rel)).unwrap(), b"first\n");
        write_atomic_unsynced(root.path(), rel, b"second\n", Privacy::Private).unwrap();
        assert_eq!(SYNCS.with(Cell::get), 0);
        assert_eq!(fs::read(root.path().join(rel)).unwrap(), b"second\n");
        // Leaves no temporary file behind.
        let entries: Vec<_> = fs::read_dir(root.path().join("sub")).unwrap().collect();
        assert_eq!(entries.len(), 1);
        // Durable write_atomic still calls sync_all once.
        write_atomic(
            root.path(),
            Path::new("sub/durable.txt"),
            b"ok\n",
            Privacy::Private,
        )
        .unwrap();
        assert_eq!(SYNCS.with(Cell::get), 1);
        #[cfg(unix)]
        {
            let away = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(away.path(), root.path().join("linked")).unwrap();
            let err = write_atomic_unsynced(
                root.path(),
                Path::new("linked/stamp.read"),
                b"bad\n",
                Privacy::Private,
            )
            .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput);
        }
    }
}
