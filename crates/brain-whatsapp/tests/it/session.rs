//! The port's storage over brain's store, with a fake Keychain and synthetic addresses.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store};
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use brain_whatsapp::{NeedsLink, SessionStore, chat_hash};
use bytes::Bytes;
use rusqlite::Connection;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::events::InboundMessage;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::InMemoryBackend;
use whatsapp_rust::wacore::store::error::StoreError;
use whatsapp_rust::wacore::store::traits::{
    AppStateSyncKey, Backend, DeviceInfo, DeviceListRecord, DeviceStore, LidPnMappingEntry,
    MsgSecretEntry, PackedPreKeys, PendingInboundKey, PendingInboundLease, PendingInboundMutation,
    PendingInboundPayload, PendingInboundRevision, PendingInboundRow, ProtocolStore, SignalStore,
    TcTokenEntry,
};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::{HookResult, InboundDurabilityHook, Jid, NodeBuilder, Server};

use crate::fake_server::{DEADLINE, FakeServer, OWN_NUMBER, client_of, linked_device_on};
use crate::gate::{first_message, read};

const SESSION_KEY: [u8; 32] = [0x11; 32];
const NAMES_KEY: [u8; 32] = [0x22; 32];
const ADDRESS: &str = "15550001111@s.whatsapp.net";

/// A Keychain that holds the two keys and nothing else.
struct Held([u8; 32]);

impl Keychain for Held {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        Ok(match item {
            Item::Session => self.0.to_vec(),
            Item::Names => NAMES_KEY.to_vec(),
        })
    }

    fn write(&self, _: Item, _: &[u8]) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }

    fn delete(&self, _: Item) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }
}

fn key(item: Item) -> Key {
    Held(SESSION_KEY).get(item).unwrap()
}

/// A data folder with an empty store, as setup leaves it.
fn data() -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(files::STORE);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    data
}

fn open(data: &tempfile::TempDir) -> SessionStore {
    let store = Store::open(data.path()).unwrap();
    SessionStore::new(store, key(Item::Session), key(Item::Names)).unwrap()
}

fn raw(data: &tempfile::TempDir) -> Connection {
    Connection::open(data.path().join(files::STORE)).unwrap()
}

/// Every row of the port's storage as it lies in the file.
fn rows(data: &tempfile::TempDir) -> Vec<(Vec<u8>, Vec<u8>)> {
    raw(data)
        .prepare("SELECT key, value FROM wa_session ORDER BY key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn device() -> Device {
    let mut device = Device::new();
    device.pn = Some("15550000001:3@s.whatsapp.net".parse::<Jid>().unwrap());
    device.lid = Some("100000000000001:3@lid".parse::<Jid>().unwrap());
    device.push_name = "Synthetic Push Name".to_owned();
    device
}

/// One device for every backend the script runs against, since a new one has new keys.
fn device_of_the_script() -> Device {
    static DEVICE: std::sync::LazyLock<Device> = std::sync::LazyLock::new(device);
    DEVICE.clone()
}

fn shape(device: &Device) -> serde_json::Value {
    serde_json::to_value(device).unwrap()
}

#[tokio::test]
async fn session_round_trips_through_encryption() {
    let data = data();
    let store = open(&data);
    assert!(store.load().await.unwrap().is_none());
    assert!(!store.exists().await.unwrap());
    assert_eq!(store.create().await.unwrap(), 1);
    assert!(store.exists().await.unwrap());

    let device = device();
    store.save(&device).await.unwrap();
    store.create().await.unwrap();
    store.put_session(ADDRESS, b"ratchet bytes").await.unwrap();
    store.put_identity(ADDRESS, [9; 32]).await.unwrap();

    // The same value written again is sealed under a new nonce.
    let before = rows(&data);
    store.put_session(ADDRESS, b"ratchet bytes").await.unwrap();
    let after = rows(&data);
    assert_eq!(before.len(), after.len());
    assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);

    drop(store);
    let store = open(&data);
    let loaded = store.load().await.unwrap().unwrap();
    assert_eq!(shape(&loaded), shape(&device));
    assert_eq!(
        store.get_session(ADDRESS).await.unwrap().as_deref(),
        Some(&b"ratchet bytes"[..])
    );
    assert_eq!(store.load_identity(ADDRESS).await.unwrap(), Some([9; 32]));
}

/// Every file under `dir`, joined.
fn all_bytes(dir: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(all_bytes(&path));
        } else {
            out.extend(fs::read(path).unwrap());
        }
    }
    out
}

