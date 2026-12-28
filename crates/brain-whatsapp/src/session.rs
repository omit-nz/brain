//! The helper's hold on its data directory, and the end of a WhatsApp session.

use brain_platform::fs::Lock;
use std::io;
use std::path::Path;

/// The lock on `whatsapp.lock`, or `None` when another helper holds it. Held until dropped.
pub fn lock(data_dir: &Path) -> io::Result<Option<Lock>> {
    Lock::try_acquire(&data_dir.join("whatsapp.lock"))
}

/// Deletes the library's session store. The library keeps credentials after a logout, so a
/// helper started on them would never be offered a new link code.
pub fn end_session(data_dir: &Path) -> io::Result<()> {
    for name in ["whatsapp.db", "whatsapp.db-wal", "whatsapp.db-shm"] {
        match std::fs::remove_file(data_dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}
