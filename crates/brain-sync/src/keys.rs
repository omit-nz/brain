//! What a computer holds of a team, kept together in the system's secret store so losing `sync.db`
//! loses no trust anchor, and the access it presents to the relay.

use std::io;

use brain_platform::dirs::Dirs;
use brain_platform::secret;
use brain_seal::{DeviceSeed, Folder, Team};
use brain_wire::Id;
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

/// The bytes of a `Keys` before its relay address: five fixed fields and the address's length.
const ENCODED: usize = 32 + 16 + 32 + 32 + 32 + 4;

/// The item `Keys` is kept as, and the second item the ticket is kept as.
pub const KEYS_ITEM: &str = "keys";
pub const TICKET_ITEM: &str = "ticket";

/// The seed and the anchors of one team on this computer. For a partner, `genesis` is the hash of
/// its folder's first entry. `inviter` is `IdentityPublic::hash` of this computer's own identity on
/// the computer that created the team. No `Debug`: the seed does not print.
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
        secret::store(self.0, name, secret)
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        secret::load(self.0, name)
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        secret::forget(self.0, name)
    }
}

impl Keys {
    /// The one item kept in the secret store: the seed, the organisation, the genesis hash, the
    /// inviter hash and the machine hash, each its raw bytes, then the relay address after a u32
    /// big endian length. A team with no relay is refused here as `decode` refuses it, so nothing
    /// is written that cannot be read back.
    pub fn encode(&self) -> io::Result<Zeroizing<Vec<u8>>> {
        let relay = self.relay.as_bytes();
        if relay.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a team's keys need a relay",
            ));
        }
        let mut out = Zeroizing::new(Vec::with_capacity(ENCODED + relay.len()));
        out.extend_from_slice(&*self.seed.to_bytes());
        out.extend_from_slice(&self.org.0);
        out.extend_from_slice(&self.genesis);
        out.extend_from_slice(&self.inviter);
        out.extend_from_slice(&self.machine);
        out.extend_from_slice(
            &u32::try_from(relay.len())
                .expect("under 4 GiB")
                .to_be_bytes(),
        );
        out.extend_from_slice(relay);
        Ok(out)
    }

    /// The keys these bytes spell, with none left over, or why they are not keys. A team with no
    /// relay cannot sync, so an empty relay is not keys.
    pub fn decode(bytes: &[u8]) -> io::Result<Keys> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a team's keys");
        let (fixed, rest) = bytes.split_at_checked(ENCODED - 4).ok_or_else(bad)?;
        let (len, relay) = rest.split_at_checked(4).ok_or_else(bad)?;
        let len = u32::from_be_bytes(len.try_into().expect("four bytes")) as usize;
        if relay.len() != len || relay.is_empty() {
            return Err(bad());
        }
        let at = |from: usize, to: usize| &fixed[from..to];
        Ok(Keys {
            seed: DeviceSeed::from_bytes(at(0, 32).try_into().expect("32 bytes")),
            org: Id(at(32, 48).try_into().expect("16 bytes")),
            genesis: at(48, 80).try_into().expect("32 bytes"),
            inviter: at(80, 112).try_into().expect("32 bytes"),
            machine: at(112, 144).try_into().expect("32 bytes"),
            relay: String::from_utf8(relay.to_vec()).map_err(|_| bad())?,
        })
    }

    /// The key requests are signed with, which every roster lists.
    pub fn access_key(&self) -> [u8; 32] {
        self.seed.access(self.org.0).verifying_key().to_bytes()
    }

    /// The id this computer has in a roster, found by its access key and never stored, so there
    /// is no copy to go stale. Every roster lists the access key of each computer it names.
    pub fn device_among(
        &self,
        listed: impl IntoIterator<Item = (brain_seal::Id, [u8; 32])>,
    ) -> Option<brain_seal::Id> {
        let mine = self.access_key();
        listed
            .into_iter()
            .find_map(|(device, access)| (access == mine).then_some(device))
    }

    /// This computer's id in a team: its computers, and the ones it removed, since a removed
    /// computer still signs its receipt. The kit's own, where these are the kit's keys.
    pub fn device_in_team(&self, team: &Team) -> Option<brain_seal::Id> {
        let computers = team.computers();
        let removed = team.removed();
        self.device_among(
            computers
                .iter()
                .map(|c| (c.device.id, c.device.access))
                .chain([(team.kit().id, team.kit().access)])
                .chain(removed.iter().map(|r| (r.device, r.access))),
        )
    }

    /// This computer's id in a folder, which a partner with no team log reads it from.
    pub fn device_in_folder(&self, folder: &Folder) -> Option<brain_seal::Id> {
        let members = folder.members();
        self.device_among(members.iter().map(|m| (m.device, m.access)))
    }

    pub fn save(&self, secrets: &dyn Secrets) -> io::Result<()> {
        secrets.store(KEYS_ITEM, &self.encode()?)
    }

    /// The keys held, or none. A computer in no team has none, and a seed copied from another
    /// computer is refused here.
    pub fn load(secrets: &dyn Secrets) -> io::Result<Option<Keys>> {
        let Some(held) = secrets.load(KEYS_ITEM)? else {
            return Ok(None);
        };
        let keys = Keys::decode(&held)?;
        if keys.machine != secret::machine_hash() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "these keys were copied from another computer: join again",
            ));
        }
        Ok(Some(keys))
    }

    /// The ticket first, so the seed is the last thing to go.
    pub fn forget(secrets: &dyn Secrets) -> io::Result<()> {
        secrets.forget(TICKET_ITEM)?;
        secrets.forget(KEYS_ITEM)
    }
}