fn found(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn key_and_session_bytes_appear_nowhere() {
    let data = data();
    let store = open(&data);
    store.save(&device()).await.unwrap();
    store
        .put_session(ADDRESS, b"plain ratchet bytes")
        .await
        .unwrap();
    store.put_identity(ADDRESS, [0x5a; 32]).await.unwrap();
    store
        .put_sender_key("120363000000000001@g.us:15550001111", b"plain sender key")
        .await
        .unwrap();

    // And through every other method, deletes included.
    script(&store).await;
    store
        .store_pending_inbound(G, ADDRESS, "kept", b"plain pending words")
        .await
        .unwrap();

    // Read while the store is open, so the log beside it is read too.
    let files = all_bytes(data.path());
    assert!(found(&files, b"wa_session"), "the store was not read");
    for secret in [
        &SESSION_KEY[..],
        &NAMES_KEY[..],
        b"plain ratchet bytes",
        b"plain sender key",
        b"plain pending words",
        b"second",
        &[0x5a; 32],
        ADDRESS.as_bytes(),
        b"15550001111",
        b"15550000001",
        b"100000000000001",
        b"120363000000000001",
        b"120363000000000002",
        b"1555000@",
        b"15550003333",
        b"Synthetic Push Name",
    ] {
        assert!(!found(&files, secret), "{secret:?} is in the store's files");
    }
}

#[tokio::test]
async fn a_rows_name_hashes_differently_under_another_session_key() {
    let mine = data();
    let theirs = data();
    let other = Held([0x33; 32]).get(Item::Session).unwrap();
    let store = Store::open(theirs.path()).unwrap();
    let theirs_store = SessionStore::new(store, other, key(Item::Names)).unwrap();

    let row = session_row(&mine, &open(&mine), ADDRESS).await;
    assert_ne!(row, session_row(&theirs, &theirs_store, ADDRESS).await);
}

fn needs_link<T: std::fmt::Debug>(result: Result<T, StoreError>) -> bool {
    matches!(&result, Err(StoreError::Database(source)) if source.is::<NeedsLink>())
}

/// Puts the session of `address`, and says which row it went to.
async fn session_row(data: &tempfile::TempDir, store: &SessionStore, address: &str) -> Vec<u8> {
    let before = rows(data);
    store.put_session(address, b"ratchet bytes").await.unwrap();
    let mut new = rows(data);
    new.retain(|row| !before.contains(row));
    new.pop().unwrap().0
}

#[tokio::test]
async fn a_value_that_fails_to_decrypt_reads_as_needs_a_link_again_and_nothing_is_overwritten() {
    let data = data();
    let store = open(&data);
    store.save(&device()).await.unwrap();
    let mine = session_row(&data, &store, ADDRESS).await;
    let theirs = session_row(&data, &store, "15550002222@s.whatsapp.net").await;

    // Another Session key: refused before anything can be written under it.
    let before = rows(&data);
    let other = Held([0x33; 32]).get(Item::Session).unwrap();
    let refused = SessionStore::new(Store::open(data.path()).unwrap(), other, key(Item::Names));
    assert!(needs_link(refused.map(|_| ())));
    assert_eq!(rows(&data), before);

    // A row damaged on disk.
    raw(&data)
        .execute(
            "UPDATE wa_session SET value = CAST(substr(value, 1, length(value) - 1) AS BLOB)
             WHERE key = ?1",
            [&mine],
        )
        .unwrap();
    let damaged = rows(&data);
    assert!(needs_link(store.get_session(ADDRESS).await));
    assert!(needs_link(store.put_session(ADDRESS, b"new").await));
    assert!(needs_link(store.delete_session(ADDRESS).await));
    assert_eq!(rows(&data), damaged);

    // A value moved to another row does not open there.
    raw(&data)
        .execute(
            "UPDATE wa_session SET value = (SELECT value FROM wa_session WHERE key = ?1)
             WHERE key = ?2",
            [&theirs, &mine],
        )
        .unwrap();
    assert!(needs_link(store.get_session(ADDRESS).await));
}

/// What a backend answered, in order, so two backends can be held side by side.
#[derive(Default)]
struct Log(Vec<String>);

impl Log {
    fn see(&mut self, what: &str, answer: impl std::fmt::Debug) {
        self.0.push(format!("{what}: {answer:?}"));
    }
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value).unwrap().to_string()
}

fn shared(names: &[&str]) -> Vec<Arc<str>> {
    names.iter().map(|&n| Arc::from(n)).collect()
}

fn bytes(of: &'static str) -> Bytes {
    Bytes::from_static(of.as_bytes())
}

// Two users where one's number starts the other's, a second device and the same number as a
// linked id, so a scan that takes too much or too little shows.
const A: &str = "15550001111@s.whatsapp.net";
const A2: &str = "15550001111:2@s.whatsapp.net";
const A_LID: &str = "15550001111@lid";
const B: &str = "1555000@s.whatsapp.net";
const C: &str = "15550003333:7@s.whatsapp.net";
const G: &str = "120363000000000001@g.us";
const H: &str = "120363000000000002@g.us";

