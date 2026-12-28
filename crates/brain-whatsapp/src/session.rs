//! The helper's hold on its data directory, and the end of a WhatsApp session.

use brain_platform::fs::Lock;
use std::io;
use std::path::Path;

/// Makes `data_dir` and all this process writes from here on owner only, then takes its lock.
pub fn claim(data_dir: &Path) -> io::Result<Option<Lock>> {
    brain_platform::process::private_umask();
    brain_platform::fs::create_dir_private(data_dir)?;
    lock(data_dir)
}

/// The lock on `whatsapp.lock`, or `None` when another helper holds it. Held until dropped.
pub fn lock(data_dir: &Path) -> io::Result<Option<Lock>> {
    Lock::try_acquire(&data_dir.join("whatsapp.lock"))
}

/// Deletes the library's session store. The library keeps credentials after a logout, so a
/// helper started on them would never be offered a new link code.
pub fn end_session(data_dir: &Path) -> io::Result<()> {
    for name in ["whatsapp.db", "whatsapp.db-wal", "whatsapp.db-shm"] {
        brain_platform::fs::remove(&data_dir.join(name))?;
    }
    Ok(())
}
