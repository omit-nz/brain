//! The port's storage over brain's own store. One layer: a row's key is its table and the keyed
//! hash of each part of its name, and its value, the name with it, is sealed under the Session
//! key. Every method of the port's traits is a map onto that layer. Each runs on a blocking
//! thread, since SQLite waits out other writers, and runs to its end there even when the port
//! stops waiting for it.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex};

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use async_trait::async_trait;
use brain_index::store::{Kept, Store};
use brain_index::whatsapp::WaTx;
use brain_platform::keychain::Key;
use bytes::Bytes;
use hmac::{Hmac, Mac};
use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::device::default_device_props;
use whatsapp_rust::wacore::store::error::{Result, StoreError};
use whatsapp_rust::wacore::store::traits::{
    AppStateSyncKey, AppSyncStore, DeviceListRecord, DeviceStore, LidPnMappingEntry,
    MsgSecretEntry, MsgSecretStore, PendingInboundKey, PendingInboundLease, PendingInboundMutation,
    PendingInboundPayload, PendingInboundRecord, PendingInboundRevision, PendingInboundRow,
    ProtocolStore, SignalStore, StoredMessageSecret, TcTokenEntry, merge_msg_secret_expiry,
    merge_msg_secret_message_ts, pending_group_sender,
};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore::types::labels::LabelCommit;
use whatsapp_rust::{Jid, Server};

use crate::{chat_hash, hold, lines};

const NONCE: usize = 12;
const HASH: usize = 32;
const TAG: usize = 16;
/// Where a pending row's key holds its chat and then its sender as holds know them, after its
/// table and the three hashes it is found by.
const HELD_AS: usize = 1 + 3 * HASH;
/// What a sealed pending row holds besides its sender's name and its message: the nonce, the
/// name's length, the time and the tag.
const PENDING_OVERHEAD: usize = NONCE + 4 + 8 + TAG;
/// The trait's bounds on the pending senders of one group message. The port checks them on the
/// names, which here takes opening the rows, so they are checked before that too.
const GROUP_SENDERS: usize = 400;
const SENDER_BYTES: usize = 128;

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
    /// Chat, message id, sender; then chat and sender under the Names key, for a hold to find.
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
    rows: Arc<Rows>,
}

/// What a call takes with it to its blocking thread.
struct Rows {
    store: Mutex<Kept>,
    cipher: Aes256Gcm,
    /// Derived from the Session key, so a name's hash says nothing without it.
    hash_key: [u8; HASH],
    /// Keys the hashes holds are matched on.
    names: Key,
}