async fn signal(s: &dyn Backend, log: &mut Log) {
    for user in ["15550001111", "1555000", "15550003333", "1555"] {
        log.see(
            "state before",
            s.has_signal_state_for_user(user).await.unwrap(),
        );
    }
    // An address with no server or device belongs to no user.
    s.put_session("15554444", b"bare").await.unwrap();
    log.see(
        "bare",
        s.has_signal_state_for_user("15554444").await.unwrap(),
    );
    s.put_session(A, b"a").await.unwrap();
    s.put_session(A, b"a again").await.unwrap();
    s.put_sessions_batch(&[(A2.into(), bytes("a2")), (B.into(), bytes("b"))])
        .await
        .unwrap();
    s.put_identity(A_LID, [1; 32]).await.unwrap();
    s.put_identities_batch(&[(C.into(), [2; 32]), (A.into(), [3; 32])])
        .await
        .unwrap();
    s.set_sender_key_status(G, &[(A, true), ("15550001111:9@lid", false), (B, true)])
        .await
        .unwrap();
    for user in ["15550001111", "1555000", "15550003333", "1555"] {
        log.see("state", s.has_signal_state_for_user(user).await.unwrap());
        let addresses = s.get_signal_addresses_for_user(user).await.unwrap();
        log.see("addresses", sorted(addresses));
    }
    log.see("session", s.get_session(A).await.unwrap());
    log.see("has", s.has_session(A).await.unwrap());
    log.see("has", s.has_session(C).await.unwrap());
    let many = shared(&[B, C, A]);
    log.see("sessions", s.get_sessions_batch(&many).await.unwrap());
    log.see("identity", s.load_identity(C).await.unwrap());
    s.delete_session(A).await.unwrap();
    s.delete_sessions_batch(&shared(&[B])).await.unwrap();
    s.delete_identity(A).await.unwrap();
    s.delete_identities_batch(&shared(&[C])).await.unwrap();
    for at in [A, A2, B, C, A_LID] {
        log.see("left session", s.get_session(at).await.unwrap());
        log.see("left identity", s.load_identity(at).await.unwrap());
    }

    log.see("max", s.get_max_prekey_id().await.unwrap());
    s.store_prekey(7, b"seven", false).await.unwrap();
    s.store_prekeys_batch(&[(300, bytes("p300")), (2, bytes("p2"))], false)
        .await
        .unwrap();
    let packed = PackedPreKeys::new(40, bytes("xxyyy"), vec![2, 5]).unwrap();
    s.store_packed_prekeys(packed, false).await.unwrap();
    s.mark_prekeys_uploaded(&[7, 9999]).await.unwrap();
    log.see("max", s.get_max_prekey_id().await.unwrap());
    let ids = [2, 7, 40, 41, 300, 9999];
    log.see("prekeys", s.load_prekeys_batch(&ids).await.unwrap());
    s.remove_prekey(300).await.unwrap();
    s.remove_prekeys_batch(&[7, 40]).await.unwrap();
    log.see("max", s.get_max_prekey_id().await.unwrap());
    for id in ids {
        log.see("prekey", s.load_prekey(id).await.unwrap());
    }

    s.store_signed_prekey(1, b"one").await.unwrap();
    s.store_signed_prekey(258, b"later").await.unwrap();
    log.see("signed", s.load_signed_prekey(258).await.unwrap());
    log.see("signed", sorted(s.load_all_signed_prekeys().await.unwrap()));
    s.remove_signed_prekey(1).await.unwrap();
    log.see("signed", s.load_signed_prekey(1).await.unwrap());
    log.see("signed", sorted(s.load_all_signed_prekeys().await.unwrap()));

    s.put_sender_key("g:a", b"ka").await.unwrap();
    s.put_sender_keys_batch(&[("g:b".into(), bytes("kb")), ("g:c".into(), bytes("kc"))])
        .await
        .unwrap();
    s.delete_sender_key("g:a").await.unwrap();
    s.delete_sender_keys_batch(&shared(&["g:b"])).await.unwrap();
    for at in ["g:a", "g:b", "g:c"] {
        log.see("sender key", s.get_sender_key(at).await.unwrap());
    }
}

fn state(version: u64) -> HashState {
    let mut state = HashState {
        version,
        hash: [version as u8; 128],
        ..HashState::default()
    };
    state.index_value_map.insert("index".into(), vec![1, 2]);
    state
}

fn mac(index: u8, value: u8) -> AppStateMutationMAC {
    AppStateMutationMAC {
        index_mac: vec![index; 32],
        value_mac: vec![value; 32],
    }
}

async fn macs(s: &dyn Backend, log: &mut Log) {
    for name in ["regular", "critical"] {
        let version = s.get_version(name).await.unwrap();
        log.see("version", version.map(|v| json(&v)));
        for index in 1..=5 {
            let held = s.get_mutation_mac(name, &[index; 32]).await.unwrap();
            log.see("mac", held);
        }
    }
    let many = s
        .get_mutation_macs("regular", &[[1; 32], [2; 32], [3; 32]])
        .await
        .unwrap();
    log.see("macs", sorted(many.into_iter().collect()));
}

