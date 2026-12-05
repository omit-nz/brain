//! The port's storage over brain's store, with a fake Keychain and synthetic addresses.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store};
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use brain_whatsapp::{NeedsLink, SessionStore, chat_hash};
use bytes::Bytes;
use jiff::tz::TimeZone;
use rusqlite::Connection;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::events::InboundMessage;
use whatsapp_rust::wacore::appstate::hash::HashState;
use whatsapp_rust::wacore::appstate::processor::AppStateMutationMAC;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::InMemoryBackend;
use whatsapp_rust::wacore::store::error::StoreError;
use whatsapp_rust::wacore::store::traits::{
    AppStateSyncKey, AppSyncStore, Backend, DeviceInfo, DeviceListRecord, DeviceStore,
    LidPnMappingEntry, MsgSecretEntry, PackedPreKeys, PendingInboundKey, PendingInboundLease,
    PendingInboundMutation, PendingInboundPayload, PendingInboundRevision, PendingInboundRow,
    ProtocolStore, SignalStore, TcTokenEntry,
};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore::types::message::MessageInfo;
use whatsapp_rust::waproto::whatsapp as wa;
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

/// Every record the process logs.
struct Captured(Mutex<String>);

impl log::Log for Captured {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let mut text = self.0.lock().unwrap();
        writeln!(text, "{} {}", record.target(), record.args()).unwrap();
    }

    fn flush(&self) {}
}

static CAPTURED: Captured = Captured(Mutex::new(String::new()));

/// Whether `text` holds `secret`: as itself, in hex, or as a list of numbers, which is how JSON
/// and `Debug` print bytes.
fn shows(text: &[u8], secret: &[u8]) -> bool {
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    let list: Vec<String> = secret.iter().map(u8::to_string).collect();
    let packed: Vec<u8> = text
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    found(text, secret)
        || found(&text.to_ascii_lowercase(), hex.as_bytes())
        || found(&packed, list.join(",").as_bytes())
}

/// The secret halves of a device's keys.
fn private_keys(device: &Device) -> Vec<Vec<u8>> {
    let shape = shape(device);
    [
        "noise_key",
        "identity_key",
        "signed_pre_key",
        "adv_secret_key",
    ]
    .map(|name| {
        let bytes: Vec<u8> = serde_json::from_value(shape[name].clone()).unwrap();
        bytes[..32].to_vec()
    })
    .to_vec()
}

const MEDIA_KEY: &[u8] = b"plain media key plain media key ";
const MEDIA_PATH: &[u8] = b"/v/plain-media-path";

fn voice_note() -> InboundMessage {
    let mut info = MessageInfo::default();
    let from: Jid = "15550007777@s.whatsapp.net".parse().unwrap();
    info.source.chat = from.clone();
    info.source.sender = from;
    info.id = "VOICE".into();
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    audio.media_key = Some(MEDIA_KEY.to_vec());
    audio.direct_path = Some(String::from_utf8(MEDIA_PATH.to_vec()).unwrap());
    let mut message = wa::Message::default();
    message.audio_message = Some(audio).into();
    InboundMessage::builder()
        .message(Arc::new(message))
        .info(Arc::new(info))
        .build()
}

