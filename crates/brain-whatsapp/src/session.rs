//! The helper's hold on its data directory, and the end of a WhatsApp session.

use brain_platform::fs::Lock;
use std::io;
use std::path::Path;
use std::time::Duration;

/// The library's session store and the files SQLite keeps beside it.
const STORE: [&str; 4] = [
    "whatsapp.db",
    "whatsapp.db-wal",
    "whatsapp.db-shm",
    "whatsapp.db-journal",
];

/// Makes `data_dir` and all this process writes from here on owner only, then takes its lock.
/// With the lock, removes what a killed write left there.
pub fn claim(data_dir: &Path) -> io::Result<Option<Lock>> {
    brain_platform::process::private_umask();
    brain_platform::fs::create_dir_private(data_dir)?;
    let held = lock(data_dir)?;
    if held.is_some() {
        brain_platform::fs::remove_leftovers(data_dir)?;
    }
    Ok(held)
}

/// The lock on `whatsapp.lock`, or `None` when another helper holds it. Held until dropped.
pub fn lock(data_dir: &Path) -> io::Result<Option<Lock>> {
    Lock::try_acquire(&data_dir.join(brain_whatsapp_wire::spool::LOCK))
}

/// The path the library opens its store by. A store left open to others is tightened first and a
/// link is refused. A folder whose name isn't UTF-8 is refused: the library takes text, and
/// would open another file than the one `end_session` deletes. On Windows a file the library
/// makes later takes the rights of its folder, so there `data_dir`'s own rights keep others out.
pub fn store_path(data_dir: &Path) -> io::Result<String> {
    let db = data_dir.join(STORE[0]);
    let text = db
        .to_str()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    for name in STORE {
        brain_platform::fs::tighten_private_file(&data_dir.join(name))?;
    }
    Ok(text.to_string())
}

/// Deletes the library's session store. The library keeps credentials after a logout, so a
/// helper started on them would never be offered a new link code.
pub fn end_session(data_dir: &Path) -> io::Result<()> {
    for name in STORE {
        brain_platform::fs::remove(&data_dir.join(name))?;
    }
    Ok(())
}

/// Runs `work` on a runtime of its own, then leaves after at most `leave`: a download runs on a
/// blocking thread with no time limit, and an ended session must still be deleted.
pub fn run_to_end<T>(leave: Duration, work: impl Future<Output = T>) -> io::Result<T> {
    let runtime = tokio::runtime::Runtime::new()?;
    let out = runtime.block_on(work);
    runtime.shutdown_timeout(leave);
    Ok(out)
}
