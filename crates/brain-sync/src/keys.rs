//! What a computer holds of a team, kept together in the system's secret store so losing `sync.db`
//! loses no trust anchor, and the access it presents to the relay.

use std::io;

use brain_platform::dirs::Dirs;
use brain_seal::DeviceSeed;
use brain_wire::Id;
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

/// The bytes of a `Keys` before its relay address: five fixed fields and the address's length.
const _ENCODED: usize = 32 + 16 + 32 + 32 + 32 + 4;

/// The item `Keys` is kept as, and the second item the ticket is kept as.
pub const KEYS_ITEM: &str = "keys";
pub const TICKET_ITEM: &str = "ticket";

/// The seed and the anchors of one team on this computer. For a partner, `genesis` is the hash of
/// its folder's first entry. `inviter` is the hash of this computer's own identity on the computer
/// that created the team. No `Debug`: the seed does not print.
pub struct Keys {
    pub seed: DeviceSeed,
    pub org: Id,
    pub genesis: [u8; 32],
    pub inviter: [u8; 32],
    /// A hash of this machine's id; a seed whose hash is another is a copied one.
    pub machine: [u8; 32],
    pub relay: String,
}

/// The key a computer signs its requests with, and the ticket that gets it past the front Worker.
pub struct Access {
    pub key: SigningKey,
    pub ticket: String,
}

/// Where secrets are kept: the system's store, or in a test memory.
pub trait Secrets {
    fn store(&self, name: &str, secret: &[u8]) -> io::Result<()>;
    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>;
    fn forget(&self, name: &str) -> io::Result<()>;
}

/// The system's secret store, through `brain_platform::secret`.
pub struct SystemSecrets<'a>(pub &'a Dirs);

impl Secrets for SystemSecrets<'_> {
    fn store(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        let _ = (name, secret);
        todo!("Task 9")
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let _ = name;
        todo!("Task 9")
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        let _ = name;
        todo!("Task 9")
    }
}

impl Keys {
    /// The one item kept in the secret store: the seed, the organisation, the genesis hash, the
    /// inviter hash and the machine hash, each its raw bytes, then the relay address after a u32
    /// big endian length.
    pub fn encode(&self) -> Zeroizing<Vec<u8>> {
        todo!("Task 9")
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Keys> {
        let _ = bytes;
        todo!("Task 9")
    }

    pub fn save(&self, secrets: &dyn Secrets) -> io::Result<()> {
        let _ = secrets;
        todo!("Task 9")
    }

    /// The keys held, or none. A computer in no team has none, and a seed copied from another
    /// computer is refused here.
    pub fn load(secrets: &dyn Secrets) -> io::Result<Option<Keys>> {
        let _ = secrets;
        todo!("Task 9")
    }

    pub fn forget(secrets: &dyn Secrets) -> io::Result<()> {
        let _ = secrets;
        todo!("Task 9")
    }
}