#[test]
fn key_and_session_bytes_appear_nowhere() {
    log::set_logger(&CAPTURED).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    // The search sees each way bytes get printed.
    let bytes = [0xab, 0x11];
    for printed in [
        "ab11",
        "AB11",
        "[171, 17]",
        "[171,17]",
        "[\n    171,\n    17,\n]",
    ] {
        assert!(shows(printed.as_bytes(), &bytes), "{printed}");
    }

    let data = data();
    let ports = self::data();
    // A runtime of its own, dropped before any file is read: that ends the port's client, which
    // goes on writing after its two messages, and waits for each write under way. A write holds
    // locks on the file beside its store, and Windows refuses to read a locked file.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_store, port, first, linked) = runtime.block_on(async {
        let store = open(&data);
        let first = device();
        store.save(&first).await.unwrap();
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

        // A voice note's line, whose way to its audio is a secret of its sender's.
        raw(&data)
            .execute_batch(
                "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0);
                 INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', 'linked');",
            )
            .unwrap();
        store
            .keep_messages(&[voice_note()], &TimeZone::UTC)
            .await
            .unwrap();

        // The port's own run, which logs as it goes.
        let port = the_port_reads_two_messages(&ports).await;
        let linked = port.load().await.unwrap().unwrap();
        (store, port, first, linked)
    });
    drop(runtime);

    // Read while the stores are open, so the log beside each is read too.
    assert_eq!(Arc::strong_count(&port), 1, "the port's client still runs");
    let files = [all_bytes(data.path()), all_bytes(ports.path())].concat();
    assert!(found(&files, b"wa_session"), "the store was not read");
    let logged = CAPTURED.0.lock().unwrap().clone();
    assert!(logged.contains("whatsapp_rust::"), "no log was captured");

    let mut secrets: Vec<Vec<u8>> = [
        &SESSION_KEY[..],
        &NAMES_KEY[..],
        b"plain ratchet bytes",
        b"plain sender key",
        b"plain pending words",
        b"plain group blob",
        b"see you at ten",
        &[0x5a; 32],
        ADDRESS.as_bytes(),
        b"15550001111",
        b"15550000001",
        b"15550000002",
        b"15550000003",
        b"100000000000001",
        b"120363000000000001",
        b"120363000000000002",
        b"1555000@",
        b"15550003333",
        b"Synthetic Push Name",
        MEDIA_KEY,
        MEDIA_PATH,
    ]
    .map(<[u8]>::to_vec)
    .to_vec();
    for device in [first, device_of_the_script(), linked] {
        secrets.extend(private_keys(&device));
    }
    for secret in secrets {
        let text = String::from_utf8_lossy(&secret);
        assert!(!shows(&files, &secret), "{text:?} is in the store's files");
        assert!(!shows(logged.as_bytes(), &secret), "{text:?} is in the log");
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
    s.put_group_metadata(G, b"plain group blob").await.unwrap();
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

/// The script gives no token a sender timestamp and touches none: there brain differs from the
/// port's store on purpose, and `no_sender_timestamp_is_kept_unlike_the_ports_store` says how.
async fn trusted(s: &dyn Backend, log: &mut Log) {
    let entry = TcTokenEntry {
        token: b"token".to_vec(),
        token_timestamp: 100,
        sender_timestamp: None,
    };
    s.put_tc_token("t1", &entry).await.unwrap();
    let empty = TcTokenEntry {
        token: Vec::new(),
        token_timestamp: 70,
        sender_timestamp: None,
    };
    s.put_tc_token("t2", &empty).await.unwrap();
    tokens(s, log).await;
    // An older token fills an empty one, and replaces no other.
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
    // t3 lives by its token, t1 and t2 are too old.
    log.see(
        "expired",
        s.delete_expired_tc_tokens(200, 60).await.unwrap(),
    );
    tokens(s, log).await;
    // An empty token does not keep a row alive.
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
    for (chat, call) in [
        (ADDRESS, "replace"),
        ("15550002222@s.whatsapp.net", "store"),
        ("15550004444@s.whatsapp.net", "store a batch"),
    ] {
        let other = raw(&data);
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other.execute(HOLD, [hash_of(chat)]).unwrap();
        let writer = store.clone();
        let (calling, called) = std::sync::mpsc::channel();
        let write = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            runtime.block_on(async {
                let key = PendingInboundKey {
                    chat,
                    sender: chat,
                    id: "m1",
                };
                let row = PendingInboundRow {
                    chat,
                    sender: chat,
                    id: "m1",
                    message: b"words",
                };
                let payload = PendingInboundPayload::new(bytes("words"), lease());
                let missing = PendingInboundRevision::missing();
                calling.send(()).unwrap();
                match call {
                    "replace" => {
                        writer
                            .replace_pending_inbound_if(key, missing, payload, 100)
                            .await
                            .unwrap();
                    }
                    "store" => writer
                        .store_pending_inbound(chat, chat, "m1", b"words")
                        .await
                        .unwrap(),
                    _ => writer.store_pending_inbound_batch(&[row]).await.unwrap(),
                }
            });
        });
        called.recv().unwrap();
        // The write is on its way: it has this long to reach the store, with the hold not yet
        // in sight.
        std::thread::sleep(Duration::from_secs(1));
        assert!(!write.is_finished(), "{call}: it did not wait");
        other.execute_batch("COMMIT").unwrap();
        write.join().unwrap();
        assert_eq!(rows(&data), [], "{call}");
    }
}