async fn app_state(s: &dyn Backend, log: &mut Log) {
    log.see("latest", s.get_latest_sync_key_id().await.unwrap());
    for (id, byte) in [(b"first", 1), (b"other", 2), (b"first", 3)] {
        let key = AppStateSyncKey {
            key_data: vec![byte; 32],
            fingerprint: vec![byte],
            timestamp: i64::from(byte),
        };
        s.set_sync_key(id, key).await.unwrap();
        log.see("latest", s.get_latest_sync_key_id().await.unwrap());
    }
    for id in [&b"first"[..], b"other", b"none"] {
        let key = s.get_sync_key(id).await.unwrap();
        log.see("sync key", key.map(|k| json(&k)));
    }

    macs(s, log).await;
    s.set_version("regular", state(1)).await.unwrap();
    s.set_version_with_labels("critical", state(2), None)
        .await
        .unwrap();
    s.put_mutation_macs("regular", 1, &[mac(1, 10), mac(2, 20)])
        .await
        .unwrap();
    s.put_mutation_macs("critical", 2, &[mac(1, 11), mac(3, 30)])
        .await
        .unwrap();
    macs(s, log).await;
    s.delete_mutation_macs("regular", &[vec![1; 32]])
        .await
        .unwrap();
    s.commit_patch(
        "regular",
        state(3),
        &[vec![2; 32]],
        &[mac(2, 21), mac(4, 40)],
    )
    .await
    .unwrap();
    macs(s, log).await;
    s.commit_patch_with_labels("critical", state(4), &[vec![3; 32]], &[mac(5, 50)], None)
        .await
        .unwrap();
    macs(s, log).await;
    s.commit_snapshot_with_labels("regular", state(5), &[mac(5, 51)], None)
        .await
        .unwrap();
    macs(s, log).await;
    s.clear_mutation_macs("critical").await.unwrap();
    s.delete_version("regular").await.unwrap();
    macs(s, log).await;
    log.see("labels", s.read_chat_labels().await.unwrap().sync_state);
}

fn mapping(lid: &str, phone: &str, at: i64) -> LidPnMappingEntry {
    LidPnMappingEntry {
        lid: lid.into(),
        phone_number: phone.into(),
        created_at: at,
        updated_at: at,
        learning_source: "usync".into(),
    }
}

async fn mappings(s: &dyn Backend, log: &mut Log) {
    for lid in ["l1", "l2", "l3"] {
        let entry = s.get_lid_mapping(lid).await.unwrap();
        log.see("lid", entry.map(|e| json(&e)));
    }
    for phone in ["p1", "p2", "p3", "p4"] {
        let entry = s.get_pn_mapping(phone).await.unwrap();
        log.see("pn", entry.map(|e| json(&e)));
    }
    let all = s.get_all_lid_mappings().await.unwrap();
    log.see("all", sorted(all.iter().map(json).collect()));
}

fn devices(user: &str, ids: &[u16]) -> DeviceListRecord {
    DeviceListRecord {
        user: user.into(),
        devices: ids.iter().map(|&id| DeviceInfo::new(id, Some(1))).collect(),
        timestamp: 5,
        phash: Some("2:hash".into()),
        raw_id: Some(9),
    }
}

async fn sender_key_devices(s: &dyn Backend, log: &mut Log) {
    for group in [G, H] {
        let held = s.get_sender_key_devices(group).await.unwrap();
        log.see("devices of", sorted(held));
    }
}

