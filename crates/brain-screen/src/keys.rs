//! Where the store's key is kept. Brain keeps it in the system's secret store, as item `screen`; a
//! test keeps its own.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret;
use zeroize::Zeroizing;

/// The secret store's item that holds the screen store's key.
const ITEM: &str = "screen";

/// A place that keeps the store's key, 32 random bytes.
pub trait Keys {
    /// The key, `None` when none was ever kept, or an error when the place cannot be read.
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>>;
    fn store(&self, key: &[u8]) -> io::Result<()>;
}

/// The system's secret store, for the data folder of `dirs`.
pub struct SystemKeys<'a>(pub &'a Dirs);

impl Keys for SystemKeys<'_> {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        secret::load(self.0, ITEM)
    }

    fn store(&self, key: &[u8]) -> io::Result<()> {
        secret::store(self.0, ITEM, key)
    }
}