/// One transaction, in which rows are sealed and opened.
pub(crate) struct Tx<'a> {
    session: &'a Rows,
    pub(crate) wa: &'a WaTx<'a>,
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

    /// The message in the pending row at `key`, which `sender` names, refused over `max` by the
    /// row's length, before it is opened.
    fn pending(&self, key: &[u8], sender: &str, max: usize) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(sealed) = self.wa.get(key)? else {
            return Ok(None);
        };
        within(
            sealed.len().saturating_sub(PENDING_OVERHEAD + sender.len()),
            max,
        )?;
        let row = self.session.open(key, &sealed)?;
        let (_, message) = undated(&row.value)?;
        Ok(Some(message.to_vec()))
    }

    fn revision(
        &self,
        key: &[u8],
        sender: &str,
        max: usize,
    ) -> anyhow::Result<PendingInboundRevision> {
        Ok(self
            .pending(key, sender, max)?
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

impl Tx<'_> {
    pub(crate) fn names(&self) -> &Key {
        &self.session.names
    }

    pub(crate) fn device(&self) -> anyhow::Result<Option<Device>> {
        self.json(&self.session.key(Table::Device, &[]))
    }

    /// The account's own addresses, as the stored device names them.
    pub(crate) fn own(&self) -> anyhow::Result<Vec<[u8; HASH]>> {
        Ok(own(&self.session.names, self.device()?))
    }

    /// The number the port has stored for the linked id `lid`.
    pub(crate) fn number_of(&self, lid: &str) -> anyhow::Result<Option<String>> {
        let at = self.session.key(Table::Lid, &[lid.as_bytes()]);
        let entry = self.json::<LidPnMappingEntry>(&at)?;
        Ok(entry.map(|entry| entry.phone_number.to_string()))
    }

    /// The linked id the port has stored for the number `phone`.
    pub(crate) fn linked_of(&self, phone: &str) -> anyhow::Result<Option<String>> {
        let at = self.session.key(Table::Pn, &[phone.as_bytes()]);
        let linked = self.get(&at)?.map(|row| String::from_utf8(row.value));
        Ok(linked.transpose()?)
    }

    /// `value` sealed under the Session key, to open only where `bound` is given again.
    pub(crate) fn seal(&self, bound: &[u8], value: &[u8]) -> anyhow::Result<Vec<u8>> {
        Ok(self.session.seal(bound, &[], value)?)
    }

    /// Keeps the linked id `lid` to be looked up later, unless any of `hashes` is held.
    pub(crate) fn pend_lid(
        &self,
        lid: &str,
        hashes: &[&[u8]],
        now: Timestamp,
    ) -> anyhow::Result<()> {
        let hash = chat_hash(&self.session.names, &Jid::new(lid, Server::Lid));
        let sealed = self.seal(&hash, lid.as_bytes())?;
        self.wa.pend_lid(&hash, &sealed, hashes, now)
    }

    /// The linked id `lid` is the number `phone`'s: a hold on either holds both, and what is
    /// kept under the id becomes the number's. The first is `true` when one of them gained a
    /// hold, which may have deleted: then `drop_waiting` is owed. The second is `true` when
    /// words may have been taken out of the store: the log is then emptied after the commit.
    pub(crate) fn learned(
        &self,
        lid: &str,
        phone: &str,
        now: Timestamp,
    ) -> anyhow::Result<(bool, bool)> {
        let names = &self.session.names;
        let [number, linked] = [Jid::new(phone, Server::Pn), Jid::new(lid, Server::Lid)];
        let [pn, lid] = [&number, &linked].map(|jid| chat_hash(names, jid));
        let name_hash = |name: &str| hold::name_hash(names, name);
        let gained = self.wa.link_holds(&pn, &lid, now, &name_hash)?;
        let (short, number) = (lines::short(&linked), lines::short(&number));
        let moved = self.wa.readdress(&lid, &pn, &short, &number)?;
        Ok((gained, gained || moved))
    }

    /// Whether no pending row of `chat` from `sender` is to be kept. Asked in the transaction
    /// that writes, so a hold and an arriving message cannot pass each other. Such a write
    /// removes what is there and tells the port it was done, so the message is acknowledged.
    fn unkept(&self, chat: &str, sender: &str) -> anyhow::Result<bool> {
        let [chat, sender] =
            [jid(chat)?, jid(sender)?].map(|jid| chat_hash(&self.session.names, &jid));
        unkept(self.wa, &self.own()?, &chat, &sender)
    }
}

/// What a hold drops, and once anything is held the account's chat with itself too: the phone
/// carries history there with its messages inline, whoever wrote them.
fn unkept(wa: &WaTx, own: &[[u8; HASH]], chat: &[u8], sender: &[u8]) -> anyhow::Result<bool> {
    Ok(wa.drops(chat, sender)? || (own.iter().any(|own| own == chat) && wa.any_held()?))
}

fn own(names: &Key, device: Option<Device>) -> Vec<[u8; HASH]> {
    let addresses = device.map(|device| [device.pn, device.lid]);
    addresses
        .into_iter()
        .flatten()
        .flatten()
        .map(|address| chat_hash(names, &address))
        .collect()
}

/// The values of the rows of `table` that open under `session`, outside a link. Rows sealed under
/// another key say nothing.
fn opened<T: DeserializeOwned>(wa: &WaTx, session: &Key, table: Table) -> anyhow::Result<Vec<T>> {
    let cipher = Aes256Gcm::new(session.bytes().into());
    Ok(wa
        .scan(&[table as u8])?
        .into_iter()
        .filter_map(|(key, sealed)| open_row(&cipher, &key, &sealed))
        .filter_map(|row| serde_json::from_slice(&row.value).ok())
        .collect())
}

/// Which number each linked id the link has learned belongs to.
pub(crate) fn mappings(wa: &WaTx, session: &Key) -> anyhow::Result<Vec<LidPnMappingEntry>> {
    opened(wa, session, Table::Lid)
}

pub(crate) fn own_in(wa: &WaTx, names: &Key, session: &Key) -> anyhow::Result<Vec<[u8; HASH]>> {
    Ok(own(names, opened(wa, session, Table::Device)?.pop()))
}

/// Deletes what waits to be read of what is held: pending rows, found by their keys alone, and
/// the linked ids still to be looked up.
pub(crate) fn drop_waiting(wa: &WaTx, own: &[[u8; HASH]]) -> anyhow::Result<()> {
    for (key, _) in wa.scan(&[Table::Pending as u8])? {
        let Some((chat, sender)) = key.get(HELD_AS..).and_then(|k| k.split_at_checked(HASH)) else {
            continue;
        };
        if unkept(wa, own, chat, sender)? {
            wa.delete(&key)?;
        }
    }
    wa.drop_held_lids()
}

/// What `Tx::seal` sealed as `bound`, when the Session key still opens it.
pub(crate) fn unseal(session: &Key, bound: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let cipher = Aes256Gcm::new(session.bytes().into());
    Some(open_row(&cipher, bound, sealed)?.value)
}

fn open_row(cipher: &Aes256Gcm, key: &[u8], sealed: &[u8]) -> Option<Row> {
    let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
    let payload = Payload {
        msg: sealed,
        aad: key,
    };
    let plain = cipher.decrypt(&(*nonce).into(), payload).ok()?;
    let (length, rest) = plain.split_first_chunk::<4>()?;
    let (name, value) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
    Some(Row {
        name: name.to_vec(),
        value: value.to_vec(),
    })
}

fn jid(address: &str) -> Result<Jid> {
    address
        .parse()
        .map_err(|_| invalid("a stored message's address is not one"))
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
        let rows = Rows {
            store: Mutex::new(Kept::new(store)),
            cipher: Aes256Gcm::new(session.bytes().into()),
            hash_key: hmac(session.bytes(), b"brain whatsapp session row names"),
            names,
        };
        let device = rows.key(Table::Device, &[]);
        rows.read(|tx| tx.get(&device))?;
        Ok(SessionStore {
            rows: Arc::new(rows),
        })
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Rows) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let rows = self.rows.clone();
        tokio::task::spawn_blocking(move || f(&rows))
            .await
            .map_err(|e| StoreError::Database(Box::new(e)))?
    }

    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Tx) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T> {
        self.blocking(|rows| rows.read(f)).await
    }

    pub(crate) async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Tx) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T> {
        self.blocking(|rows| rows.write(f)).await
    }

    /// The linked ids still without a number, each under its hash and with how often it was
    /// looked up.
    pub async fn pending_lids(&self) -> Result<Vec<(Vec<u8>, String, u32)>> {
        self.read(|tx| {
            let waiting = tx.wa.pending_lids()?.into_iter();
            waiting
                .map(|waits| {
                    let lid = tx.session.open(&waits.hash, &waits.sealed)?.value;
                    Ok((waits.hash, String::from_utf8(lid)?, waits.tries))
                })
                .collect()
        })
        .await
    }

    /// Takes what a transaction deleted out of the log.
    pub(crate) async fn empty_log(&self) -> Result<()> {
        self.blocking(|rows| {
            let store = rows.store.lock().expect("the store's lock");
            store.look().and_then(Store::wa_empty_log).map_err(told)
        })
        .await
    }

    async fn value(&self, key: Vec<u8>) -> Result<Option<Vec<u8>>> {
        self.read(move |tx| Ok(tx.get(&key)?.map(|row| row.value)))
            .await
    }

    /// The values at `keys`, in their order, as one snapshot holds them.
    async fn values(&self, keys: Vec<Vec<u8>>) -> Result<Vec<Option<Vec<u8>>>> {
        self.read(move |tx| {
            keys.iter()
                .map(|key| Ok(tx.get(key)?.map(|row| row.value)))
                .collect()
        })
        .await
    }

    async fn json<T: DeserializeOwned + Send + 'static>(&self, key: Vec<u8>) -> Result<Option<T>> {
        self.read(move |tx| tx.json(&key)).await
    }

    async fn set_json(&self, key: Vec<u8>, value: &impl Serialize) -> Result<()> {
        let value = serde_json::to_vec(value).map_err(serialization)?;
        self.set(key, Vec::new(), value).await
    }

    async fn sweep(
        &self,
        prefix: Vec<u8>,
        keep: impl Fn(&[u8], &Row) -> anyhow::Result<bool> + Send + 'static,
    ) -> Result<u32> {
        self.write(move |tx| tx.sweep(&prefix, keep)).await
    }

    async fn set(&self, key: Vec<u8>, name: Vec<u8>, value: Vec<u8>) -> Result<()> {
        self.set_all(vec![(key, name, value)]).await
    }

    /// Puts each key's name and value, all of them or none.
    async fn set_all(&self, rows: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)>) -> Result<()> {
        self.write(move |tx| {
            for (key, name, value) in &rows {
                tx.put(key, name, value)?;
            }
            Ok(())
        })
        .await
    }

    async fn remove(&self, key: Vec<u8>) -> Result<()> {
        self.remove_all(vec![key]).await
    }

    /// Deletes the rows at `keys`, all of them or none.
    async fn remove_all(&self, keys: Vec<Vec<u8>>) -> Result<()> {
        self.write(move |tx| {
            for key in &keys {
                tx.delete(key)?;
            }
            Ok(())
        })
        .await
    }
}

