use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Refused;
use crate::entry::{Entry, Key, MEMBERSHIP, WorkspaceId};

/// A membership entry's record. It holds public keys and sealed parts (wrapped epoch keys, a
/// computer's name, a joiner's old name), so the relay reads who is listed and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Membership {
    pub op: Op,
    /// The hash of the membership entry this one follows; zero for the genesis.
    pub prev_membership: [u8; 32],
    pub sealed: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Genesis { computer: Key, recovery: Key },
    Add { computer: Key },
    Remove { author: Key, last_seq: u64 },
}

impl Membership {
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a membership record serialises")
    }

    pub fn from_bytes(b: &[u8]) -> Result<Membership, Refused> {
        serde_json::from_slice(b).map_err(|_| Refused::BadChain)
    }
}

impl serde::Serialize for Key {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex(&self.0))
    }
}

impl<'de> serde::Deserialize<'de> for Key {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        let text = String::deserialize(d)?;
        let bytes = unhex(&text).ok_or_else(|| serde::de::Error::custom("not a key"))?;
        Ok(Key(bytes))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[derive(Debug, Clone, Copy)]
struct Listed {
    /// Set when removed: the last sequence of theirs that counts.
    removed_after: Option<u64>,
    epoch_removed: Option<u32>,
}

/// Who may write, from a genesis forward. Every computer builds it; the relay builds it too, to
/// refuse a stranger, and trusts nothing a computer says beyond the signed entries.
#[derive(Debug, Clone)]
pub struct Members {
    workspace: WorkspaceId,
    recovery: Key,
    listed: BTreeMap<Key, Listed>,
    epoch: u32,
    head: [u8; 32],
}

impl Members {
    pub fn from_genesis(e: &Entry) -> Result<(WorkspaceId, Members), Refused> {
        e.verify()?;
        if e.kind != MEMBERSHIP || e.seq != 1 || e.prev != [0; 32] {
            return Err(Refused::BadChain);
        }
        let Membership {
            op: Op::Genesis { computer, recovery },
            ..
        } = Membership::from_bytes(&e.payload)?
        else {
            return Err(Refused::BadChain);
        };
        if computer != e.author {
            return Err(Refused::BadChain);
        }
        let mut id = [0u8; 16];
        id.copy_from_slice(&e.hash()[..16]);
        let workspace = WorkspaceId(id);
        let mut listed = BTreeMap::new();
        listed.insert(
            computer,
            Listed {
                removed_after: None,
                epoch_removed: None,
            },
        );
        Ok((
            workspace,
            Members {
                workspace,
                recovery,
                listed,
                epoch: e.epoch,
                head: Sha256::digest(e.hash()).into(),
            },
        ))
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The hash the next membership entry names as the one it follows.
    pub fn head(&self) -> [u8; 32] {
        self.head
    }

    pub fn recovery(&self) -> Key {
        self.recovery
    }

    pub fn is_listed(&self, k: &Key) -> bool {
        self.listed
            .get(k)
            .is_some_and(|l| l.removed_after.is_none())
    }

    /// Whether the computer was ever listed, removed or not.
    pub fn was_listed(&self, k: &Key) -> bool {
        self.listed.contains_key(k)
    }

    pub fn computers(&self) -> Vec<Key> {
        self.listed
            .iter()
            .filter(|(_, l)| l.removed_after.is_none())
            .map(|(k, _)| *k)
            .collect()
    }

    /// Takes a membership entry: signed by a listed computer or the recovery key, following the
    /// head, never removing the recovery key.
    pub fn apply(&mut self, e: &Entry) -> Result<(), Refused> {
        e.verify()?;
        if e.kind != MEMBERSHIP || e.workspace != self.workspace {
            return Err(Refused::BadChain);
        }
        let m = Membership::from_bytes(&e.payload)?;
        if m.prev_membership != self.head {
            return Err(Refused::MembershipHead);
        }
        if e.author != self.recovery && !self.is_listed(&e.author) {
            return Err(Refused::NotMember);
        }
        match m.op {
            Op::Genesis { .. } => return Err(Refused::BadChain),
            Op::Add { computer } => {
                // A key is listed once in its life: a removed computer joins again with new keys,
                // and the recovery key is never a computer.
                if self.listed.contains_key(&computer) || computer == self.recovery {
                    return Err(Refused::BadChain);
                }
                self.listed.insert(
                    computer,
                    Listed {
                        removed_after: None,
                        epoch_removed: None,
                    },
                );
            }
            Op::Remove { author, last_seq } => {
                if author == self.recovery || !self.is_listed(&author) {
                    return Err(Refused::BadChain);
                }
                self.epoch += 1;
                self.listed.insert(
                    author,
                    Listed {
                        removed_after: Some(last_seq),
                        epoch_removed: Some(self.epoch),
                    },
                );
            }
        }
        self.head = Sha256::digest(e.hash()).into();
        Ok(())
    }

    /// Whether the relay may take this removal: it names the sequence the relay holds for that
    /// author, so nothing the relay accepted is stranded.
    pub fn check_removal(&self, e: &Entry, held_seq: u64) -> Result<(), Refused> {
        match Membership::from_bytes(&e.payload)?.op {
            Op::Remove { last_seq, .. } if last_seq != held_seq => Err(Refused::StaleRemoval),
            _ => Ok(()),
        }
    }

    /// Whether a note or removal entry may be taken: written by a computer listed (or removed
    /// after this entry's sequence), in the epoch it was written in.
    pub fn check(&self, e: &Entry) -> Result<(), Refused> {
        e.verify()?;
        if e.workspace != self.workspace {
            return Err(Refused::BadChain);
        }
        let Some(l) = self.listed.get(&e.author) else {
            return Err(Refused::NotMember);
        };
        match (l.removed_after, l.epoch_removed) {
            (Some(last), Some(removed_in)) => {
                if e.seq > last {
                    return Err(Refused::Removed);
                }
                // what was written before the removal is read under the epoch it was written in
                if e.epoch >= removed_in {
                    return Err(Refused::StaleEpoch);
                }
                Ok(())
            }
            _ => {
                if e.epoch != self.epoch {
                    Err(Refused::StaleEpoch)
                } else {
                    Ok(())
                }
            }
        }
    }
}