async fn protocol(s: &dyn Backend, log: &mut Log) {
    s.clear_all_sender_key_devices().await.unwrap();
    sender_key_devices(s, log).await;
    s.set_sender_key_status(G, &[(A, true), (A2, false), (B, true)])
        .await
        .unwrap();
    s.set_sender_key_status(G, &[(A2, true)]).await.unwrap();
    s.set_sender_key_status(H, &[(A, false), (C, true), (B, false)])
        .await
        .unwrap();
    sender_key_devices(s, log).await;
    s.delete_sender_key_device_rows(&[]).await.unwrap();
    sender_key_devices(s, log).await;
    s.delete_sender_key_device_rows(&[A, C]).await.unwrap();
    sender_key_devices(s, log).await;
    s.clear_sender_key_devices(G).await.unwrap();
    sender_key_devices(s, log).await;
    s.clear_all_sender_key_devices().await.unwrap();
    sender_key_devices(s, log).await;

    mappings(s, log).await;
    s.put_lid_mapping(&mapping("l1", "p1", 1)).await.unwrap();
    s.put_lid_mappings(&[mapping("l2", "p2", 2), mapping("l3", "p3", 3)])
        .await
        .unwrap();
    mappings(s, log).await;
    // A linked id moves to another number, and a number to another linked id.
    s.put_lid_mapping(&mapping("l1", "p4", 4)).await.unwrap();
    s.put_lid_mapping(&mapping("l2", "p3", 5)).await.unwrap();
    mappings(s, log).await;

    s.save_base_key(A, "m1", b"base").await.unwrap();
    s.save_base_key(A, "m2", b"base two").await.unwrap();
    for (id, key) in [("m1", &b"base"[..]), ("m1", b"else"), ("m3", b"base")] {
        log.see("same base", s.has_same_base_key(A, id, key).await.unwrap());
    }
    s.delete_base_key(A, "m2").await.unwrap();
    let now = now_secs();
    log.see(
        "old base",
        s.delete_expired_base_keys(now - 100).await.unwrap(),
    );
    log.see(
        "same base",
        s.has_same_base_key(A, "m1", b"base").await.unwrap(),
    );
    log.see(
        "old base",
        s.delete_expired_base_keys(now + 100).await.unwrap(),
    );
    log.see(
        "same base",
        s.has_same_base_key(A, "m1", b"base").await.unwrap(),
    );

    s.update_device_list(devices("u1", &[0, 2])).await.unwrap();
    s.update_device_lists(vec![devices("u2", &[1]), devices("u1", &[3])])
        .await
        .unwrap();
    let lists = s.get_devices_batch(&["u2", "none", "u1"]).await.unwrap();
    log.see("lists", lists.iter().map(json).collect::<Vec<_>>());
    s.delete_devices("u1").await.unwrap();
    for user in ["u1", "u2"] {
        let list = s.get_devices(user).await.unwrap();
        log.see("list", list.map(|l| json(&l)));
    }

    s.put_group_metadata(G, b"first").await.unwrap();
    s.put_group_metadata(G, b"second").await.unwrap();
    s.put_group_metadata(H, b"other").await.unwrap();
    s.delete_group_metadata(H).await.unwrap();
    for group in [G, H] {
        log.see("group", s.get_group_metadata(group).await.unwrap());
    }
}

async fn tokens(s: &dyn Backend, log: &mut Log) {
    let jids: Vec<String> = ["t1", "t2", "t3", "t4"].map(String::from).to_vec();
    let held = s.get_tc_tokens(&jids).await.unwrap();
    log.see("tokens", held.iter().map(json).collect::<Vec<_>>());
    log.see(
        "token jids",
        sorted(s.get_all_tc_token_jids().await.unwrap()),
    );
}

async fn trusted(s: &dyn Backend, log: &mut Log) {
    let entry = TcTokenEntry {
        token: b"token".to_vec(),
        token_timestamp: 100,
        sender_timestamp: Some(50),
    };
    s.put_tc_token("t1", &entry).await.unwrap();
    s.touch_tc_token_sender_timestamp("t1", 40).await.unwrap();
    s.touch_tc_token_sender_timestamp("t2", 70).await.unwrap();
    tokens(s, log).await;
    s.touch_tc_token_sender_timestamp("t1", 60).await.unwrap();
    s.store_received_tc_token("t1", b"older", 99).await.unwrap();
    s.store_received_tc_token("t2", b"filled", 10)
        .await
        .unwrap();
    s.store_received_tc_token("t3", b"new", 300).await.unwrap();
    tokens(s, log).await;
    s.store_received_tc_token("t1", b"same age", 100)
        .await
        .unwrap();
    s.store_received_tc_token("t3", b"newer", 301)
        .await
        .unwrap();
    s.put_tc_token("t4", &entry).await.unwrap();
    tokens(s, log).await;
    s.delete_tc_token("t4").await.unwrap();
    // t1 lives by its sender bucket, t3 by its token, t2 by neither.
    log.see(
        "expired",
        s.delete_expired_tc_tokens(200, 60).await.unwrap(),
    );
    tokens(s, log).await;
    // An empty token does not keep a row alive.
    s.touch_tc_token_sender_timestamp("t4", 5).await.unwrap();
    s.put_tc_token(
        "t2",
        &TcTokenEntry {
            token: Vec::new(),
            token_timestamp: 500,
            sender_timestamp: None,
        },
    )
    .await
    .unwrap();
    log.see("expired", s.delete_expired_tc_tokens(0, 60).await.unwrap());
    tokens(s, log).await;
}

async fn sent(s: &dyn Backend, log: &mut Log) {
    for id in ["m1", "m2", "m3"] {
        s.store_sent_message(G, id, id.as_bytes()).await.unwrap();
    }
    log.see("sent", s.get_sent_message(G, "m1").await.unwrap());
    log.see("sent", s.get_sent_message(G, "m1").await.unwrap());
    log.see("sent", s.get_sent_message(H, "m1").await.unwrap());
    log.see("taken", s.take_sent_message(G, "m1").await.unwrap());
    log.see("taken", s.take_sent_message(G, "m1").await.unwrap());
    let now = now_secs();
    log.see(
        "old",
        s.delete_expired_sent_messages(now - 100).await.unwrap(),
    );
    log.see(
        "old",
        s.delete_expired_sent_messages(now + 100).await.unwrap(),
    );
    log.see("sent", s.get_sent_message(G, "m2").await.unwrap());
}

