//! The port's storage over brain's own store. One layer: a row's key is its table and the keyed
//! hash of each part of its name, and its value, the name with it, is sealed under the Session
//! key. Every method of the port's traits is a map onto that layer. The calls are plain blocking
//! ones, so none of them can be cut half way.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex};

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use async_trait::async_trait;
use brain_index::store::Store;
use brain_index::whatsapp::WaTx;
use brain_platform::keychain::Key;
use bytes::Bytes;
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;
use whatsapp_rust::Jid;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::error::{Result, StoreError};
use whatsapp_rust::wacore::store::traits::{
    AppStateSyncKey, AppSyncStore, DeviceListRecord, DeviceStore, LidPnMappingEntry,
    MsgSecretEntry, MsgSecretStore, PendingInboundKey, PendingInboundLease, PendingInboundMutation,
    PendingInboundPayload, PendingInboundRecord, PendingInboundRevision, ProtocolStore,
    SignalStore, StoredMessageSecret, TcTokenEntry, merge_msg_secret_expiry,
    merge_msg_secret_message_ts, pending_group_sender,
};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore::types::labels::LabelCommit;

use crate::chat_hash;

const NONCE: usize = 12;
const HASH: usize = 32;

/// The first byte of a row's key. The numbers are on disk: a new table goes at the end.
#[derive(Clone, Copy)]
enum Table {
    Device,
    Identity,
    Session,
    PreKey,
    SignedPreKey,
    SenderKey,
    SyncKey,
    LatestSyncKey,
    Version,
    /// Collection, index.
    MutationMac,
    /// Group, the device's user, the device.
    SenderKeyDevice,
    Lid,
    Pn,
    BaseKey,
    DeviceList,
    Group,
    TcToken,
    Sent,
    /// Chat, message id, sender.
    Pending,
    MsgSecret,
}

/// A stored value the Session key does not open: the session needs a new link. Nothing is written
/// over such a value.
#[derive(Debug)]
pub struct NeedsLink;

impl fmt::Display for NeedsLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("brain needs a link again: its stored WhatsApp session does not open")
    }
}

impl std::error::Error for NeedsLink {}

fn needs_link() -> StoreError {
    StoreError::Database(Box::new(NeedsLink))
}

pub(crate) fn hmac(key: &[u8; HASH], bytes: &[u8]) -> [u8; HASH] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(bytes);
    mac.finalize().into_bytes().into()
}

/// A row opened: the name its key was hashed from, where a method has to give it back, and the
/// value.
struct Row {
    name: Vec<u8>,
    value: Vec<u8>,
}

pub struct SessionStore {
    store: Mutex<Store>,
    cipher: Aes256Gcm,
    /// Derived from the Session key, so a name's hash says nothing without it.
    hash_key: [u8; HASH],
    /// Keys the hashes holds are matched on.
    names: Key,
}

/// One transaction, in which rows are sealed and opened.
struct Tx<'a> {
    session: &'a SessionStore,
    wa: &'a WaTx<'a>,
}

impl Tx<'_> {
    fn get(&self, key: &[u8]) -> anyhow::Result<Option<Row>> {
        self.wa
            .get(key)?
            .map(|sealed| Ok(self.session.open(key, &sealed)?))
            .transpose()
    }

    fn scan(&self, prefix: &[u8]) -> anyhow::Result<Vec<(Vec<u8>, Row)>> {
        self.wa
            .scan(prefix)?
            .into_iter()
            .map(|(key, sealed)| {
                let row = self.session.open(&key, &sealed)?;
                Ok((key, row))
            })
            .collect()
    }

    fn json<T: DeserializeOwned>(&self, key: &[u8]) -> anyhow::Result<Option<T>> {
        Ok(self
            .get(key)?
            .map(|row| serde_json::from_slice(&row.value).map_err(serialization))
            .transpose()?)
    }

    fn put_json(&self, key: &[u8], name: &[u8], value: &impl Serialize) -> anyhow::Result<()> {
        self.put(
            key,
            name,
            &serde_json::to_vec(value).map_err(serialization)?,
        )
    }

    /// Deletes the rows under `prefix` that `keep` does not keep, and says how many.
    fn sweep(
        &self,
        prefix: &[u8],
        keep: impl Fn(&[u8], &Row) -> anyhow::Result<bool>,
    ) -> anyhow::Result<u32> {
        let mut gone = 0;
        for (key, row) in self.scan(prefix)? {
            if !keep(&key, &row)? {
                self.wa.delete(&key)?;
                gone += 1;
            }
        }
        Ok(gone)
    }

    /// The bytes of the pending row at `key` and their revision, refused over `max`.
    fn pending(&self, key: &[u8], max: usize) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(row) = self.get(key)? else {
            return Ok(None);
        };
        let (_, message) = undated(&row.value)?;
        within(message.len(), max)?;
        Ok(Some(message.to_vec()))
    }

    fn revision(&self, key: &[u8], max: usize) -> anyhow::Result<PendingInboundRevision> {
        Ok(self
            .pending(key, max)?
            .map_or(PendingInboundRevision::missing(), |bytes| {
                PendingInboundRevision::for_bytes(&bytes)
            }))
    }

    fn put(&self, key: &[u8], name: &[u8], value: &[u8]) -> anyhow::Result<()> {
        // A row that does not open is never written over.
        self.get(key)?;
        self.wa.put(key, &self.session.seal(key, name, value)?)
    }

    fn delete(&self, key: &[u8]) -> anyhow::Result<()> {
        self.get(key)?;
        self.wa.delete(key)
    }
}