/// Another writer has the store, so a port write waits for it. The runtime has one thread: it
/// only gets to say it ticked if neither that write nor the read behind it is sitting on it.
#[tokio::test]
async fn a_port_call_that_waits_for_the_store_does_not_stall_the_runtime() {
    let data = data();
    let store = Arc::new(open(&data));
    let other = raw(&data);
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (tick, ticked) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let in_time = ticked.recv_timeout(Duration::from_secs(5)).is_ok();
        other.execute_batch("COMMIT").unwrap();
        in_time
    });

    let writer = store.clone();
    let write = tokio::spawn(async move { writer.put_session(ADDRESS, b"ratchet bytes").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The write has the store by now, so this waits behind it.
    let reader = store.clone();
    let read = tokio::spawn(async move { reader.get_session(ADDRESS).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = tick.send(());

    assert!(holder.join().unwrap(), "the runtime stood still");
    write.await.unwrap().unwrap();
    read.await.unwrap().unwrap();
}

/// Polls `call` once, which hands its work to a blocking thread, and leaves it unfinished.
async fn start<F: Future + Unpin>(call: &mut F) {
    std::future::poll_fn(|cx| {
        assert!(
            Pin::new(&mut *call).poll(cx).is_pending(),
            "nothing to wait"
        );
        Poll::Ready(())
    })
    .await
}

/// One blocking thread runs the work in the order it was asked for, so what is asked for behind
/// unfinished work has not started.
fn one_blocking_thread() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_time()
        .build()
        .unwrap()
}

/// A pending call the port gives up on still has work to run, so the lease it was given stays
/// taken until that work ends.
#[test]
fn a_dropped_pending_call_keeps_its_lease_until_its_work_ends() {
    one_blocking_thread().block_on(async {
        let data = data();
        let store = open(&data);
        let owner = Arc::new(());
        let lease = || PendingInboundLease::new(owner.clone());
        for call in ["read", "group read", "replace", "delete"] {
            let other = raw(&data);
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            // A write that waits for the other writer, so what comes after it waits too.
            let mut write = store.put_session(ADDRESS, b"bytes");
            start(&mut write).await;

            let key = at(A, "m1");
            let missing = PendingInboundRevision::missing();
            let mut waiting: Pin<Box<dyn Future<Output = ()> + '_>> = match call {
                "read" => Box::pin(async {
                    let _ = store.read_pending_inbound_bounded(key, 9, lease()).await;
                }),
                "group read" => Box::pin(async {
                    let _ = store
                        .read_pending_inbound_group_bounded(key, 9, lease())
                        .await;
                }),
                "replace" => Box::pin(async {
                    let payload = PendingInboundPayload::new(bytes("new"), lease());
                    let _ = store
                        .replace_pending_inbound_if(key, missing, payload, 9)
                        .await;
                }),
                _ => Box::pin(async {
                    let _ = store
                        .delete_pending_inbound_if(key, missing, 9, lease())
                        .await;
                }),
            };
            start(&mut waiting).await;
            drop(waiting);
            assert!(Arc::strong_count(&owner) > 1, "{call}: let go too soon");

            other.execute_batch("COMMIT").unwrap();
            write.await.unwrap();
            tokio::time::timeout(DEADLINE, async {
                while Arc::strong_count(&owner) > 1 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{call}: never let go"));
        }
    });
}

/// Zeros of the same length: a row that fails to open, so whether it was opened shows.
fn spoil_every_row(data: &tempfile::TempDir) {
    raw(data)
        .execute("UPDATE wa_session SET value = zeroblob(length(value))", [])
        .unwrap();
}

fn refused<T: std::fmt::Debug>(result: Result<T, StoreError>) -> bool {
    matches!(result, Err(StoreError::Validation(_)))
}

#[tokio::test]
async fn a_pending_row_over_the_bound_is_refused_before_it_is_opened() {
    let data = data();
    let store = open(&data);
    store
        .store_pending_inbound(G, A, "m1", &[7; 200])
        .await
        .unwrap();
    let key = at(A, "m1");
    // A message at the bound is read, however long its sender's name is on top.
    let found = store
        .read_pending_inbound_group_bounded(key, 200, lease())
        .await
        .unwrap();
    assert_eq!(found.unwrap().1.bytes(), [7; 200]);
    spoil_every_row(&data);
    let missing = PendingInboundRevision::missing();
    let payload = || PendingInboundPayload::new(bytes("new"), lease());

    assert!(refused(
        store.read_pending_inbound_bounded(key, 199, lease()).await
    ));
    assert!(refused(
        store
            .replace_pending_inbound_if(key, missing, payload(), 199)
            .await
    ));
    assert!(refused(
        store
            .delete_pending_inbound_if(key, missing, 199, lease())
            .await
    ));
    // At the row's own length it is opened.
    assert!(needs_link(
        store.read_pending_inbound_bounded(key, 200, lease()).await
    ));

    // The group read does not know the sender's spelling yet, so it allows the longest one.
    assert!(refused(
        store
            .read_pending_inbound_group_bounded(key, 9, lease())
            .await
    ));
}

#[tokio::test]
async fn a_group_with_too_many_senders_is_refused_before_a_row_is_opened() {
    let data = data();
    let store = open(&data);
    let senders: Vec<String> = (0..401)
        .map(|n| format!("1555000{n:04}@s.whatsapp.net"))
        .collect();
    for sender in &senders[..400] {
        store
            .store_pending_inbound(G, sender, "m1", b"words")
            .await
            .unwrap();
    }
    let key = at(&senders[0], "m1");
    let found = store
        .read_pending_inbound_group_bounded(key, 9, lease())
        .await
        .unwrap();
    assert_eq!(found.unwrap().0, senders[0]);

    store
        .store_pending_inbound(G, &senders[400], "m1", b"words")
        .await
        .unwrap();
    spoil_every_row(&data);
    assert!(refused(
        store
            .read_pending_inbound_group_bounded(key, 9, lease())
            .await
    ));
}

type Call<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

fn number(n: u8) -> String {
    format!("1555000000{n}@s.whatsapp.net")
}

fn pending_at(id: &str) -> PendingInboundKey<'_> {
    at(A, id)
}

const WRITE_BATCHES: [(&str, bool); 12] = [
    ("put identities", false),
    ("delete identities", true),
    ("put sessions", false),
    ("delete sessions", true),
    ("store prekeys", false),
    ("remove prekeys", true),
    ("put sender keys", false),
    ("delete sender keys", true),
    ("put lid mappings", false),
    ("update device lists", false),
    ("store pending", false),
    ("delete pending", true),
];

/// Writes row `n` of the table `batch` works on.
fn seed<'a>(s: &'a SessionStore, batch: &'a str, n: u8) -> Call<'a, ()> {
    Box::pin(async move {
        let (address, group) = (number(n), format!("g:{n}"));
        match batch.split_once(' ').unwrap().1 {
            "identities" => s.put_identity(&address, [n; 32]).await,
            "sessions" => s.put_session(&address, &[n]).await,
            "prekeys" => s.store_prekey(n.into(), &[n], false).await,
            "sender keys" => s.put_sender_key(&group, &[n]).await,
            "lid mappings" => {
                let entry = mapping(&format!("l{n}"), &format!("p{n}"), 1);
                s.put_lid_mapping(&entry).await
            }
            "device lists" => {
                let record = devices(&format!("u{n}"), &[0]);
                s.update_device_list(record).await
            }
            "pending" => {
                let id = format!("m{n}");
                s.store_pending_inbound(G, A, &id, &[n]).await
            }
            other => panic!("{other}"),
        }
        .unwrap();
    })
}

/// The batch over rows 1 and 2.
fn write_batch<'a>(s: &'a SessionStore, batch: &'a str) -> Call<'a, Result<(), StoreError>> {
    Box::pin(async move {
        let addresses: [Arc<str>; 2] = [number(1).into(), number(2).into()];
        let groups: [Arc<str>; 2] = shared(&["g:1", "g:2"]).try_into().unwrap();
        let values = |names: &[Arc<str>; 2]| names.clone().map(|name| (name, bytes("new")));
        let row = |id| PendingInboundRow {
            chat: G,
            sender: A,
            id,
            message: b"new",
        };
        match batch {
            "put identities" => {
                let rows = addresses.map(|address| (address, [9; 32]));
                s.put_identities_batch(&rows).await
            }
            "delete identities" => s.delete_identities_batch(&addresses).await,
            "put sessions" => s.put_sessions_batch(&values(&addresses)).await,
            "delete sessions" => s.delete_sessions_batch(&addresses).await,
            "store prekeys" => {
                let keys = [(1, bytes("new")), (2, bytes("new"))];
                s.store_prekeys_batch(&keys, false).await
            }
            "remove prekeys" => s.remove_prekeys_batch(&[1, 2]).await,
            "put sender keys" => s.put_sender_keys_batch(&values(&groups)).await,
            "delete sender keys" => s.delete_sender_keys_batch(&groups).await,
            "put lid mappings" => {
                let entries = [mapping("l1", "p1", 9), mapping("l2", "p2", 9)];
                s.put_lid_mappings(&entries).await
            }
            "update device lists" => {
                let records = vec![devices("u1", &[9]), devices("u2", &[9])];
                s.update_device_lists(records).await
            }
            "store pending" => s.store_pending_inbound_batch(&[row("m1"), row("m2")]).await,
            "delete pending" => {
                let keys = [pending_at("m1"), pending_at("m2")];
                s.delete_pending_inbound_batch(&keys).await
            }
            other => panic!("{other}"),
        }
    })
}

/// The second row of each batch does not open, so the batch fails there.
#[tokio::test]
async fn a_write_batch_that_fails_part_way_leaves_nothing() {
    for (batch, needs_the_first) in WRITE_BATCHES {
        let data = data();
        let store = open(&data);
        if needs_the_first {
            seed(&store, batch, 1).await;
        }
        let before = rows(&data);
        seed(&store, batch, 2).await;
        for (key, _) in rows(&data) {
            if !before.iter().any(|(old, _)| *old == key) {
                raw(&data)
                    .execute(
                        "UPDATE wa_session SET value = zeroblob(length(value)) WHERE key = ?1",
                        [&key],
                    )
                    .unwrap();
            }
        }
        let spoiled = rows(&data);
        assert!(needs_link(write_batch(&store, batch).await), "{batch}");
        assert_eq!(rows(&data), spoiled, "{batch}");
    }
}

/// Writes `value` into row `n` of the table the read batch `batch` reads.
fn seed_value<'a>(s: &'a SessionStore, batch: &'a str, n: u8, value: u8) -> Call<'a, ()> {
    Box::pin(async move {
        match batch {
            "sessions" => s.put_session(&number(n), &[value]).await,
            "prekeys" => s.store_prekey(n.into(), &[value], false).await,
            "mutation macs" => s.put_mutation_macs("regular", 1, &[mac(n, value)]).await,
            "devices" => {
                let record = devices(&format!("u{n}"), &[value.into()]);
                s.update_device_list(record).await
            }
            "tokens" => {
                let entry = TcTokenEntry {
                    token: vec![value],
                    token_timestamp: 1,
                    sender_timestamp: None,
                };
                s.put_tc_token(&format!("t{n}"), &entry).await
            }
            other => panic!("{other}"),
        }
        .unwrap();
    })
}

/// The batch read of rows 1 and 2.
fn read_batch<'a>(s: &'a SessionStore, batch: &'a str) -> Call<'a, String> {
    Box::pin(async move {
        match batch {
            "sessions" => {
                let addresses = [number(1).into(), number(2).into()];
                format!("{:?}", s.get_sessions_batch(&addresses).await.unwrap())
            }
            "prekeys" => format!("{:?}", s.load_prekeys_batch(&[1, 2]).await.unwrap()),
            "mutation macs" => {
                let found = s.get_mutation_macs("regular", &[[1; 32], [2; 32]]).await;
                format!("{:?}", BTreeMap::from_iter(found.unwrap()))
            }
            "devices" => {
                let found = s.get_devices_batch(&["u1", "u2"]).await.unwrap();
                format!("{:?}", found.iter().map(json).collect::<Vec<_>>())
            }
            "tokens" => {
                let jids = ["t1", "t2"].map(String::from);
                let found = s.get_tc_tokens(&jids).await.unwrap();
                format!("{:?}", found.iter().map(json).collect::<Vec<_>>())
            }
            other => panic!("{other}"),
        }
    })
}

/// A write asked for after a batch read lands between its rows only if the read takes more than
/// one transaction.
#[test]
fn a_batch_read_is_one_snapshot() {
    one_blocking_thread().block_on(async {
        for batch in ["sessions", "prekeys", "mutation macs", "devices", "tokens"] {
            let data = data();
            let store = open(&data);
            seed_value(&store, batch, 1, 1).await;
            seed_value(&store, batch, 2, 2).await;
            let before = read_batch(&store, batch).await;

            let (release, gate) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || gate.recv());
            let mut reading = read_batch(&store, batch);
            start(&mut reading).await;
            let mut writing = seed_value(&store, batch, 2, 3);
            start(&mut writing).await;
            release.send(()).unwrap();

            assert_eq!(reading.await, before, "{batch}");
            writing.await;
            busy.await.unwrap().unwrap();
            assert_ne!(read_batch(&store, batch).await, before, "{batch}");
        }
    });
}

#[tokio::test]
async fn a_batch_of_pending_rows_leaves_a_held_chat_out() {
    let data = data();
    let store = open(&data);
    let nothing = rows(&data).len();
    raw(&data).execute(HOLD, [hash_of(ADDRESS)]).unwrap();
    let row = |chat| PendingInboundRow {
        chat,
        sender: A,
        id: "m1",
        message: b"words",
    };
    store
        .store_pending_inbound_batch(&[row(ADDRESS), row(G)])
        .await
        .unwrap();
    assert_eq!(rows(&data).len(), nothing + 1);
    assert_eq!(
        store.get_pending_inbound(ADDRESS, A, "m1").await.unwrap(),
        None
    );
}

/// Runs `write` until it starts and ends within one second of the clock, and says which second
/// its row is dated.
async fn written_at<F: Future<Output = Result<(), StoreError>>>(write: impl Fn() -> F) -> i64 {
    loop {
        let before = now_secs();
        write().await.unwrap();
        if now_secs() == before {
            return before;
        }
    }
}

/// brain's one difference from the port's store: when a token was last given to a contact is
/// not kept, so the port finds nothing to give them again. Their own token is kept as the port's
/// store keeps it.
#[tokio::test]
async fn no_sender_timestamp_is_kept_unlike_the_ports_store() {
    let data = data();
    let (ours, theirs) = (open(&data), InMemoryBackend::new());
    let backends: [(&dyn Backend, Option<i64>); 2] = [(&ours, None), (&theirs, Some(70))];
    for (s, given) in backends {
        let entry = TcTokenEntry {
            token: b"token".to_vec(),
            token_timestamp: 100,
            sender_timestamp: Some(70),
        };
        s.put_tc_token("t1", &entry).await.unwrap();
        s.touch_tc_token_sender_timestamp("t2", 70).await.unwrap();
        s.store_received_tc_token("t1", b"newer", 101)
            .await
            .unwrap();
        let held = s.get_tc_token("t1").await.unwrap().unwrap();
        assert_eq!(
            (held.token.as_slice(), held.token_timestamp),
            (&b"newer"[..], 101)
        );
        assert_eq!(held.sender_timestamp, given);
        // A touch alone makes no row.
        let touched = s.get_tc_token("t2").await.unwrap();
        assert_eq!(touched.and_then(|e| e.sender_timestamp), given);
        let rows = s.get_all_tc_token_jids().await.unwrap().len();
        assert_eq!(rows, 1 + usize::from(given.is_some()));
        // And no row lives by when it was given.
        let swept = s.delete_expired_tc_tokens(200, 60).await.unwrap();
        assert_eq!(swept, u32::from(given.is_none()));
    }
}

/// Every sweep deletes what is older than its cutoff, so a row dated at the cutoff stays.
#[tokio::test]
async fn a_row_dated_at_the_cutoff_survives_the_sweep() {
    let data = data();
    let store = open(&data);

    let token = TcTokenEntry {
        token: b"x".to_vec(),
        token_timestamp: 200,
        sender_timestamp: None,
    };
    store.put_tc_token("t", &token).await.unwrap();
    assert_eq!(store.delete_expired_tc_tokens(200, 0).await.unwrap(), 0);

    let at = written_at(|| store.save_base_key(A, "m1", b"base")).await;
    let gone = store.delete_expired_base_keys(at).await.unwrap();
    assert_eq!(gone, 0, "base key");
    let at = written_at(|| store.store_sent_message(G, "m1", b"sent")).await;
    let gone = store.delete_expired_sent_messages(at).await.unwrap();
    assert_eq!(gone, 0, "sent message");
    let at = written_at(|| store.store_pending_inbound(G, A, "m1", b"words")).await;
    let gone = store.delete_expired_pending_inbound(at).await.unwrap();
    assert_eq!(gone, 0, "pending message");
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

/// The port itself over this store: it builds with the durability hook, reads a message from a
/// chat and from a held one, and acknowledges both.
async fn the_port_reads_two_messages(data: &tempfile::TempDir) -> Arc<SessionStore> {
    let store = Arc::new(open(data));
    let held = Jid::new("15550000003", Server::Pn);
    raw(data)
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
        let device = client.persistence_manager().get_device_snapshot();
        server.deliver(first_message(&device.core, &from, "FIRST", "see you at ten").await);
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
    store
}

/// A held chat's words were never pending.
#[tokio::test(flavor = "multi_thread")]
async fn the_port_reads_over_the_store_and_a_held_message_is_never_pending() {
    the_port_reads_two_messages(&data()).await;
}

/// The connection the session keeps refuses a store a newer brain has migrated under it.
#[tokio::test]
async fn a_session_leaves_a_newer_brains_store_alone() {
    let data = data();
    let store = open(&data);
    store.put_identity(ADDRESS, [9; 32]).await.unwrap();
    let before = rows(&data);
    raw(&data)
        .execute_batch("UPDATE meta SET value = '999' WHERE key = 'schema_version'")
        .unwrap();

    let wrote = store.put_identity(ADDRESS, [8; 32]).await;

    assert_eq!(rows(&data), before, "a newer brain's store was written to");
    let refused = wrote.unwrap_err();
    let said = std::error::Error::source(&refused).map(ToString::to_string);
    assert!(
        said.as_ref()
            .is_some_and(|why| why.contains("update brain")),
        "{said:?}"
    );
    assert!(store.load_identity(ADDRESS).await.is_err());
}