fn secret(chat: &str, id: &str, byte: u8, expires_at: i64, message_ts: i64) -> MsgSecretEntry {
    MsgSecretEntry {
        chat: chat.into(),
        sender: A.into(),
        msg_id: id.into(),
        secret: [byte; 32],
        expires_at,
        message_ts,
    }
}

async fn secrets_held(s: &dyn Backend, log: &mut Log) {
    for id in ["s1", "s2", "s3", "s4"] {
        let held = s.get_stored_msg_secret(G, A, id).await.unwrap();
        log.see(id, held.map(|h| (h.secret.into_bytes(), h.message_ts)));
    }
}

async fn secrets(s: &dyn Backend, log: &mut Log) {
    let put = s
        .put_msg_secrets(vec![
            secret(G, "s1", 1, 100, 10),
            secret(G, "s2", 2, 0, 0),
            secret(G, "s3", 3, 200, 30),
        ])
        .await
        .unwrap();
    log.see("put", put);
    s.put_msg_secret(G, A, "s4", &[4; 32]).await.unwrap();
    secrets_held(s, log).await;
    log.see("bytes", s.get_msg_secret(G, A, "s1").await.unwrap());
    // A later write never shortens a window or forgets a time, and "never" stays.
    s.put_msg_secrets(vec![
        secret(G, "s1", 5, 50, 0),
        secret(G, "s2", 6, 1, 20),
        secret(G, "s3", 7, 300, 40),
    ])
    .await
    .unwrap();
    secrets_held(s, log).await;
    for cutoff in [99, 100, 299, 300] {
        log.see(
            "expired",
            s.delete_expired_msg_secrets(cutoff).await.unwrap(),
        );
        secrets_held(s, log).await;
    }
}

fn lease() -> PendingInboundLease {
    PendingInboundLease::new(Arc::new(()))
}

fn at<'a>(sender: &'a str, id: &'a str) -> PendingInboundKey<'a> {
    PendingInboundKey {
        chat: G,
        sender,
        id,
    }
}

async fn pending_held(s: &dyn Backend, log: &mut Log) {
    for sender in [A, A2, B, C] {
        for id in ["m1", "m2"] {
            let held = s.get_pending_inbound(G, sender, id).await.unwrap();
            log.see("pending", held);
        }
    }
}

async fn pending(s: &dyn Backend, log: &mut Log) {
    s.store_pending_inbound(G, A, "m1", b"one").await.unwrap();
    s.store_pending_inbound_batch(&[
        PendingInboundRow {
            chat: G,
            sender: C,
            id: "m1",
            message: b"three",
        },
        PendingInboundRow {
            chat: G,
            sender: B,
            id: "m2",
            message: b"two",
        },
    ])
    .await
    .unwrap();
    pending_held(s, log).await;

    for (sender, max) in [(A, 3), (B, 3)] {
        let record = s
            .read_pending_inbound_bounded(at(sender, "m1"), max, lease())
            .await
            .unwrap();
        log.see(
            "bounded",
            record.map(|r| (r.bytes().to_vec(), r.revision())),
        );
    }
    let short = s
        .read_pending_inbound_bounded(at(A, "m1"), 2, lease())
        .await;
    log.see("too long", short.is_err());

    // The group read finds the sender's row under whichever device wrote it.
    for sender in ["15550003333@s.whatsapp.net", C, B] {
        let record = s
            .read_pending_inbound_group_bounded(at(sender, "m1"), 100, lease())
            .await
            .unwrap();
        log.see("group", record.map(|(who, r)| (who, r.bytes().to_vec())));
    }
    s.store_pending_inbound(G, A2, "m1", b"alias")
        .await
        .unwrap();
    let twice = s
        .read_pending_inbound_group_bounded(at(A, "m1"), 100, lease())
        .await;
    log.see("two spellings", twice.is_err());
    let short = s
        .read_pending_inbound_group_bounded(at(C, "m1"), 2, lease())
        .await;
    log.see("too long", short.is_err());

    let missing = PendingInboundRevision::missing();
    let one = PendingInboundRevision::for_bytes(b"one");
    let new = || PendingInboundPayload::new(bytes("new"), lease());
    for (sender, id, expected) in [
        (A, "m1", missing),
        (A, "m1", one),
        // The same replacement again is a success whatever was expected.
        (A, "m1", missing),
        (C, "m2", one),
        (C, "m2", missing),
    ] {
        let done = s
            .replace_pending_inbound_if(at(sender, id), expected, new(), 10)
            .await
            .unwrap();
        log.see("replace", done);
    }
    pending_held(s, log).await;
    let long = PendingInboundPayload::new(bytes("much too long"), lease());
    let refused = s
        .replace_pending_inbound_if(at(A, "m1"), one, long, 10)
        .await;
    log.see("too long", refused.is_err());
    let over = s
        .replace_pending_inbound_if(at(C, "m1"), one, new(), 3)
        .await;
    log.see("replaced a short bound", over.is_err());

    let is_new = PendingInboundRevision::for_bytes(b"new");
    for (sender, id, expected) in [
        (A, "m1", one),
        (A, "m1", is_new),
        (A, "m1", is_new),
        (A, "m1", missing),
        (C, "m2", missing),
    ] {
        let done = s
            .delete_pending_inbound_if(at(sender, id), expected, 10, lease())
            .await
            .unwrap();
        log.see("delete if", done);
    }
    pending_held(s, log).await;
    let batch = s
        .delete_pending_inbound_batch_if(&[(at(A2, "m1"), missing)], 10, lease())
        .await
        .unwrap();
    log.see("batch if", batch);

    s.delete_pending_inbound(G, A2, "m1").await.unwrap();
    s.delete_pending_inbound_batch(&[at(B, "m2")])
        .await
        .unwrap();
    pending_held(s, log).await;
    let now = now_secs();
    log.see(
        "old",
        s.delete_expired_pending_inbound(now - 100).await.unwrap(),
    );
    pending_held(s, log).await;
    log.see(
        "old",
        s.delete_expired_pending_inbound(now + 100).await.unwrap(),
    );
    pending_held(s, log).await;
}