fn told(e: anyhow::Error) -> StoreError {
    e.downcast()
        .unwrap_or_else(|e| StoreError::Database(e.into()))
}

fn serialization(e: serde_json::Error) -> StoreError {
    StoreError::Serialization(Box::new(e))
}

fn invalid(what: &str) -> StoreError {
    StoreError::Validation(what.to_owned())
}

/// A value with a time in front of it, for the rows a sweep reads.
fn dated(at: i64, value: &[u8]) -> Vec<u8> {
    [&at.to_be_bytes()[..], value].concat()
}

fn undated(value: &[u8]) -> Result<(i64, &[u8])> {
    let (at, value) = value
        .split_first_chunk()
        .ok_or_else(|| invalid("a stored value has no time"))?;
    Ok((i64::from_be_bytes(*at), value))
}

fn within(length: usize, max: usize) -> Result<()> {
    if length > max {
        return Err(invalid("a pending message is longer than asked for"));
    }
    Ok(())
}

/// The user of a Signal address, `user@server` or `user:device@server`.
fn user_of(address: &str) -> &str {
    address.split_once(['@', ':']).map_or("", |(user, _)| user)
}

fn text(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| invalid("a stored name is not text"))
}

fn id_of(bytes: &[u8]) -> Result<u32> {
    let bytes = bytes
        .try_into()
        .map_err(|_| invalid("a stored prekey has no id"))?;
    Ok(u32::from_be_bytes(bytes))
}

impl SessionStore {
    /// Refuses with `NeedsLink`, before anything is written, a Session key that does not open the
    /// device the store holds.
    pub fn new(store: Store, session: Key, names: Key) -> Result<SessionStore> {
        let this = SessionStore {
            store: Mutex::new(store),
            cipher: Aes256Gcm::new(session.bytes().into()),
            hash_key: hmac(session.bytes(), b"brain whatsapp session row names"),
            names,
        };
        this.value(&this.key(Table::Device, &[]))?;
        Ok(this)
    }

    fn key(&self, table: Table, parts: &[&[u8]]) -> Vec<u8> {
        let mut key = vec![table as u8];
        for part in parts {
            key.extend(hmac(&self.hash_key, part));
        }
        key
    }