impl Rows {
    fn read<T>(&self, f: impl FnOnce(&Tx) -> anyhow::Result<T>) -> Result<T> {
        let store = self.store.lock().expect("the store's lock");
        store
            .look()
            .and_then(|store| store.wa_read(|wa| f(&Tx { session: self, wa })))
            .map_err(told)
    }

    fn write<T>(&self, f: impl FnOnce(&Tx) -> anyhow::Result<T>) -> Result<T> {
        let store = self.store.lock().expect("the store's lock");
        store
            .look()
            .and_then(|store| store.wa_write(|wa| f(&Tx { session: self, wa })))
            .map_err(told)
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
        open_row(&self.cipher, key, sealed).ok_or_else(needs_link)
    }

    /// The row of a Signal session or identity, found again by its user.
    fn address_key(&self, table: Table, address: &str) -> Vec<u8> {
        self.key(table, &[user_of(address).as_bytes(), address.as_bytes()])
    }

    fn pending_key(&self, chat: &str, sender: &str, id: &str) -> Result<Vec<u8>> {
        let mut key = self.key(
            Table::Pending,
            &[chat.as_bytes(), id.as_bytes(), sender.as_bytes()],
        );
        for address in [chat, sender] {
            key.extend(chat_hash(&self.names, &jid(address)?));
        }
        Ok(key)
    }

    fn prekey_key(&self, id: u32) -> Vec<u8> {
        self.key(Table::PreKey, &[&id.to_be_bytes()])
    }

    fn sender_key_key(&self, address: &str) -> Vec<u8> {
        self.key(Table::SenderKey, &[address.as_bytes()])
    }

    fn device_list_key(&self, user: &str) -> Vec<u8> {
        self.key(Table::DeviceList, &[user.as_bytes()])
    }

    fn tc_token_key(&self, jid: &str) -> Vec<u8> {
        self.key(Table::TcToken, &[jid.as_bytes()])
    }

    fn mac_key(&self, name: &str, index_mac: &[u8]) -> Vec<u8> {
        self.key(Table::MutationMac, &[name.as_bytes(), index_mac])
    }

    fn base_key(&self, address: &str, message_id: &str) -> Vec<u8> {
        self.key(Table::BaseKey, &[address.as_bytes(), message_id.as_bytes()])
    }

    fn sent_key(&self, chat: &str, message_id: &str) -> Vec<u8> {
        self.key(Table::Sent, &[chat.as_bytes(), message_id.as_bytes()])
    }

    fn secret_key(&self, chat: &str, sender: &str, msg_id: &str) -> Vec<u8> {
        self.key(
            Table::MsgSecret,
            &[chat.as_bytes(), sender.as_bytes(), msg_id.as_bytes()],
        )
    }

    fn put_macs(&self, tx: &Tx, name: &str, macs: &[AppStateMutationMAC]) -> anyhow::Result<()> {
        for mac in macs {
            tx.put(&self.mac_key(name, &mac.index_mac), &[], &mac.value_mac)?;
        }
        Ok(())
    }

    fn delete_macs(&self, tx: &Tx, name: &str, index_macs: &[Vec<u8>]) -> anyhow::Result<()> {
        for index_mac in index_macs {
            tx.delete(&self.mac_key(name, index_mac))?;
        }
        Ok(())
    }
}

#[async_trait]
impl SignalStore for SessionStore {
    async fn put_identity(&self, address: &str, key: [u8; 32]) -> Result<()> {
        let at = self.rows.address_key(Table::Identity, address);
        self.set(at, address.into(), key.into()).await
    }

    async fn put_identities_batch(&self, identities: &[(Arc<str>, [u8; 32])]) -> Result<()> {
        let rows = identities.iter().map(|(address, key)| {
            let at = self.rows.address_key(Table::Identity, address);
            (at, address.as_bytes().to_vec(), key.to_vec())
        });
        self.set_all(rows.collect()).await
    }

    async fn load_identity(&self, address: &str) -> Result<Option<[u8; 32]>> {
        let at = self.rows.address_key(Table::Identity, address);
        self.value(at)
            .await?
            .map(|v| v.try_into().map_err(|_| invalid("an identity is 32 bytes")))
            .transpose()
    }

    async fn delete_identity(&self, address: &str) -> Result<()> {
        let at = self.rows.address_key(Table::Identity, address);
        self.remove(at).await
    }