async fn account(s: &dyn Backend, log: &mut Log) {
    log.see("exists", s.exists().await.unwrap());
    log.see("loaded", s.load().await.unwrap().map(|d| json(&d)));
    log.see("created", s.create().await.unwrap());
    log.see("exists", s.exists().await.unwrap());
    let device = device_of_the_script();
    s.save(&device).await.unwrap();
    log.see("loaded", s.load().await.unwrap().map(|d| json(&d)));
}

async fn script(s: &dyn Backend) -> Vec<String> {
    let mut log = Log::default();
    account(s, &mut log).await;
    signal(s, &mut log).await;
    app_state(s, &mut log).await;
    protocol(s, &mut log).await;
    trusted(s, &mut log).await;
    sent(s, &mut log).await;
    secrets(s, &mut log).await;
    pending(s, &mut log).await;
    log.0
}

#[tokio::test]
async fn prefix_scans_and_batches_match_the_in_memory_store() {
    let data = data();
    let ours = script(&open(&data)).await;
    let theirs = script(&InMemoryBackend::new()).await;
    for (n, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(ours, theirs, "answer {n}");
    }
    assert_eq!(ours.len(), theirs.len());
}

/// HMAC-SHA256 under the Names key of 32 bytes of 0x22, as `openssl dgst -sha256 -mac HMAC`
/// writes it for `15550001111@s.whatsapp.net`.
const HASH_OF_ADDRESS: &str = "1e642245c4730b5c02edeabd2ca1c812f6416874bf5e27631a6adcd07b057a18";

#[test]
fn chat_hash_is_the_names_keyed_hash_of_the_address_without_its_device() {
    for address in [ADDRESS, "15550001111:4@s.whatsapp.net"] {
        let hash = chat_hash(&key(Item::Names), &address.parse().unwrap());
        let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, HASH_OF_ADDRESS, "{address}");
    }
}

const HOLD: &str = "INSERT INTO wa_holds(jid_hash, held_by) VALUES (?1, 'person')";

fn hash_of(chat: &str) -> [u8; 32] {
    chat_hash(&key(Item::Names), &chat.parse().unwrap())
}

#[tokio::test]
async fn a_held_chats_pending_inbound_is_not_stored() {
    let data = data();
    let store = open(&data);
    let nothing = rows(&data).len();
    for id in ["early1", "early2", "early3"] {
        store
            .store_pending_inbound(ADDRESS, ADDRESS, id, b"before")
            .await
            .unwrap();
    }
    raw(&data).execute(HOLD, [hash_of(ADDRESS)]).unwrap();

    // The chat as the port may spell it, with a device on it.
    let chat = "15550001111:4@s.whatsapp.net";
    for chat in [ADDRESS, chat] {
        store
            .store_pending_inbound(chat, chat, "m1", b"held words")
            .await
            .unwrap();
        // The port is told it was done, so the message is acknowledged and not sent again.
        let key = PendingInboundKey {
            chat,
            sender: chat,
            id: "m2",
        };
        let payload = PendingInboundPayload::new(bytes("held words"), lease());
        let revision = payload.revision();
        let written = store
            .replace_pending_inbound_if(key, PendingInboundRevision::missing(), payload, 100)
            .await
            .unwrap();
        assert_eq!(written, PendingInboundMutation::Applied);
        let deleted = store
            .delete_pending_inbound_if(key, revision, 100, lease())
            .await
            .unwrap();
        assert_eq!(deleted, PendingInboundMutation::Applied);
        for id in ["m1", "m2"] {
            let held = store.get_pending_inbound(chat, chat, id).await.unwrap();
            assert_eq!(held, None, "{chat} {id}");
        }
    }
    assert_eq!(rows(&data).len(), nothing + 3, "only the earlier rows");

    // A row from before the hold goes at the next write that names it, whichever write it is.
    let early = |id| PendingInboundKey {
        chat: ADDRESS,
        sender: ADDRESS,
        id,
    };
    let payload = PendingInboundPayload::new(bytes("before"), lease());
    store
        .replace_pending_inbound_if(early("early1"), payload.revision(), payload, 100)
        .await
        .unwrap();
    assert_eq!(rows(&data).len(), nothing + 2);
    store
        .store_pending_inbound(ADDRESS, ADDRESS, "early2", b"again")
        .await
        .unwrap();
    assert_eq!(rows(&data).len(), nothing + 1);
    store
        .delete_pending_inbound_if(
            early("early3"),
            PendingInboundRevision::missing(),
            100,
            lease(),
        )
        .await
        .unwrap();
    assert_eq!(rows(&data).len(), nothing);

    let other = "15550002222@s.whatsapp.net";
    store
        .store_pending_inbound(other, other, "m1", b"kept")
        .await
        .unwrap();
    assert_eq!(rows(&data).len(), nothing + 1);

    let unreadable = store.store_pending_inbound("no address", other, "m1", b"x");
    assert!(unreadable.await.is_err());
    assert_eq!(rows(&data).len(), nothing + 1);
}