    /// The nonce, then the name and value sealed under it. The row's key is sealed with them, so a
    /// value moved to another row does not open.
    fn seal(&self, key: &[u8], name: &[u8], value: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| StoreError::Io(e.into()))?;
        let mut plain = Vec::with_capacity(4 + name.len() + value.len());
        plain.extend((name.len() as u32).to_be_bytes());
        plain.extend_from_slice(name);
        plain.extend_from_slice(value);
        let sealed = self
            .cipher
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: &plain,
                    aad: key,
                },
            )
            .map_err(|_| StoreError::Validation("a value too long to seal".into()))?;
        Ok([&nonce[..], &sealed].concat())
    }

    fn open(&self, key: &[u8], sealed: &[u8]) -> Result<Row> {
        let open = || {
            let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
            let plain = self
                .cipher
                .decrypt(
                    &(*nonce).into(),
                    Payload {
                        msg: sealed,
                        aad: key,
                    },
                )
                .ok()?;
            let (length, rest) = plain.split_first_chunk::<4>()?;
            let (name, value) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
            Some(Row {
                name: name.to_vec(),
                value: value.to_vec(),
            })
        };
        open().ok_or_else(needs_link)
    }

    /// The row of a Signal session or identity, found again by its user.
    fn address_key(&self, table: Table, address: &str) -> Vec<u8> {
        self.key(table, &[user_of(address).as_bytes(), address.as_bytes()])
    }

    fn pending_key(&self, chat: &str, sender: &str, id: &str) -> Vec<u8> {
        self.key(
            Table::Pending,
            &[chat.as_bytes(), id.as_bytes(), sender.as_bytes()],
        )
    }

    /// Whether the chat a pending row is for is held. Asked in the transaction that writes, so a
    /// hold and an arriving message cannot pass each other. A held chat gets no pending row:
    /// each write removes what is there and tells the port it was done, so the message is
    /// acknowledged.
    fn held(&self, tx: &Tx, chat: &str) -> anyhow::Result<bool> {
        let chat: Jid = chat
            .parse()
            .map_err(|_| invalid("a pending chat is not an address"))?;
        tx.wa.held(&chat_hash(&self.names, &chat))
    }

    fn read<T>(&self, f: impl FnOnce(&Tx) -> anyhow::Result<T>) -> Result<T> {
        let store = self.store.lock().expect("the store's lock");
        store
            .wa_read(|wa| f(&Tx { session: self, wa }))
            .map_err(told)
    }

    fn write<T>(&self, f: impl FnOnce(&Tx) -> anyhow::Result<T>) -> Result<T> {
        let store = self.store.lock().expect("the store's lock");
        store
            .wa_write(|wa| f(&Tx { session: self, wa }))
            .map_err(told)
    }

    fn value(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.read(|tx| Ok(tx.get(key)?.map(|row| row.value)))
    }

    fn json<T: DeserializeOwned>(&self, key: &[u8]) -> Result<Option<T>> {
        self.read(|tx| tx.json(key))
    }

    fn set_json(&self, key: &[u8], value: &impl Serialize) -> Result<()> {
        self.write(|tx| tx.put_json(key, &[], value))
    }

    fn sweep(
        &self,
        prefix: &[u8],
        keep: impl Fn(&[u8], &Row) -> anyhow::Result<bool>,
    ) -> Result<u32> {
        self.write(|tx| tx.sweep(prefix, keep))
    }

    fn set(&self, key: &[u8], name: &[u8], value: &[u8]) -> Result<()> {
        self.write(|tx| tx.put(key, name, value))
    }

    fn remove(&self, key: &[u8]) -> Result<()> {
        self.write(|tx| tx.delete(key))
    }
}

#[async_trait]
impl SignalStore for SessionStore {
    async fn put_identity(&self, address: &str, key: [u8; 32]) -> Result<()> {
        let at = self.address_key(Table::Identity, address);
        self.set(&at, address.as_bytes(), &key)
    }

    async fn load_identity(&self, address: &str) -> Result<Option<[u8; 32]>> {
        let at = self.address_key(Table::Identity, address);
        self.value(&at)?
            .map(|v| v.try_into().map_err(|_| invalid("an identity is 32 bytes")))
            .transpose()
    }

    async fn delete_identity(&self, address: &str) -> Result<()> {
        self.remove(&self.address_key(Table::Identity, address))
    }

    async fn get_session(&self, address: &str) -> Result<Option<Bytes>> {
        let at = self.address_key(Table::Session, address);
        Ok(self.value(&at)?.map(Bytes::from))
    }

    async fn put_session(&self, address: &str, session: &[u8]) -> Result<()> {
        let at = self.address_key(Table::Session, address);
        self.set(&at, address.as_bytes(), session)
    }

    async fn delete_session(&self, address: &str) -> Result<()> {
        self.remove(&self.address_key(Table::Session, address))
    }