    async fn delete_identities_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        let keys = addresses
            .iter()
            .map(|address| self.rows.address_key(Table::Identity, address));
        self.remove_all(keys.collect()).await
    }

    async fn get_session(&self, address: &str) -> Result<Option<Bytes>> {
        let at = self.rows.address_key(Table::Session, address);
        Ok(self.value(at).await?.map(Bytes::from))
    }

    async fn put_session(&self, address: &str, session: &[u8]) -> Result<()> {
        let at = self.rows.address_key(Table::Session, address);
        self.set(at, address.into(), session.into()).await
    }

    async fn put_sessions_batch(&self, sessions: &[(Arc<str>, Bytes)]) -> Result<()> {
        let rows = sessions.iter().map(|(address, session)| {
            let at = self.rows.address_key(Table::Session, address);
            (at, address.as_bytes().to_vec(), session.to_vec())
        });
        self.set_all(rows.collect()).await
    }

    async fn get_sessions_batch(&self, addresses: &[Arc<str>]) -> Result<Vec<(Arc<str>, Bytes)>> {
        let keys = addresses
            .iter()
            .map(|address| self.rows.address_key(Table::Session, address));
        let held = self.values(keys.collect()).await?;
        Ok(addresses
            .iter()
            .zip(held)
            .filter_map(|(address, value)| Some((address.clone(), value?.into())))
            .collect())
    }

    async fn delete_session(&self, address: &str) -> Result<()> {
        let at = self.rows.address_key(Table::Session, address);
        self.remove(at).await
    }

    async fn delete_sessions_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        let keys = addresses
            .iter()
            .map(|address| self.rows.address_key(Table::Session, address));
        self.remove_all(keys.collect()).await
    }

    async fn has_signal_state_for_user(&self, user: &str) -> Result<bool> {
        let tables = [Table::Session, Table::Identity];
        let theirs = tables.map(|table| self.rows.key(table, &[user.as_bytes()]));
        self.read(move |tx| {
            for prefix in theirs {
                if !tx.scan(&prefix)?.is_empty() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .await
    }

    async fn get_signal_addresses_for_user(&self, user: &str) -> Result<Vec<Arc<str>>> {
        let hashed = hmac(&self.rows.hash_key, user.as_bytes());
        let tables = [Table::Session, Table::Identity];
        let theirs = tables.map(|table| self.rows.key(table, &[user.as_bytes()]));
        self.read(move |tx| {
            let mut found = BTreeSet::new();
            for prefix in theirs {
                for (_, row) in tx.scan(&prefix)? {
                    found.insert(Arc::from(text(&row.name)?));
                }
            }
            // The user's hash follows the group's in these keys.
            for (key, row) in tx.scan(&tx.session.key(Table::SenderKeyDevice, &[]))? {
                if key[1 + HASH..].starts_with(&hashed) {
                    found.insert(Arc::from(text(&row.name)?));
                }
            }
            Ok(found.into_iter().collect())
        })
        .await
    }

    async fn store_prekey(&self, id: u32, record: &[u8], _uploaded: bool) -> Result<()> {
        let at = self.rows.prekey_key(id);
        self.set(at, id.to_be_bytes().into(), record.into()).await
    }

    async fn store_prekeys_batch(&self, keys: &[(u32, Bytes)], _uploaded: bool) -> Result<()> {
        let rows = keys.iter().map(|(id, record)| {
            let name = id.to_be_bytes().to_vec();
            (self.rows.prekey_key(*id), name, record.to_vec())
        });
        self.set_all(rows.collect()).await
    }

    async fn load_prekey(&self, id: u32) -> Result<Option<Bytes>> {
        let at = self.rows.prekey_key(id);
        Ok(self.value(at).await?.map(Bytes::from))
    }

    async fn load_prekeys_batch(&self, ids: &[u32]) -> Result<Vec<(u32, Bytes)>> {
        let keys = ids.iter().map(|&id| self.rows.prekey_key(id));
        let held = self.values(keys.collect()).await?;
        Ok(ids
            .iter()
            .zip(held)
            .filter_map(|(&id, value)| Some((id, value?.into())))
            .collect())
    }

    // Nothing asks which prekeys were uploaded.
    async fn mark_prekeys_uploaded(&self, _ids: &[u32]) -> Result<()> {
        Ok(())
    }

    async fn remove_prekey(&self, id: u32) -> Result<()> {
        let at = self.rows.prekey_key(id);
        self.remove(at).await
    }

    async fn remove_prekeys_batch(&self, ids: &[u32]) -> Result<()> {
        let keys = ids.iter().map(|&id| self.rows.prekey_key(id));
        self.remove_all(keys.collect()).await
    }

    async fn get_max_prekey_id(&self) -> Result<u32> {
        let all = self.rows.key(Table::PreKey, &[]);
        self.read(move |tx| {
            let mut max = 0;
            for (_, row) in tx.scan(&all)? {
                max = max.max(id_of(&row.name)?);
            }
            Ok(max)
        })
        .await
    }

    async fn store_signed_prekey(&self, id: u32, record: &[u8]) -> Result<()> {
        let id = id.to_be_bytes();
        let at = self.rows.key(Table::SignedPreKey, &[&id]);
        self.set(at, id.into(), record.into()).await
    }

    async fn load_signed_prekey(&self, id: u32) -> Result<Option<Vec<u8>>> {
        let at = self.rows.key(Table::SignedPreKey, &[&id.to_be_bytes()]);
        self.value(at).await
    }

    async fn load_all_signed_prekeys(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        let all = self.rows.key(Table::SignedPreKey, &[]);
        self.read(move |tx| {
            tx.scan(&all)?
                .into_iter()
                .map(|(_, row)| Ok((id_of(&row.name)?, row.value)))
                .collect()
        })
        .await
    }

    async fn remove_signed_prekey(&self, id: u32) -> Result<()> {
        let at = self.rows.key(Table::SignedPreKey, &[&id.to_be_bytes()]);
        self.remove(at).await
    }

    async fn put_sender_key(&self, address: &str, record: &[u8]) -> Result<()> {
        let at = self.rows.sender_key_key(address);
        self.set(at, Vec::new(), record.into()).await
    }

    async fn put_sender_keys_batch(&self, sender_keys: &[(Arc<str>, Bytes)]) -> Result<()> {
        let rows = sender_keys.iter().map(|(address, record)| {
            let at = self.rows.sender_key_key(address);
            (at, Vec::new(), record.to_vec())
        });
        self.set_all(rows.collect()).await
    }

    async fn get_sender_key(&self, address: &str) -> Result<Option<Vec<u8>>> {
        let at = self.rows.sender_key_key(address);
        self.value(at).await
    }

    async fn delete_sender_key(&self, address: &str) -> Result<()> {
        let at = self.rows.sender_key_key(address);
        self.remove(at).await
    }

    async fn delete_sender_keys_batch(&self, addresses: &[Arc<str>]) -> Result<()> {
        let keys = addresses
            .iter()
            .map(|address| self.rows.sender_key_key(address));
        self.remove_all(keys.collect()).await
    }
}

// No chat labels are kept: brain reads none, and the trait's defaults say so.
#[async_trait]
impl AppSyncStore for SessionStore {
    async fn get_sync_key(&self, key_id: &[u8]) -> Result<Option<AppStateSyncKey>> {
        let at = self.rows.key(Table::SyncKey, &[key_id]);
        self.json(at).await
    }

    async fn set_sync_key(&self, key_id: &[u8], key: AppStateSyncKey) -> Result<()> {
        let at = self.rows.key(Table::SyncKey, &[key_id]);
        let latest = self.rows.key(Table::LatestSyncKey, &[]);
        let key_id = key_id.to_vec();
        self.write(move |tx| {
            tx.put_json(&at, &[], &key)?;
            tx.put(&latest, &[], &key_id)
        })
        .await
    }

    async fn get_latest_sync_key_id(&self) -> Result<Option<Vec<u8>>> {
        let at = self.rows.key(Table::LatestSyncKey, &[]);
        self.value(at).await
    }

    async fn get_version(&self, name: &str) -> Result<Option<HashState>> {
        let at = self.rows.key(Table::Version, &[name.as_bytes()]);
        self.json(at).await
    }

    async fn set_version(&self, name: &str, state: HashState) -> Result<()> {
        let at = self.rows.key(Table::Version, &[name.as_bytes()]);
        self.set_json(at, &state).await
    }

    async fn delete_version(&self, name: &str) -> Result<()> {
        let at = self.rows.key(Table::Version, &[name.as_bytes()]);
        self.remove(at).await
    }

    async fn put_mutation_macs(
        &self,
        name: &str,
        _version: u64,
        mutations: &[AppStateMutationMAC],
    ) -> Result<()> {
        let (name, mutations) = (name.to_owned(), mutations.to_vec());
        self.write(move |tx| tx.session.put_macs(tx, &name, &mutations))
            .await
    }

    async fn get_mutation_mac(&self, name: &str, index_mac: &[u8]) -> Result<Option<Vec<u8>>> {
        let at = self.rows.mac_key(name, index_mac);
        self.value(at).await
    }

    async fn get_mutation_macs(
        &self,
        name: &str,
        index_macs: &[[u8; 32]],
    ) -> Result<HashMap<[u8; 32], Vec<u8>>> {
        let keys = index_macs
            .iter()
            .map(|index_mac| self.rows.mac_key(name, index_mac));
        let held = self.values(keys.collect()).await?;
        Ok(index_macs
            .iter()
            .zip(held)
            .filter_map(|(&index_mac, value)| Some((index_mac, value?)))
            .collect())
    }

    async fn delete_mutation_macs(&self, name: &str, index_macs: &[Vec<u8>]) -> Result<()> {
        let (name, index_macs) = (name.to_owned(), index_macs.to_vec());
        self.write(move |tx| tx.session.delete_macs(tx, &name, &index_macs))
            .await
    }

    async fn clear_mutation_macs(&self, name: &str) -> Result<()> {
        let all = self.rows.key(Table::MutationMac, &[name.as_bytes()]);
        self.sweep(all, |_, _| Ok(false)).await?;
        Ok(())
    }

    async fn commit_patch(
        &self,
        name: &str,
        state: HashState,
        removed_index_macs: &[Vec<u8>],
        added: &[AppStateMutationMAC],
    ) -> Result<()> {
        let at = self.rows.key(Table::Version, &[name.as_bytes()]);
        let name = name.to_owned();
        let (removed, added) = (removed_index_macs.to_vec(), added.to_vec());
        self.write(move |tx| {
            tx.put_json(&at, &[], &state)?;
            tx.session.delete_macs(tx, &name, &removed)?;
            tx.session.put_macs(tx, &name, &added)
        })
        .await
    }

    async fn commit_snapshot_with_labels(
        &self,
        name: &str,
        state: HashState,
        mutation_macs: &[AppStateMutationMAC],
        _label_commit: Option<LabelCommit<'_>>,
    ) -> Result<()> {
        let at = self.rows.key(Table::Version, &[name.as_bytes()]);
        let all = self.rows.key(Table::MutationMac, &[name.as_bytes()]);
        let (name, macs) = (name.to_owned(), mutation_macs.to_vec());
        self.write(move |tx| {
            tx.sweep(&all, |_, _| Ok(false))?;
            tx.session.put_macs(tx, &name, &macs)?;
            tx.put_json(&at, &[], &state)
        })
        .await
    }
}

#[async_trait]
impl ProtocolStore for SessionStore {
    async fn get_sender_key_devices(&self, group_jid: &str) -> Result<Vec<(String, bool)>> {
        let all = self
            .rows
            .key(Table::SenderKeyDevice, &[group_jid.as_bytes()]);
        self.read(move |tx| {
            tx.scan(&all)?
                .into_iter()
                .map(|(_, row)| Ok((text(&row.name)?.to_owned(), row.value == [1])))
                .collect()
        })
        .await
    }

    async fn set_sender_key_status(&self, group_jid: &str, entries: &[(&str, bool)]) -> Result<()> {
        let rows: Vec<_> = entries
            .iter()
            .map(|&(device, has_key)| {
                let at = self.rows.key(
                    Table::SenderKeyDevice,
                    &[
                        group_jid.as_bytes(),
                        user_of(device).as_bytes(),
                        device.as_bytes(),
                    ],
                );
                (at, device.to_owned(), has_key)
            })
            .collect();
        self.write(move |tx| {
            for (at, device, has_key) in rows {
                tx.put(&at, device.as_bytes(), &[u8::from(has_key)])?;
            }
            Ok(())
        })
        .await
    }

    async fn clear_sender_key_devices(&self, group_jid: &str) -> Result<()> {
        let all = self
            .rows
            .key(Table::SenderKeyDevice, &[group_jid.as_bytes()]);
        self.sweep(all, |_, _| Ok(false)).await?;
        Ok(())
    }

    async fn delete_sender_key_device_rows(&self, device_jids: &[&str]) -> Result<()> {
        let gone: Vec<_> = device_jids
            .iter()
            .map(|device| hmac(&self.rows.hash_key, device.as_bytes()))
            .collect();
        let all = self.rows.key(Table::SenderKeyDevice, &[]);
        self.sweep(all, move |key, _| {
            Ok(!gone.iter().any(|device| key.ends_with(device)))
        })
        .await?;
        Ok(())
    }

    async fn clear_all_sender_key_devices(&self) -> Result<()> {
        let all = self.rows.key(Table::SenderKeyDevice, &[]);
        self.sweep(all, |_, _| Ok(false)).await?;
        Ok(())
    }

    async fn get_lid_mapping(&self, lid: &str) -> Result<Option<LidPnMappingEntry>> {
        let at = self.rows.key(Table::Lid, &[lid.as_bytes()]);
        self.json(at).await
    }

    async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> {
        let at = self.rows.key(Table::Pn, &[phone.as_bytes()]);
        self.read(move |tx| {
            let Some(lid) = tx.get(&at)? else {
                return Ok(None);
            };
            tx.json(&tx.session.key(Table::Lid, &[&lid.value]))
        })
        .await
    }

    async fn put_lid_mapping(&self, entry: &LidPnMappingEntry) -> Result<()> {
        self.put_lid_mappings(std::slice::from_ref(entry)).await
    }

    async fn put_lid_mappings(&self, entries: &[LidPnMappingEntry]) -> Result<()> {
        let entries = entries.to_vec();
        let took = self
            .write(move |tx| {
                let now = Timestamp::from_second(now_secs())?;
                let [mut gained, mut took] = [false; 2];
                for entry in &entries {
                    let (held, words) = tx.learned(&entry.lid, &entry.phone_number, now)?;
                    gained |= held;
                    took |= words;
                    let at = tx.session.key(Table::Lid, &[entry.lid.as_bytes()]);
                    // The number this linked id had before no longer leads to it.
                    if let Some(old) = tx.json::<LidPnMappingEntry>(&at)? {
                        tx.delete(&tx.session.key(Table::Pn, &[old.phone_number.as_bytes()]))?;
                    }
                    let phone = tx.session.key(Table::Pn, &[entry.phone_number.as_bytes()]);
                    tx.put(&phone, &[], entry.lid.as_bytes())?;
                    tx.put_json(&at, &[], entry)?;
                }
                if gained {
                    drop_waiting(tx.wa, &tx.own()?)?;
                }
                Ok(took)
            })
            .await?;
        // What a company's hold deleted leaves the log too, and what an edit or a delete took.
        if took {
            self.empty_log().await?;
        }
        Ok(())
    }

    async fn get_all_lid_mappings(&self) -> Result<Vec<LidPnMappingEntry>> {
        let all = self.rows.key(Table::Lid, &[]);
        self.read(move |tx| {
            tx.scan(&all)?
                .into_iter()
                .map(|(_, row)| Ok(serde_json::from_slice(&row.value).map_err(serialization)?))
                .collect()
        })
        .await
    }

    async fn save_base_key(&self, address: &str, message_id: &str, base_key: &[u8]) -> Result<()> {
        let at = self.rows.base_key(address, message_id);
        self.set(at, Vec::new(), dated(now_secs(), base_key)).await
    }

    async fn has_same_base_key(
        &self,
        address: &str,
        message_id: &str,
        current_base_key: &[u8],
    ) -> Result<bool> {
        let at = self.rows.base_key(address, message_id);
        let Some(saved) = self.value(at).await? else {
            return Ok(false);
        };
        Ok(undated(&saved)?.1 == current_base_key)
    }

    async fn delete_base_key(&self, address: &str, message_id: &str) -> Result<()> {
        let at = self.rows.base_key(address, message_id);
        self.remove(at).await
    }

    async fn delete_expired_base_keys(&self, cutoff_timestamp: i64) -> Result<u32> {
        let all = self.rows.key(Table::BaseKey, &[]);
        self.sweep(all, move |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
        .await
    }

    async fn update_device_list(&self, record: DeviceListRecord) -> Result<()> {
        let at = self.rows.device_list_key(&record.user);
        self.set_json(at, &record).await
    }

    async fn update_device_lists(&self, records: Vec<DeviceListRecord>) -> Result<()> {
        let rows = records.iter().map(|record| {
            let at = self.rows.device_list_key(&record.user);
            let value = serde_json::to_vec(record).map_err(serialization)?;
            Ok((at, Vec::new(), value))
        });
        self.set_all(rows.collect::<Result<_>>()?).await
    }

    async fn get_devices(&self, user: &str) -> Result<Option<DeviceListRecord>> {
        let at = self.rows.device_list_key(user);
        self.json(at).await
    }

    async fn get_devices_batch(&self, users: &[&str]) -> Result<Vec<DeviceListRecord>> {
        let keys = users.iter().map(|user| self.rows.device_list_key(user));
        let held = self.values(keys.collect()).await?;
        held.into_iter()
            .flatten()
            .map(|value| serde_json::from_slice(&value).map_err(serialization))
            .collect()
    }

    async fn delete_devices(&self, user: &str) -> Result<()> {
        let at = self.rows.device_list_key(user);
        self.remove(at).await
    }

    async fn get_group_metadata(&self, group_jid: &str) -> Result<Option<Vec<u8>>> {
        let at = self.rows.key(Table::Group, &[group_jid.as_bytes()]);
        self.value(at).await
    }

    async fn put_group_metadata(&self, group_jid: &str, blob: &[u8]) -> Result<()> {
        let at = self.rows.key(Table::Group, &[group_jid.as_bytes()]);
        self.set(at, Vec::new(), blob.into()).await
    }

    async fn delete_group_metadata(&self, group_jid: &str) -> Result<()> {
        let at = self.rows.key(Table::Group, &[group_jid.as_bytes()]);
        self.remove(at).await
    }

    async fn get_tc_token(&self, jid: &str) -> Result<Option<TcTokenEntry>> {
        let at = self.rows.tc_token_key(jid);
        self.json(at).await
    }

    async fn get_tc_tokens(&self, jids: &[String]) -> Result<Vec<Option<TcTokenEntry>>> {
        let keys = jids.iter().map(|jid| self.rows.tc_token_key(jid));
        let held = self.values(keys.collect()).await?;
        held.into_iter()
            .map(|value| {
                value
                    .map(|v| serde_json::from_slice(&v).map_err(serialization))
                    .transpose()
            })
            .collect()
    }

    /// When a token was last given to a contact is never kept: finding one, the port gives them
    /// a fresh one when their identity changes, and brain writes to no one. What a contact gave
    /// this account is kept whole.
    async fn put_tc_token(&self, jid: &str, entry: &TcTokenEntry) -> Result<()> {
        let at = self.rows.tc_token_key(jid);
        let entry = TcTokenEntry {
            sender_timestamp: None,
            ..entry.clone()
        };
        let value = serde_json::to_vec(&entry).map_err(serialization)?;
        self.set(at, jid.into(), value).await
    }

    async fn delete_tc_token(&self, jid: &str) -> Result<()> {
        let at = self.rows.tc_token_key(jid);
        self.remove(at).await
    }

    async fn get_all_tc_token_jids(&self) -> Result<Vec<String>> {
        let all = self.rows.key(Table::TcToken, &[]);
        self.read(move |tx| {
            tx.scan(&all)?
                .into_iter()
                .map(|(_, row)| Ok(text(&row.name)?.to_owned()))
                .collect()
        })
        .await
    }

    async fn delete_expired_tc_tokens(&self, token_cutoff: i64, _: i64) -> Result<u32> {
        let all = self.rows.key(Table::TcToken, &[]);
        self.sweep(all, move |_, row| {
            let entry: TcTokenEntry = serde_json::from_slice(&row.value).map_err(serialization)?;
            Ok(!entry.token.is_empty() && entry.token_timestamp >= token_cutoff)
        })
        .await
    }

    /// Not kept, as `put_tc_token` says.
    async fn touch_tc_token_sender_timestamp(&self, _: &str, _: i64) -> Result<()> {
        Ok(())
    }

    /// Read, changed and written in one transaction, so an older token never lands on a newer.
    async fn store_received_tc_token(
        &self,
        jid: &str,
        token: &[u8],
        token_timestamp: i64,
    ) -> Result<()> {
        let key = self.rows.tc_token_key(jid);
        let (jid, token) = (jid.to_owned(), token.to_vec());
        self.write(move |tx| {
            let mut entry = tx.json(&key)?.unwrap_or(TcTokenEntry {
                token: Vec::new(),
                token_timestamp,
                sender_timestamp: None,
            });
            if entry.token.is_empty() || token_timestamp >= entry.token_timestamp {
                entry.token = token;
                entry.token_timestamp = token_timestamp;
            }
            tx.put_json(&key, jid.as_bytes(), &entry)
        })
        .await
    }

    async fn store_sent_message(
        &self,
        chat_jid: &str,
        message_id: &str,
        payload: &[u8],
    ) -> Result<()> {
        let at = self.rows.sent_key(chat_jid, message_id);
        self.set(at, Vec::new(), dated(now_secs(), payload)).await
    }

    async fn get_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        let at = self.rows.sent_key(chat_jid, message_id);
        let Some(held) = self.value(at).await? else {
            return Ok(None);
        };
        Ok(Some(undated(&held)?.1.to_vec()))
    }

    async fn take_sent_message(&self, chat_jid: &str, message_id: &str) -> Result<Option<Vec<u8>>> {
        let at = self.rows.sent_key(chat_jid, message_id);
        self.write(move |tx| {
            let Some(row) = tx.get(&at)? else {
                return Ok(None);
            };
            tx.delete(&at)?;
            Ok(Some(undated(&row.value)?.1.to_vec()))
        })
        .await
    }

    async fn delete_expired_sent_messages(&self, cutoff_timestamp: i64) -> Result<u32> {
        let all = self.rows.key(Table::Sent, &[]);
        self.sweep(all, move |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
        .await
    }

    async fn store_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
        message: &[u8],
    ) -> Result<()> {
        let row = PendingInboundRow {
            chat,
            sender,
            id,
            message,
        };
        self.store_pending_inbound_batch(&[row]).await
    }

    async fn store_pending_inbound_batch(&self, rows: &[PendingInboundRow<'_>]) -> Result<()> {
        let rows = rows
            .iter()
            .map(|row| {
                let at = self.rows.pending_key(row.chat, row.sender, row.id)?;
                let (chat, sender) = (row.chat.to_owned(), row.sender.to_owned());
                Ok((at, chat, sender, row.message.to_vec()))
            })
            .collect::<Result<Vec<_>>>()?;
        self.write(move |tx| {
            for (at, chat, sender, message) in &rows {
                if tx.unkept(chat, sender)? {
                    tx.delete(at)?;
                } else {
                    tx.put(at, sender.as_bytes(), &dated(now_secs(), message))?;
                }
            }
            Ok(())
        })
        .await
    }

    async fn get_pending_inbound(
        &self,
        chat: &str,
        sender: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>> {
        let at = self.rows.pending_key(chat, sender, id)?;
        let sender = sender.to_owned();
        self.read(move |tx| tx.pending(&at, &sender, usize::MAX))
            .await
    }

    async fn delete_pending_inbound(&self, chat: &str, sender: &str, id: &str) -> Result<()> {
        let at = self.rows.pending_key(chat, sender, id)?;
        self.remove(at).await
    }

    async fn delete_pending_inbound_batch(&self, keys: &[PendingInboundKey<'_>]) -> Result<()> {
        let keys = keys
            .iter()
            .map(|key| self.rows.pending_key(key.chat, key.sender, key.id));
        self.remove_all(keys.collect::<Result<_>>()?).await
    }

    async fn delete_expired_pending_inbound(&self, cutoff_timestamp: i64) -> Result<u32> {
        let all = self.rows.key(Table::Pending, &[]);
        self.sweep(all, move |_, row| {
            Ok(undated(&row.value)?.0 >= cutoff_timestamp)
        })
        .await
    }

    async fn read_pending_inbound_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<PendingInboundRecord>> {
        let at = self.rows.pending_key(key.chat, key.sender, key.id)?;
        let sender = key.sender.to_owned();
        self.read(move |tx| {
            // The lease goes with the work, so it is held until the read is over.
            let bytes = tx.pending(&at, &sender, max_bytes)?;
            Ok(bytes.map(|bytes| PendingInboundRecord::new(bytes, lease)))
        })
        .await
    }

    async fn read_pending_inbound_group_bounded(
        &self,
        key: PendingInboundKey<'_>,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<Option<(String, PendingInboundRecord)>> {
        let both = self
            .rows
            .key(Table::Pending, &[key.chat.as_bytes(), key.id.as_bytes()]);
        let [chat, asked, id] = [key.chat, key.sender, key.id].map(str::to_owned);
        self.read(move |tx| {
            let rows = tx.wa.scan(&both)?;
            if rows.len() > GROUP_SENDERS {
                return Err(invalid("a group message has too many pending senders").into());
            }
            let longest = max_bytes.saturating_add(SENDER_BYTES);
            for (_, sealed) in &rows {
                within(sealed.len().saturating_sub(PENDING_OVERHEAD), longest)?;
            }
            // Only the names are kept, so no more than one message is open at a time.
            let names = rows
                .iter()
                .map(|(key, sealed)| Ok(tx.session.open(key, sealed)?.name))
                .collect::<Result<Vec<_>>>()?;
            let mut senders = names.iter().map(|name| text(name).ok());
            let Some(sender) = pending_group_sender(&mut senders, &asked)? else {
                return Ok(None);
            };
            let at = tx.session.pending_key(&chat, &sender, &id)?;
            Ok(tx
                .pending(&at, &sender, max_bytes)?
                .map(|bytes| (sender, PendingInboundRecord::new(bytes, lease))))
        })
        .await
    }

    async fn replace_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        replacement: PendingInboundPayload,
        max_bytes: usize,
    ) -> Result<PendingInboundMutation> {
        within(replacement.bytes().len(), max_bytes)?;
        let at = self.rows.pending_key(key.chat, key.sender, key.id)?;
        let (chat, sender) = (key.chat.to_owned(), key.sender.to_owned());
        self.write(move |tx| {
            if tx.unkept(&chat, &sender)? {
                tx.delete(&at)?;
                return Ok(PendingInboundMutation::Applied);
            }
            let stored = tx.revision(&at, &sender, max_bytes)?;
            if stored == replacement.revision() {
                return Ok(PendingInboundMutation::Applied);
            }
            if stored != expected {
                return Ok(PendingInboundMutation::Conflict);
            }
            let value = dated(now_secs(), replacement.bytes());
            tx.put(&at, sender.as_bytes(), &value)?;
            Ok(PendingInboundMutation::Applied)
        })
        .await
    }

    async fn delete_pending_inbound_if(
        &self,
        key: PendingInboundKey<'_>,
        expected: PendingInboundRevision,
        max_bytes: usize,
        lease: PendingInboundLease,
    ) -> Result<PendingInboundMutation> {
        let at = self.rows.pending_key(key.chat, key.sender, key.id)?;
        let (chat, sender) = (key.chat.to_owned(), key.sender.to_owned());
        self.write(move |tx| {
            // Held until the delete is over, whoever is still waiting for it.
            let _lease = lease;
            if !tx.unkept(&chat, &sender)? && tx.revision(&at, &sender, max_bytes)? != expected {
                return Ok(PendingInboundMutation::Conflict);
            }
            tx.delete(&at)?;
            Ok(PendingInboundMutation::Applied)
        })
        .await
    }
}

#[async_trait]
impl MsgSecretStore for SessionStore {
    async fn put_msg_secrets(&self, entries: Vec<MsgSecretEntry>) -> Result<usize> {
        self.write(move |tx| {
            for entry in &entries {
                let names = &tx.session.names;
                let (chat, sender) = (jid(&entry.chat)?, jid(&entry.sender)?);
                if hold::is_held_in(tx.wa, names, &chat, &sender)? {
                    continue;
                }
                let at = tx
                    .session
                    .secret_key(&entry.chat, &entry.sender, &entry.msg_id);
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
        .await
    }

    async fn get_stored_msg_secret(
        &self,
        chat: &str,
        sender: &str,
        msg_id: &str,
    ) -> Result<Option<StoredMessageSecret>> {
        let at = self.rows.secret_key(chat, sender, msg_id);
        let Some(held) = self.value(at).await? else {
            return Ok(None);
        };
        let (_, message_ts, secret) = secret_row(&held)?;
        StoredMessageSecret::from_stored_bytes(secret, message_ts).map(Some)
    }

    async fn delete_expired_msg_secrets(&self, cutoff_timestamp: i64) -> Result<u32> {
        let all = self.rows.key(Table::MsgSecret, &[]);
        self.sweep(all, move |_, row| {
            let (expires_at, ..) = secret_row(&row.value)?;
            Ok(expires_at == 0 || expires_at > cutoff_timestamp)
        })
        .await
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
        let at = self.rows.key(Table::Device, &[]);
        self.set_json(at, device).await
    }

    async fn load(&self) -> Result<Option<Device>> {
        let at = self.rows.key(Table::Device, &[]);
        let device: Option<Device> = self.json(at).await?;
        // The port serializes no device props, so a store puts its defaults back, or the
        // device would register with none.
        Ok(device.map(|mut device| {
            device.device_props = default_device_props();
            device
        }))
    }

    async fn exists(&self) -> Result<bool> {
        let at = self.rows.key(Table::Device, &[]);
        Ok(self.value(at).await?.is_some())
    }

    async fn create(&self) -> Result<i32> {
        let at = self.rows.key(Table::Device, &[]);
        self.write(move |tx| {
            if tx.get(&at)?.is_none() {
                tx.put_json(&at, &[], &Device::new())?;
            }
            // One account, so one device.
            Ok(1)
        })
        .await
    }
}