/// The hold is read in the transaction that inserts, so one that lands while the write waits for
/// the store still holds.
#[test]
fn a_hold_taken_while_a_pending_write_waits_is_honoured() {
    let data = data();
    let store = Arc::new(open(&data));
    for (chat, from_the_port) in [(ADDRESS, true), ("15550002222@s.whatsapp.net", false)] {
        let other = raw(&data);
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other.execute(HOLD, [hash_of(chat)]).unwrap();
        let writer = store.clone();
        let write = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            runtime.block_on(async {
                if from_the_port {
                    let key = PendingInboundKey {
                        chat,
                        sender: chat,
                        id: "m1",
                    };
                    let payload = PendingInboundPayload::new(bytes("words"), lease());
                    writer
                        .replace_pending_inbound_if(
                            key,
                            PendingInboundRevision::missing(),
                            payload,
                            100,
                        )
                        .await
                        .unwrap();
                } else {
                    writer
                        .store_pending_inbound(chat, chat, "m1", b"words")
                        .await
                        .unwrap();
                }
            });
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        other.execute_batch("COMMIT").unwrap();
        write.join().unwrap();
        assert_eq!(rows(&data), [], "{chat}");
    }
}

/// What the store holds pending for each message at the moment the port commits it.
struct Pending {
    store: Arc<SessionStore>,
    seen: async_channel::Sender<(String, bool)>,
}

#[async_trait::async_trait]
impl InboundDurabilityHook for Pending {
    async fn on_messages(&self, _: Arc<Client>, batch: &[InboundMessage]) -> HookResult {
        for message in batch {
            let (chat, sender) = (&message.info.source.chat, &message.info.source.sender);
            let held = self
                .store
                .get_pending_inbound(&chat.to_string(), &sender.to_string(), &message.info.id)
                .await?;
            self.seen.send((chat.to_string(), held.is_some())).await?;
        }
        Ok(())
    }
}

/// The port itself over this store: it builds with the durability hook, reads a message and
/// acknowledges it, a held chat's included, whose words were never pending.
#[tokio::test(flavor = "multi_thread")]
async fn the_port_reads_over_the_store_and_a_held_message_is_never_pending() {
    let data = data();
    let store = Arc::new(open(&data));
    let held = Jid::new("15550000003", Server::Pn);
    raw(&data)
        .execute(HOLD, [hash_of(&held.to_string())])
        .unwrap();

    let server = FakeServer::start();
    let device = linked_device_on(store.clone(), OWN_NUMBER).await;
    let (seen, committed) = async_channel::unbounded();
    let hook = Arc::new(Pending {
        store: store.clone(),
        seen,
    });
    let client = client_of(&server, device, Some(hook)).await;
    let reading = read(&client);
    server
        .wait_for("its active mark", |node| {
            node.as_node_ref().get_optional_child("active").is_some()
        })
        .await;
    server.deliver(
        NodeBuilder::new("ib")
            .children([NodeBuilder::new("offline").attr("count", "0").build()])
            .build(),
    );

    for (from, pending) in [(Jid::new("15550000002", Server::Pn), true), (held, false)] {
        server.deliver(first_message(&client, &from, "see you at ten").await);
        let commit = tokio::time::timeout(DEADLINE, committed.recv())
            .await
            .expect("the message never reached the hook")
            .unwrap();
        assert_eq!(commit, (from.to_string(), pending));
        server
            .wait_for("its receipt", |node| {
                let node = node.as_node_ref();
                node.tag == "receipt"
                    && node
                        .attrs()
                        .optional_string("to")
                        .is_some_and(|to| to.as_ref() == from.to_string())
            })
            .await;
    }
    reading.abort();
}