    async fn has_signal_state_for_user(&self, user: &str) -> Result<bool> {
        self.read(|tx| {
            for table in [Table::Session, Table::Identity] {
                if !tx.scan(&self.key(table, &[user.as_bytes()]))?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    async fn get_signal_addresses_for_user(&self, user: &str) -> Result<Vec<Arc<str>>> {
        let hashed = hmac(&self.hash_key, user.as_bytes());
        self.read(|tx| {
            let mut found = BTreeSet::new();
            for table in [Table::Session, Table::Identity] {
                for (_, row) in tx.scan(&self.key(table, &[user.as_bytes()]))? {
                    found.insert(Arc::from(text(&row.name)?));
                }
            }
            // The user's hash follows the group's in these keys.
            for (key, row) in tx.scan(&self.key(Table::SenderKeyDevice, &[]))? {
                if key[1 + HASH..].starts_with(&hashed) {
                    found.insert(Arc::from(text(&row.name)?));
                }
            }
            Ok(found.into_iter().collect())
        })
    }

    async fn store_prekey(&self, id: u32, record: &[u8], _uploaded: bool) -> Result<()> {
        let id = id.to_be_bytes();
        self.set(&self.key(Table::PreKey, &[&id]), &id, record)
    }

    async fn load_prekey(&self, id: u32) -> Result<Option<Bytes>> {
        let at = self.key(Table::PreKey, &[&id.to_be_bytes()]);
        Ok(self.value(&at)?.map(Bytes::from))
    }

    // Nothing asks which prekeys were uploaded.
    async fn mark_prekeys_uploaded(&self, _ids: &[u32]) -> Result<()> {
        Ok(())
    }

    async fn remove_prekey(&self, id: u32) -> Result<()> {
        self.remove(&self.key(Table::PreKey, &[&id.to_be_bytes()]))
    }

    async fn get_max_prekey_id(&self) -> Result<u32> {
        self.read(|tx| {
            let mut max = 0;
            for (_, row) in tx.scan(&self.key(Table::PreKey, &[]))? {
                max = max.max(id_of(&row.name)?);
            }
            Ok(max)
        })
    }

    async fn store_signed_prekey(&self, id: u32, record: &[u8]) -> Result<()> {
        let id = id.to_be_bytes();
        self.set(&self.key(Table::SignedPreKey, &[&id]), &id, record)
    }

    async fn load_signed_prekey(&self, id: u32) -> Result<Option<Vec<u8>>> {
        self.value(&self.key(Table::SignedPreKey, &[&id.to_be_bytes()]))
    }

    async fn load_all_signed_prekeys(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        self.read(|tx| {
            tx.scan(&self.key(Table::SignedPreKey, &[]))?
                .into_iter()
                .map(|(_, row)| Ok((id_of(&row.name)?, row.value)))
                .collect()
        })
    }

    async fn remove_signed_prekey(&self, id: u32) -> Result<()> {
        self.remove(&self.key(Table::SignedPreKey, &[&id.to_be_bytes()]))
    }

    async fn put_sender_key(&self, address: &str, record: &[u8]) -> Result<()> {
        let at = self.key(Table::SenderKey, &[address.as_bytes()]);
        self.set(&at, &[], record)
    }

    async fn get_sender_key(&self, address: &str) -> Result<Option<Vec<u8>>> {
        self.value(&self.key(Table::SenderKey, &[address.as_bytes()]))
    }

    async fn delete_sender_key(&self, address: &str) -> Result<()> {
        self.remove(&self.key(Table::SenderKey, &[address.as_bytes()]))
    }
}

// No chat labels are kept: brain reads none, and the trait's defaults say so.
#[async_trait]
impl AppSyncStore for SessionStore {
    async fn get_sync_key(&self, key_id: &[u8]) -> Result<Option<AppStateSyncKey>> {
        self.json(&self.key(Table::SyncKey, &[key_id]))
    }

    async fn set_sync_key(&self, key_id: &[u8], key: AppStateSyncKey) -> Result<()> {
        self.write(|tx| {
            tx.put_json(&self.key(Table::SyncKey, &[key_id]), &[], &key)?;
            tx.put(&self.key(Table::LatestSyncKey, &[]), &[], key_id)
        })
    }

    async fn get_latest_sync_key_id(&self) -> Result<Option<Vec<u8>>> {
        self.value(&self.key(Table::LatestSyncKey, &[]))
    }

    async fn get_version(&self, name: &str) -> Result<Option<HashState>> {
        self.json(&self.key(Table::Version, &[name.as_bytes()]))
    }

    async fn set_version(&self, name: &str, state: HashState) -> Result<()> {
        self.set_json(&self.key(Table::Version, &[name.as_bytes()]), &state)
    }

    async fn delete_version(&self, name: &str) -> Result<()> {
        self.remove(&self.key(Table::Version, &[name.as_bytes()]))
    }

    async fn put_mutation_macs(
        &self,
        name: &str,
        _version: u64,
        mutations: &[AppStateMutationMAC],
    ) -> Result<()> {
        self.write(|tx| self.put_macs(tx, name, mutations))
    }

    async fn get_mutation_mac(&self, name: &str, index_mac: &[u8]) -> Result<Option<Vec<u8>>> {
        self.value(&self.key(Table::MutationMac, &[name.as_bytes(), index_mac]))
    }

    async fn delete_mutation_macs(&self, name: &str, index_macs: &[Vec<u8>]) -> Result<()> {
        self.write(|tx| self.delete_macs(tx, name, index_macs))
    }

    async fn clear_mutation_macs(&self, name: &str) -> Result<()> {
        let all = self.key(Table::MutationMac, &[name.as_bytes()]);
        self.sweep(&all, |_, _| Ok(false))?;
        Ok(())
    }

    async fn commit_patch(
        &self,
        name: &str,
        state: HashState,
        removed_index_macs: &[Vec<u8>],
        added: &[AppStateMutationMAC],
    ) -> Result<()> {
        self.write(|tx| {
            tx.put_json(&self.key(Table::Version, &[name.as_bytes()]), &[], &state)?;
            self.delete_macs(tx, name, removed_index_macs)?;
            self.put_macs(tx, name, added)
        })
    }

    async fn commit_snapshot_with_labels(
        &self,
        name: &str,
        state: HashState,
        mutation_macs: &[AppStateMutationMAC],
        _label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        self.write(|tx| {
            let all = self.key(Table::MutationMac, &[name.as_bytes()]);
            tx.sweep(&all, |_, _| Ok(false))?;
            self.put_macs(tx, name, mutation_macs)?;
            tx.put_json(&self.key(Table::Version, &[name.as_bytes()]), &[], &state)
        })
    }
}

impl SessionStore {
    fn put_macs(&self, tx: &Tx, name: &str, macs: &[AppStateMutationMAC]) -> anyhow::Result<()> {
        for mac in macs {
            let at = self.key(Table::MutationMac, &[name.as_bytes(), &mac.index_mac]);
            tx.put(&at, &[], &mac.value_mac)?;
        }
        Ok(())
    }

    fn delete_macs(&self, tx: &Tx, name: &str, index_macs: &[Vec<u8>]) -> anyhow::Result<()> {
        for index_mac in index_macs {
            tx.delete(&self.key(Table::MutationMac, &[name.as_bytes(), index_mac]))?;
        }
        Ok(())
    }
}

#[async_trait]
impl ProtocolStore for SessionStore {
    async fn get_sender_key_devices(&self, group_jid: &str) -> Result<Vec<(String, bool)>> {
        self.read(|tx| {
            tx.scan(&self.key(Table::SenderKeyDevice, &[group_jid.as_bytes()]))?
                .into_iter()
                .map(|(_, row)| Ok((text(&row.name)?.to_owned(), row.value == [1])))
                .collect()
        })
    }

    async fn set_sender_key_status(&self, group_jid: &str, entries: &[(&str, bool)]) -> Result<()> {
        self.write(|tx| {
            for &(device, has_key) in entries {
                let at = self.key(
                    Table::SenderKeyDevice,
                    &[
                        group_jid.as_bytes(),
                        user_of(device).as_bytes(),
                        device.as_bytes(),
                    ],
                );
                tx.put(&at, device.as_bytes(), &[u8::from(has_key)])?;
            }
            Ok(())
        })
    }

    async fn clear_sender_key_devices(&self, group_jid: &str) -> Result<()> {
        let all = self.key(Table::SenderKeyDevice, &[group_jid.as_bytes()]);
        self.sweep(&all, |_, _| Ok(false))?;
        Ok(())
    }

    async fn delete_sender_key_device_rows(&self, device_jids: &[&str]) -> Result<()> {
        let gone: Vec<_> = device_jids
            .iter()
            .map(|device| hmac(&self.hash_key, device.as_bytes()))
            .collect();
        self.sweep(&self.key(Table::SenderKeyDevice, &[]), |key, _| {
            Ok(!gone.iter().any(|device| key.ends_with(device)))
        })?;
        Ok(())
    }

    async fn clear_all_sender_key_devices(&self) -> Result<()> {
        self.sweep(&self.key(Table::SenderKeyDevice, &[]), |_, _| Ok(false))?;
        Ok(())
    }

    async fn get_lid_mapping(&self, lid: &str) -> Result<Option<LidPnMappingEntry>> {
        self.json(&self.key(Table::Lid, &[lid.as_bytes()]))
    }

    async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> {
        self.read(|tx| {
            let Some(lid) = tx.get(&self.key(Table::Pn, &[phone.as_bytes()]))? else {
                return Ok(None);
            };
            tx.json(&self.key(Table::Lid, &[&lid.value]))
        })
    }

    async fn put_lid_mapping(&self, entry: &LidPnMappingEntry) -> Result<()> {
        self.write(|tx| {
            let at = self.key(Table::Lid, &[entry.lid.as_bytes()]);
            // The number this linked id had before no longer leads to it.
            if let Some(old) = tx.json::<LidPnMappingEntry>(&at)? {
                tx.delete(&self.key(Table::Pn, &[old.phone_number.as_bytes()]))?;
            }
            let phone = self.key(Table::Pn, &[entry.phone_number.as_bytes()]);
            tx.put(&phone, &[], entry.lid.as_bytes())?;
            tx.put_json(&at, &[], entry)
        })
    }

    async fn get_all_lid_mappings(&self) -> Result<Vec<LidPnMappingEntry>> {
        self.read(|tx| {
            tx.scan(&self.key(Table::Lid, &[]))?
                .into_iter()
                .map(|(_, row)| Ok(serde_json::from_slice(&row.value).map_err(serialization)?))
                .collect()
        })
    }

    async fn save_base_key(&self, address: &str, message_id: &str, base_key: &[u8]) -> Result<()> {
        let at = self.key(Table::BaseKey, &[address.as_bytes(), message_id.as_bytes()]);
        self.set(&at, &[], &dated(now_secs(), base_key))
    }

    async fn has_same_base_key(
        &self,
        address: &str,
        message_id: &str,
        current_base_key: &[u8],
    ) -> Result<bool> {
        let at = self.key(Table::BaseKey, &[address.as_bytes(), message_id.as_bytes()]);
        let Some(saved) = self.value(&at)? else {
            return Ok(false);
        };
        Ok(undated(&saved)?.1 == current_base_key)
    }

    async fn delete_base_key(&self, address: &str, message_id: &str) -> Result<()> {
        self.remove(&self.key(Table::BaseKey, &[address.as_bytes(), message_id.as_bytes()]))
    }

    async fn delete_expired_base_keys(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.sweep(&self.key(Table::BaseKey, &[]), |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
    }

    async fn update_device_list(&self, record: DeviceListRecord) -> Result<()> {
        self.set_json(
            &self.key(Table::DeviceList, &[record.user.as_bytes()]),
            &record,
        )
    }

    async fn get_devices(&self, user: &str) -> Result<Option<DeviceListRecord>> {
        self.json(&self.key(Table::DeviceList, &[user.as_bytes()]))
    }

    async fn delete_devices(&self, user: &str) -> Result<()> {
        self.remove(&self.key(Table::DeviceList, &[user.as_bytes()]))
    }

    async fn get_group_metadata(&self, group_jid: &str) -> Result<Option<Vec<u8>>> {
        self.value(&self.key(Table::Group, &[group_jid.as_bytes()]))
    }

    async fn put_group_metadata(&self, group_jid: &str, blob: &[u8]) -> Result<()> {
        self.set(&self.key(Table::Group, &[group_jid.as_bytes()]), &[], blob)
    }

    async fn delete_group_metadata(&self, group_jid: &str) -> Result<()> {
        self.remove(&self.key(Table::Group, &[group_jid.as_bytes()]))
    }

    async fn get_tc_token(&self, jid: &str) -> Result<Option<TcTokenEntry>> {
        self.json(&self.key(Table::TcToken, &[jid.as_bytes()]))
    }

    async fn put_tc_token(&self, jid: &str, entry: &TcTokenEntry) -> Result<()> {
        let at = self.key(Table::TcToken, &[jid.as_bytes()]);
        self.write(|tx| tx.put_json(&at, jid.as_bytes(), entry))
    }

    async fn delete_tc_token(&self, jid: &str) -> Result<()> {
        self.remove(&self.key(Table::TcToken, &[jid.as_bytes()]))
    }

    async fn get_all_tc_token_jids(&self) -> Result<Vec<String>> {
        self.read(|tx| {
            tx.scan(&self.key(Table::TcToken, &[]))?
                .into_iter()
                .map(|(_, row)| Ok(text(&row.name)?.to_owned()))
                .collect()
        })
    }

    async fn delete_expired_tc_tokens(&self, token_cutoff: i64, sender_cutoff: i64) -> Result<u32> {
        self.sweep(&self.key(Table::TcToken, &[]), |_, row| {
            let entry: TcTokenEntry = serde_json::from_slice(&row.value).map_err(serialization)?;
            let token_lives = !entry.token.is_empty() && entry.token_timestamp >= token_cutoff;
            let sender_lives = entry.sender_timestamp.is_some_and(|at| at >= sender_cutoff);
            Ok(token_lives || sender_lives)
        })
    }

    async fn touch_tc_token_sender_timestamp(
        &self,
        jid: &str,
        sender_timestamp: i64,
    ) -> Result<()> {
        self.merge_tc_token(jid, sender_timestamp, |entry| {
            entry.sender_timestamp = entry.sender_timestamp.max(Some(sender_timestamp));
        })
    }

    async fn store_received_tc_token(
        &self,
        jid: &str,
        token: &[u8],
        token_timestamp: i64,
    ) -> Result<()> {
        self.merge_tc_token(jid, token_timestamp, |entry| {
            if entry.token.is_empty() || token_timestamp >= entry.token_timestamp {
                entry.token = token.to_vec();
                entry.token_timestamp = token_timestamp;
            }
        })
    }

    async fn store_sent_message(
        &self,
        chat_jid: &str,
        message_id: &str,
        payload: &[u8],
    ) -> Result<()> {
        let at = self.key(Table::Sent, &[chat_jid.as_bytes(), message_id.as_bytes()]);
        self.set(&at, &[], &dated(now_secs(), payload))
    }

    async fn get_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        let at = self.key(Table::Sent, &[chat_jid.as_bytes(), message_id.as_bytes()]);
        let Some(held) = self.value(&at)? else {
            return Ok(None);
        };
        Ok(Some(undated(&held)?.1.to_vec()))
    }

    async fn take_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        let at = self.key(Table::Sent, &[chat_jid.as_bytes(), message_id.as_bytes()]);
        self.write(|tx| {
            let Some(row) = tx.get(&at)? else {
                return Ok(None);
            };
            tx.delete(&at)?;
            Ok(Some(undated(&row.value)?.1.to_vec()))
        })
    }

    async fn delete_expired_sent_messages(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.sweep(&self.key(Table::Sent, &[]), |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
    }

    async fn store_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
        message: &[u8],
    ) -> Result<()> {
        let at = self.pending_key(chat, sender, id);
        self.write(|tx| {
            if self.held(tx, chat)? {
                return tx.delete(&at);
            }
            tx.put(&at, sender.as_bytes(), &dated(now_secs(), message))
        })
    }

    async fn get_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>> {
        let at = self.pending_key(chat, sender, id);
        self.read(|tx| tx.pending(&at, usize::MAX))
    }

    async fn delete_pending_inbound(&self, chat: &str, sender: &str, id: &str) -> Result<()> {
        self.remove(&self.pending_key(chat, sender, id))
    }

    async fn delete_expired_pending_inbound(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.sweep(&self.key(Table::Pending, &[]), |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
    }

    async fn read_pending_inbound_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<PendingInboundRecord>> {
        let at = self.pending_key(key.chat, key.sender, key.id);
        let bytes = self.read(|tx| tx.pending(&at, max_bytes))?;
        Ok(bytes.map(|bytes| PendingInboundRecord::new(bytes, lease)))
    }

    async fn read_pending_inbound_group_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<(String, PendingInboundRecord)>> {
        let both = self.key(Table::Pending, &[key.chat.as_bytes(), key.id.as_bytes()]);
        self.read(|tx| {
            let rows = tx.scan(&both)?;
            let mut senders = rows.iter().map(|(_, row)| text(&row.name).ok());
            let Some(sender) = pending_group_sender(&mut senders, key.sender)? else {
                return Ok(None);
            };
            let at = self.pending_key(key.chat, &sender, key.id);
            Ok(tx
                .pending(&at, max_bytes)?
                .map(|bytes| (sender, PendingInboundRecord::new(bytes, lease))))
        })
    }

    async fn replace_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        replacement: PendingInboundPayload,
        max_bytes: usize,
    ) -> Result<PendingInboundMutation> {
        within(replacement.bytes().len(), max_bytes)?;
        let at = self.pending_key(key.chat, key.sender, key.id);
        self.write(|tx| {
            if self.held(tx, key.chat)? {
                tx.delete(&at)?;
                return Ok(PendingInboundMutation::Applied);
            }
            let stored = tx.revision(&at, max_bytes)?;
            if stored == replacement.revision() {
                return Ok(PendingInboundMutation::Applied);
            }
            if stored != expected {
                return Ok(PendingInboundMutation::Conflict);
            }
            let value = dated(now_secs(), replacement.bytes());
            tx.put(&at, key.sender.as_bytes(), &value)?;
            Ok(PendingInboundMutation::Applied)
        })
    }

    async fn delete_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        max_bytes: usize,
        _lease: PendingInboundLease,
    ) -> Result<PendingInboundMutation> {
        let at = self.pending_key(key.chat, key.sender, key.id);
        self.write(|tx| {
            if !self.held(tx, key.chat)? && tx.revision(&at, max_bytes)? != expected {
                return Ok(PendingInboundMutation::Conflict);
            }
            tx.delete(&at)?;
            Ok(PendingInboundMutation::Applied)
        })
    }
}

impl SessionStore {
    /// Reads, changes and writes the token of `jid` in one transaction, starting from an empty
    /// one dated `at`.
    fn merge_tc_token(
        &self,
        jid: &str,
        at: i64,
        change: impl FnOnce(&mut TcTokenEntry),
    ) -> Result<()> {
        let key = self.key(Table::TcToken, &[jid.as_bytes()]);
        self.write(|tx| {
            let mut entry = tx.json(&key)?.unwrap_or(TcTokenEntry {
                token: Vec::new(),
                token_timestamp: at,
                sender_timestamp: None,
            });
            change(&mut entry);
            tx.put_json(&key, jid.as_bytes(), &entry)
        })
    }
}

#[async_trait]
impl MsgSecretStore for SessionStore {
    async fn put_msg_secrets(&self, entries: Vec<MsgSecretEntry>) -> Result<usize> {
        self.write(|tx| {
            for entry in &entries {
                let at = self.secret_key(&entry.chat, &entry.sender, &entry.msg_id);
                let (mut expires_at, mut message_ts) = (entry.expires_at, entry.message_ts);
                if let Some(row) = tx.get(&at)? {
                    let (expires, parent, _) = secret_row(&row.value)?;
                    expires_at = merge_msg_secret_expiry(expires, expires_at);
                    message_ts = merge_msg_secret_message_ts(parent, message_ts);
                }
                let value = dated(expires_at, &dated(message_ts, &entry.secret));
                tx.put(&at, &[], &value)?;
            }
            Ok(entries.len())
        })
    }

    async fn get_stored_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
    ) -> Result<Option<StoredMessageSecret>> {
        let Some(held) = self.value(&self.secret_key(chat, sender, msg_id))? else {
            return Ok(None);
        };
        let (_, message_ts, secret) = secret_row(&held)?;
        StoredMessageSecret::from_stored_bytes(secret, message_ts).map(Some)
    }

    async fn delete_expired_msg_secrets(&self, cutoff_timestamp: i64) -> Result<u32> {
        self.sweep(&self.key(Table::MsgSecret, &[]), |_, row| {
            let (expires_at, ..) = secret_row(&row.value)?;
            Ok(expires_at == 0 || expires_at > cutoff_timestamp)
        })
    }
}

impl SessionStore {
    fn secret_key(&self, chat: &str, sender: &str, msg_id: &str) -> Vec<u8> {
        self.key(
            Table::MsgSecret,
            &[chat.as_bytes(), sender.as_bytes(), msg_id.as_bytes()],
        )
    }
}

/// A message secret's row: when it expires, its message's time, the secret.
fn secret_row(value: &[u8]) -> Result<(i64, i64, &[u8])> {
    let (expires_at, rest) = undated(value)?;
    let (message_ts, secret) = undated(rest)?;
    Ok((expires_at, message_ts, secret))
}

#[async_trait]
impl DeviceStore for SessionStore {
    async fn save(&self, device: &Device) -> Result<()> {
        self.set_json(&self.key(Table::Device, &[]), device)
    }

    async fn load(&self) -> Result<Option<Device>> {
        self.json(&self.key(Table::Device, &[]))
    }

    async fn exists(&self) -> Result<bool> {
        Ok(self.value(&self.key(Table::Device, &[]))?.is_some())
    }

    async fn create(&self) -> Result<i32> {
        let at = self.key(Table::Device, &[]);
        self.write(|tx| {
            if tx.get(&at)?.is_none() {
                tx.put_json(&at, &[], &Device::new())?;
            }
            // One account, so one device.
            Ok(1)
        })
    }
}
