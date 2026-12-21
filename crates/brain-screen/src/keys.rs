//! Stand-in for Task 5a's `keys.rs`, to its interface: where the store's key is kept. Task 5a
//! keeps it in the system's secret store as item `screen`; `brain_platform::secret` is not built
//! into `brain` yet, so here the system's store answers that the key cannot be read.

use std::io;

use brain_platform::dirs::Dirs;
use zeroize::Zeroizing;

/// A place that keeps the store's key, 32 random bytes.
pub trait Keys {
    /// The key, `None` when none was ever kept, or an error when the place cannot be read.
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>>;
}

/// The system's secret store, for the data folder of `dirs`.
pub struct SystemKeys<'a>(pub &'a Dirs);

impl Keys for SystemKeys<'_> {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let _ = self.0;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this brain is built without the system's secret store",
        ))
    }
}
