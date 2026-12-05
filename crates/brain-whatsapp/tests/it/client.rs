//! The client task against the fake WhatsApp, with a fake Keychain and a clock
//! the test moves by hand.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::files;
use brain_index::store::{MIGRATIONS, Store};
use brain_index::whatsapp::{WaAccount, WaState};
use brain_platform::clock::Clock;
use brain_platform::keychain::{Item, KeyError, Keychain};
use brain_whatsapp::hold::{self, ChatRef, Delete, Held, HeldBy, NamesLost};
use brain_whatsapp::{Deps, Ended, Event, SessionStore, Stop, Why, chat_hash, run};
use hmac::{Hmac, KeyInit, Mac};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use sha2::Sha256;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::store::commands::DeviceCommand;
use whatsapp_rust::store::persistence_manager::PersistenceManager;
use whatsapp_rust::wacore::libsignal::protocol::KeyPair;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::{DeviceStore, LidPnMappingEntry, ProtocolStore};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore_binary::Node;
use whatsapp_rust::waproto::protobuf::Message;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Jid, NodeBuilder, Server};

use crate::fake_server::{
    DEADLINE, FakeServer, Meet, Network, NoHttp, OWN_NUMBER, linked_device_on,
};
use crate::gate::{first_encrypted, first_message};
use crate::lines::{info, keep, words, zipped};

const SESSION_KEY: [u8; 32] = [0x11; 32];
const NAMES_KEY: [u8; 32] = [0x22; 32];

/// A Keychain holding the two keys, or refusing, which counts what is asked of
/// it.
#[derive(Clone)]
struct Keys {
    session: Result<[u8; 32], KeyError>,
    names: Result<[u8; 32], KeyError>,
    asked: Arc<Mutex<Vec<&'static str>>>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            session: Ok(SESSION_KEY),
            names: Ok(NAMES_KEY),
            asked: Arc::default(),
        }
    }
}

impl Keys {
    fn asked(&self) -> Vec<&'static str> {
        self.asked.lock().unwrap().clone()
    }
}

impl Keychain for Keys {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        self.asked.lock().unwrap().push("read");
        match item {
            Item::Session => self.session.clone(),
            Item::Names => self.names.clone(),
        }
        .map(|key| key.to_vec())
    }

    fn write(&self, _: Item, _: &[u8]) -> Result<(), KeyError> {
        self.asked.lock().unwrap().push("write");
        Ok(())
    }

    fn delete(&self, _: Item) -> Result<(), KeyError> {
        self.asked.lock().unwrap().push("delete");
        Ok(())
    }
}

/// A clock that moves when the test moves it.
#[derive(Clone)]
pub(crate) struct Hands(Arc<Mutex<(Timestamp, SignedDuration)>>);

impl Hands {
    pub(crate) fn new() -> Self {
        let at = Timestamp::from_second(1_800_000_000).unwrap();
        Hands(Arc::new(Mutex::new((at, SignedDuration::ZERO))))
    }

    pub(crate) fn advance(&self, by: Duration) {
        let mut face = self.0.lock().unwrap();
        face.0 += SignedDuration::try_from(by).unwrap();
    }

    /// Moves the clock just after it is next read, as time passes in the middle of what the
    /// reader does.
    pub(crate) fn advance_after_a_read(&self, by: Duration) {
        self.0.lock().unwrap().1 = SignedDuration::try_from(by).unwrap();
    }
}

impl Clock for Hands {
    fn now(&self) -> Timestamp {
        let mut face = self.0.lock().unwrap();
        let (at, then) = *face;
        *face = (at + then, SignedDuration::ZERO);
        at
    }

    fn today(&self) -> Date {
        self.now().to_zoned(TimeZone::UTC).date()
    }
}

/// A data folder whose WhatsApp account is in `state`, with no session.
pub(crate) fn account(state: Option<&str>) -> tempfile::TempDir {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(files::STORE);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    if let Some(state) = state {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0)",
        )
        .unwrap();
        raw.execute(
            "INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', ?1)",
            [state],
        )
        .unwrap();
    }
    data
}

pub(crate) fn sessions(data: &Path) -> Arc<SessionStore> {
    let key = |item| Keys::default().get(item).unwrap();
    let store = Store::open(data).unwrap();
    Arc::new(SessionStore::new(store, key(Item::Session), key(Item::Names)).unwrap())
}

/// A linked account whose session is stored, as linking leaves it.
pub(crate) async fn linked() -> tempfile::TempDir {
    let data = account(Some("linked"));
    let device = linked_device_on(sessions(data.path()), OWN_NUMBER).await;
    device.flush().await.unwrap();
    data
}

pub(crate) fn stored(data: &Path) -> WaAccount {
    Store::open(data).unwrap().wa_account().unwrap().unwrap()
}

pub(crate) fn tried(data: &Path) -> u32 {
    Store::open(data).unwrap().wa_backoff().unwrap()
}

/// The session's rows, as they lie in the store.
pub(crate) fn rows(data: &Path) -> Vec<(Vec<u8>, Vec<u8>)> {
    Store::open(data)
        .unwrap()
        .wa_read(|tx| tx.scan(&[]))
        .unwrap()
}

/// A client running on its own thread, as the daemon runs it.
struct Running {
    network: Network,
    clock: Hands,
    events: UnboundedReceiver<Event>,
    stop: Stop,
    thread: Option<JoinHandle<anyhow::Result<Ended>>>,
}

fn start(data: &Path, network: Network) -> Running {
    start_with(data, network, Keys::default(), Hands::new())
}

fn start_with(
    data: &Path,
    network: Network,
    keys: impl Keychain + Send + Sync + 'static,
    clock: Hands,
) -> Running {
    let (sender, events) = unbounded_channel();
    let deps = Deps {
        data: data.to_path_buf(),
        keychain: Arc::new(keys),
        transport: Arc::new(network.clone()),
        http: Arc::new(NoHttp),
        version: Some((2, 3000, 0)),
        certificates: NoiseCertPolicy::DangerSkipCertChainVerify,
        clock: Arc::new(clock.clone()),
        events: sender,
    };
    let stop = Stop::default();
    let asked = stop.clone();
    Running {
        network,
        clock,
        events,
        stop,
        thread: Some(std::thread::spawn(move || run(deps, asked))),
    }
}

impl Running {
    /// The next event `pick` takes.
    async fn event<T>(&mut self, what: &str, pick: impl Fn(Event) -> Option<T>) -> T {
        tokio::time::timeout(DEADLINE, async {
            loop {
                let event = self.events.recv().await.expect("the client ended");
                if let Some(found) = pick(event) {
                    return found;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the client never {what}"))
    }

    /// Waits until the connection numbered `n` is logged in.
    async fn up(&mut self, n: usize) -> FakeServer {
        let server = self.network.server(n).await;
        self.event("logged in", |e| matches!(e, Event::Up).then_some(()))
            .await;
        server
    }

    /// How long the client says it will wait before it connects again.
    async fn waiting(&mut self) -> Duration {
        let until = self
            .event("waited", |e| match e {
                Event::Waiting { until } => Some(until),
                _ => None,
            })
            .await;
        Duration::try_from(until.duration_since(self.clock.now())).unwrap()
    }

    /// Waits for the next wait, which is between `least` and `most` seconds,
    /// makes sure no connection is made during it, passes it, and returns it.
    async fn waits_out(&mut self, least: f64, most: f64) -> f64 {
        let before = self.network.count();
        let wait = self.waiting().await;
        assert!(
            (least..=most).contains(&wait.as_secs_f64()),
            "waited {wait:?}, not {least} to {most} seconds"
        );
        self.clock.advance(wait - Duration::from_millis(100));
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(
            self.network.count(),
            before,
            "it connected before the wait ended"
        );
        self.clock.advance(Duration::from_millis(100));
        self.network.server(before).await;
        wait.as_secs_f64()
    }

    async fn ended(&mut self) -> anyhow::Result<Ended> {
        let thread = self.thread.take().unwrap();
        tokio::time::timeout(DEADLINE, async {
            while !thread.is_finished() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the client did not end");
        thread.join().unwrap()
    }

    async fn stopped(&mut self) -> Ended {
        self.stop.stop();
        self.ended().await.unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_account_connects_once_and_stops_when_asked() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    // A connection logs in once, however long it stays.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(client.events.try_recv().is_err());
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert!(server.closed());
    assert_eq!(client.network.count(), 1);
    assert_eq!(stored(data.path()).state, WaState::Linked);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_wants_no_client_makes_no_connection() {
    for state in [None, Some("unlinked"), Some("attention")] {
        let data = account(state);
        let keys = Keys::default();
        let mut client = start_with(data.path(), Network::default(), keys.clone(), Hands::new());
        assert_eq!(client.ended().await.unwrap(), Ended::NotLinked, "{state:?}");
        assert_eq!(client.network.count(), 0);
        assert_eq!(keys.asked(), Vec::<&str>::new());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_account_with_no_session_needs_a_link_and_reads_no_key() {
    let data = account(Some("linked"));
    let keys = Keys::default();
    let mut client = start_with(data.path(), Network::default(), keys.clone(), Hands::new());
    assert_eq!(client.ended().await.unwrap(), Ended::NeedsLink);
    assert_eq!(client.network.count(), 0);
    assert_eq!(keys.asked(), Vec::<&str>::new());
    assert_eq!(stored(data.path()).state, WaState::Linked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_or_denied_keychain_makes_no_connection_and_writes_and_deletes_nothing() {
    for refusal in [KeyError::Locked, KeyError::Denied] {
        for item in [Item::Session, Item::Names] {
            let data = linked().await;
            let before = rows(data.path());
            let mut keys = Keys::default();
            match item {
                Item::Session => keys.session = Err(refusal.clone()),
                Item::Names => keys.names = Err(refusal.clone()),
            }
            let mut client =
                start_with(data.path(), Network::default(), keys.clone(), Hands::new());
            let told = client.ended().await.unwrap_err();
            assert_eq!(told.downcast_ref::<KeyError>(), Some(&refusal));
            assert_eq!(told.to_string(), "brain needs Keychain access");
            assert_eq!(client.network.count(), 0);
            assert!(!keys.asked().contains(&"write") && !keys.asked().contains(&"delete"));
            assert_eq!(rows(data.path()), before);
            assert_eq!(stored(data.path()).state, WaState::Linked);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_or_wrong_key_needs_a_link_and_writes_nothing() {
    let missing = Keys {
        session: Err(KeyError::Missing),
        ..Keys::default()
    };
    let no_names = Keys {
        names: Err(KeyError::Missing),
        ..Keys::default()
    };
    let wrong = Keys {
        session: Ok([0x33; 32]),
        ..Keys::default()
    };
    for keys in [missing, no_names, wrong] {
        let data = linked().await;
        let before = rows(data.path());
        let mut client = start_with(data.path(), Network::default(), keys.clone(), Hands::new());
        assert_eq!(client.ended().await.unwrap(), Ended::NeedsLink);
        assert_eq!(client.network.count(), 0);
        assert!(!keys.asked().contains(&"write") && !keys.asked().contains(&"delete"));
        assert_eq!(rows(data.path()), before);
        assert_eq!(stored(data.path()).state, WaState::Linked);
    }
}

/// Holds taken under a Names key that is gone, or another, would match nothing, so nothing is
/// connected and nothing says the link only has to be made again.
#[tokio::test(flavor = "multi_thread")]
async fn a_names_key_that_is_not_the_holds_connects_nothing() {
    let data = linked().await;
    let number = ChatRef::parse("+15550001111").unwrap();
    let held = Held {
        by: HeldBy::Person,
        delete: Delete::Now,
    };
    let store = Store::open(data.path()).unwrap();
    hold::set(
        store,
        &Keys::default(),
        &number,
        held,
        Timestamp::UNIX_EPOCH,
    )
    .unwrap();
    let gone = Err(KeyError::Missing);
    for names in [gone, Ok([0x33; 32])] {
        let keys = Keys {
            names,
            ..Keys::default()
        };
        let mut client = start_with(data.path(), Network::default(), keys.clone(), Hands::new());

        let ended = client.ended().await.unwrap_err();

        assert!(ended.is::<NamesLost>(), "{ended:#}");
        assert_eq!(client.network.count(), 0);
        assert!(!keys.asked().contains(&"write"));
    }
}

/// A linked account whose stored device was never paired would only register
/// anew, which nobody asked for.
#[tokio::test(flavor = "multi_thread")]
async fn a_linked_account_whose_device_was_never_paired_is_not_connected() {
    let data = account(Some("linked"));
    sessions(data.path()).create().await.unwrap();
    let mut client = start(data.path(), Network::default());
    assert_eq!(client.ended().await.unwrap(), Ended::NeedsLink);
    assert_eq!(client.network.count(), 0);
}

// The outcome table, one test a row.

pub(crate) fn stream_error(code: &str) -> Node {
    NodeBuilder::new("stream:error").attr("code", code).build()
}

pub(crate) fn conflict(kind: &str) -> Node {
    NodeBuilder::new("stream:error")
        .children([NodeBuilder::new("conflict").attr("type", kind).build()])
        .build()
}

pub(crate) fn failure(reason: u16) -> Node {
    NodeBuilder::new("failure")
        .attr("reason", reason.to_string())
        .build()
}

/// Row: the restart the server asks for is taken at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_515_restart_reconnects_at_once_and_a_second_one_in_a_row_waits() {
    let data = linked().await;
    let mut client = start(data.path(), Network::meeting([Meet::LogIn, Meet::Silent]));
    client.up(0).await.deliver(stream_error("515"));
    let second = client.network.server(1).await;
    while let Ok(event) = client.events.try_recv() {
        assert!(
            !matches!(event, Event::Waiting { .. }),
            "it waited before the restart"
        );
    }
    // The server asks again before anything logged in: that one waits.
    second.open().await;
    second.deliver(stream_error("515"));
    client.waits_out(1.0, 2.0).await;
    client.up(2).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// Row: a lost link is tried again after a wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_reconnects_after_a_wait() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    client.up(0).await.drop_link();
    client.waits_out(0.5, 1.0).await;
    client.up(1).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert_eq!(stored(data.path()).state, WaState::Linked);
}

/// Row: a connection that cannot be made is tried again, each time later and
/// not on the beat, until a logout ends it for good.
#[tokio::test(flavor = "multi_thread")]
async fn reconnect_backs_off_with_jitter_and_stops_on_logout() {
    let data = linked().await;
    let mut client = start(
        data.path(),
        Network::meeting([
            Meet::Refuse,
            Meet::Refuse,
            Meet::Refuse,
            Meet::Say(Box::new(failure(401))),
        ]),
    );
    client.network.server(0).await;
    let mut jittered = false;
    for least in [0.5, 1.0, 2.0] {
        jittered |= client.waits_out(least, least * 2.0).await > least;
    }
    // A wait of exactly the half, three times, is one chance in 2^96.
    assert!(jittered, "no random part was added");
    assert_eq!(client.ended().await.unwrap(), Ended::LoggedOut);
    assert_eq!(client.network.count(), 4);
    assert_eq!(stored(data.path()).state, WaState::Unlinked);
}

/// Rows: a server's own trouble, and a stream error that names none brain knows,
/// are tried again after a wait.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_error_reconnects_after_a_wait() {
    for first in [
        failure(500),
        failure(503),
        stream_error("503"),
        stream_error("999"),
    ] {
        let data = linked().await;
        let said = format!("{first:?}");
        let mut client = start(data.path(), Network::meeting([Meet::Say(Box::new(first))]));
        let server = client.network.server(0).await;
        // A stream error is followed by the server closing the stream.
        if said.contains("stream:error") {
            tokio::time::sleep(Duration::from_millis(300)).await;
            server.drop_link();
        }
        client.waits_out(0.5, 1.0).await;
        client.up(1).await;
        assert_eq!(client.stopped().await, Ended::Stopped, "{said}");
        assert_eq!(stored(data.path()).state, WaState::Linked, "{said}");
    }
}

/// The connection the client keeps refuses a store a newer brain has migrated under it, before
/// it counts another attempt.
#[tokio::test(flavor = "multi_thread")]
async fn the_client_leaves_a_newer_brains_store_alone() {
    let data = linked().await;
    let first = Meet::Say(Box::new(failure(503)));
    let mut client = start(data.path(), Network::meeting([first]));
    client.network.server(0).await;
    let wait = client.waiting().await;
    let raw = Connection::open(data.path().join(files::STORE)).unwrap();
    let attempts = || -> u32 {
        raw.query_row("SELECT attempt FROM wa_backoff", [], |r| r.get(0))
            .unwrap()
    };
    let before = attempts();
    raw.execute_batch("UPDATE meta SET value = '999' WHERE key = 'schema_version'")
        .unwrap();

    client.clock.advance(wait);
    // Whichever comes: the client ends, or dials again.
    tokio::time::timeout(DEADLINE, async {
        while !client.thread.as_ref().unwrap().is_finished() && client.network.count() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("neither ended nor dialled");

    assert_eq!(attempts(), before, "a newer brain's store was written to");
    let said = format!("{:#}", client.ended().await.unwrap_err());
    assert!(said.contains("update brain"), "{said}");
}

/// Row: a rate limit is waited out for five minutes, the longest the count of
/// attempts ever gives, however long the connection had been up, and a restart
/// of the daemon does not cut it short.
#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limit_waits_five_minutes_and_over_a_restart() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    client.clock.advance(Duration::from_secs(61));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(tried(data.path()), 0);
    server.deliver(stream_error("429"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    server.drop_link();
    let wait = client.waiting().await;
    assert_eq!(wait, Duration::from_secs(300));
    let until = client.clock.now() + SignedDuration::from_secs(300);
    assert_eq!(stored(data.path()).ban_until, Some(until));
    assert_eq!(ban_code(data.path()), Some(429));
    assert_eq!(stored(data.path()).state, WaState::Linked);
    assert_eq!(client.stopped().await, Ended::Stopped);

    let clock = client.clock.clone();
    let mut again = start_with(data.path(), Network::default(), Keys::default(), clock);
    assert_eq!(again.waiting().await, Duration::from_secs(300));
    again.clock.advance(Duration::from_secs(299));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(again.network.count(), 0);
    again.clock.advance(Duration::from_secs(1));
    again.up(0).await;
    assert_eq!(ban_code(data.path()), None);
    assert_eq!(again.stopped().await, Ended::Stopped);
}

/// A daemon that stops before the server has closed the connection still keeps
/// what it was told.
#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limit_told_before_a_stop_is_kept() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    server.deliver(stream_error("429"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    let until = client.clock.now() + SignedDuration::from_secs(300);
    assert_eq!(stored(data.path()).ban_until, Some(until));
}

/// Row: only a logout reads as one.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_real_logout_ends_as_logged_out() {
    let on_connect = [(Some(failure(401)), None)];
    let later = [
        stream_error("401"),
        stream_error("516"),
        conflict("device_removed"),
    ]
    .map(|node| (None, Some(node)));
    for (greeting, after) in on_connect.into_iter().chain(later) {
        let data = linked().await;
        let said = format!("{greeting:?} {after:?}");
        let plan = greeting.map(|node| Meet::Say(Box::new(node)));
        let mut client = start(data.path(), Network::meeting(plan));
        if let Some(after) = after {
            client.up(0).await.deliver(after);
        }
        assert_eq!(client.ended().await.unwrap(), Ended::LoggedOut, "{said}");
        assert_eq!(client.network.count(), 1, "{said}");
        assert_eq!(stored(data.path()).state, WaState::Unlinked, "{said}");
    }
}

/// Rows: what only a person can mend ends the client for good, with the session
/// kept, and a restart of the daemon does not try again.
#[tokio::test(flavor = "multi_thread")]
async fn what_only_a_person_can_mend_stops_for_good_and_keeps_the_session() {
    let on_connect = [
        (failure(403), Why::Locked),
        (failure(406), Why::Refused(Some(406))),
        (failure(405), Why::Outdated),
        (failure(409), Why::UserAgent),
        (failure(418), Why::Refused(Some(418))),
        (failure(402), Why::Refused(Some(402))),
        (NodeBuilder::new("failure").build(), Why::Refused(Some(0))),
    ]
    .map(|(node, why)| (Some(node), None, why));
    let later = [
        (conflict("replaced"), Why::Replaced),
        (stream_error("409"), Why::Replaced),
        // The port calls this one a logout, and it is not one brain knows.
        (conflict("something_new"), Why::Refused(None)),
    ]
    .map(|(node, why)| (None, Some(node), why));
    for (greeting, after, why) in on_connect.into_iter().chain(later) {
        let data = linked().await;
        let said = format!("{greeting:?} {after:?}");
        let plan = greeting.map(|node| Meet::Say(Box::new(node)));
        let mut client = start(data.path(), Network::meeting(plan));
        if let Some(after) = after {
            client.up(0).await.deliver(after);
        }
        assert_eq!(
            client.ended().await.unwrap(),
            Ended::Attention(why),
            "{said}"
        );
        assert_eq!(client.network.count(), 1, "{said}");
        assert_eq!(stored(data.path()).state, WaState::Attention, "{said}");
        assert!(!rows(data.path()).is_empty(), "{said}");

        let mut again = start(data.path(), Network::default());
        assert_eq!(again.ended().await.unwrap(), Ended::NotLinked, "{said}");
        assert_eq!(again.network.count(), 0, "{said}");
    }
}

// The count of attempts.

#[tokio::test(flavor = "multi_thread")]
async fn the_count_of_attempts_survives_a_restart() {
    let data = linked().await;
    Store::open(data.path()).unwrap().wa_set_backoff(4).unwrap();
    let mut client = start(data.path(), Network::default());
    client.waits_out(4.0, 8.0).await;
    client.up(0).await;
    assert_eq!(tried(data.path()), 5);
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// A daemon that dies mid-dial still counts that dial.
#[tokio::test(flavor = "multi_thread")]
async fn an_attempt_is_counted_before_it_is_made() {
    let data = linked().await;
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    client.network.server(0).await;
    assert_eq!(tried(data.path()), 1);
    assert_eq!(client.stopped().await, Ended::Stopped);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_count_resets_only_after_a_minute_up() {
    let data = linked().await;
    Store::open(data.path()).unwrap().wa_set_backoff(4).unwrap();
    let mut client = start(data.path(), Network::default());
    client.waits_out(4.0, 8.0).await;
    client.up(0).await.drop_link();
    // It dropped inside a minute: five attempts so far, so half of 16 seconds
    // at the least.
    client.waits_out(8.0, 16.0).await;
    client.up(1).await;
    client.clock.advance(Duration::from_secs(59));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(tried(data.path()), 6);
    client.clock.advance(Duration::from_secs(1));
    tokio::time::timeout(DEADLINE, async {
        while tried(data.path()) != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a minute up did not reset the count");
    // Once for a connection, not for as long as it stays up.
    Store::open(data.path()).unwrap().wa_set_backoff(3).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(tried(data.path()), 3);
    Store::open(data.path()).unwrap().wa_set_backoff(0).unwrap();
    client.network.server(1).await.drop_link();
    client.waits_out(0.5, 1.0).await;
    client.up(2).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// A Keychain whose prompt is answered only after brain has asked to stop.
struct Prompt(Keys, std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl Keychain for Prompt {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        // Hung up once answered, so the second read passes straight on.
        let _ = self.1.lock().unwrap().recv();
        self.0.read(item)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.0.write(item, bytes)
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.0.delete(item)
    }
}

/// A client the daemon gave up on at a prompt dials nothing when the prompt is
/// answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_keychain_waits_makes_no_connection() {
    let data = linked().await;
    let (answer, asked) = std::sync::mpsc::channel();
    let keys = Prompt(Keys::default(), std::sync::Mutex::new(asked));
    let mut client = start_with(data.path(), Network::default(), keys, Hands::new());
    client.stop.stop();
    drop(answer);
    assert_eq!(client.ended().await.unwrap(), Ended::Stopped);
    // Not even counted as an attempt.
    assert_eq!(tried(data.path()), 0);
    assert_eq!(client.network.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_during_a_wait_ends_it_with_no_connection() {
    let data = linked().await;
    Store::open(data.path()).unwrap().wa_set_backoff(9).unwrap();
    let mut client = start(data.path(), Network::default());
    client.waiting().await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert_eq!(client.network.count(), 0);
    assert_eq!(tried(data.path()), 9);
}

// A temporary ban.

fn banned(expire: &str) -> Node {
    NodeBuilder::new("failure")
        .attr("reason", "402")
        .attr("code", "101")
        .attr("expire", expire)
        .build()
}

fn ban_code(data: &Path) -> Option<i32> {
    Connection::open(data.join(files::STORE))
        .unwrap()
        .query_row("SELECT ban_code FROM wa_account", [], |r| r.get(0))
        .unwrap()
}

/// Row: a temporary ban is waited out to its end, and then the account is as it
/// was.
#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_ban_is_recorded_and_waited_out() {
    let data = linked().await;
    let mut client = start(
        data.path(),
        Network::meeting([Meet::Say(Box::new(banned("3600")))]),
    );
    client.network.server(0).await;
    let wait = client.waiting().await;
    assert_eq!(wait, Duration::from_secs(3600));
    let account = stored(data.path());
    assert_eq!(account.state, WaState::Linked);
    assert_eq!(
        account.ban_until,
        Some(client.clock.now() + SignedDuration::from_secs(3600))
    );
    assert_eq!(ban_code(data.path()), Some(101));
    client.clock.advance(Duration::from_secs(3599));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(client.network.count(), 1);
    client.clock.advance(Duration::from_secs(1));
    client.up(1).await;
    assert_eq!(stored(data.path()).ban_until, None);
    assert_eq!(ban_code(data.path()), None);
    assert_eq!(client.stopped().await, Ended::Stopped);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ban_is_still_waited_out_after_a_restart() {
    let data = linked().await;
    let clock = Hands::new();
    let until = clock.now() + SignedDuration::from_secs(7200);
    Store::open(data.path())
        .unwrap()
        .wa_set_ban(Some((101, until)))
        .unwrap();
    let mut client = start_with(data.path(), Network::default(), Keys::default(), clock);
    assert_eq!(client.waiting().await, Duration::from_secs(7200));
    assert_eq!(client.network.count(), 0);
    client.clock.advance(Duration::from_secs(7200));
    client.up(0).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// An end no clock can hold is no end brain can wait for.
#[tokio::test(flavor = "multi_thread")]
async fn a_ban_with_an_end_out_of_reach_needs_the_person() {
    let data = linked().await;
    let mut client = start(
        data.path(),
        Network::meeting([Meet::Say(Box::new(banned("9000000000000000")))]),
    );
    assert_eq!(
        client.ended().await.unwrap(),
        Ended::Attention(Why::Refused(Some(402)))
    );
    assert_eq!(client.network.count(), 1);
}

// Pairing.

/// The `pair-success` a phone's scan of this client's code brings, signed as the
/// port checks it.
pub(crate) async fn pair_success(session: Arc<SessionStore>) -> Node {
    let device = session.load().await.unwrap().unwrap();
    let account = KeyPair::generate(&mut rand::rng());
    let mut identity = wa::ADVDeviceIdentity::default();
    identity.key_index = Some(1);
    let identity = identity.encode_to_vec();
    let covered = [
        &[6, 0][..],
        &identity,
        device.identity_key.public_key.public_key_bytes(),
    ]
    .concat();
    let signature = account
        .private_key
        .calculate_signature(&covered, &mut rand::rng())
        .unwrap();
    let mut signed = wa::ADVSignedDeviceIdentity::default();
    signed.details = Some(identity);
    signed.account_signature_key = Some(account.public_key.public_key_bytes().to_vec());
    signed.account_signature = Some(signature.to_vec());
    let signed = signed.encode_to_vec();
    let mut mac = Hmac::<Sha256>::new_from_slice(&device.adv_secret_key).unwrap();
    mac.update(&signed);
    let mut container = wa::ADVSignedDeviceIdentityHMAC::default();
    container.hmac = Some(mac.finalize().into_bytes().to_vec());
    container.details = Some(signed);
    NodeBuilder::new("iq")
        .attr("from", Jid::new("", Server::Pn))
        .attr("id", "PAIR")
        .attr("type", "set")
        .children([NodeBuilder::new("pair-success")
            .children([
                NodeBuilder::new("device-identity")
                    .bytes(container.encode_to_vec())
                    .build(),
                NodeBuilder::new("device")
                    .attr("jid", Jid::new(OWN_NUMBER, Server::Pn).with_device(1))
                    .attr(
                        "lid",
                        Jid::new("100000000000001", Server::Lid).with_device(1),
                    )
                    .build(),
            ])
            .build()])
        .build()
}

fn login(server: &FakeServer) -> wa::ClientPayload {
    wa::ClientPayload::decode_from_slice(&server.payload()).unwrap()
}

/// The server ends the connection right after a pairing, and the next one logs
/// in as the paired device.
#[tokio::test(flavor = "multi_thread")]
async fn pairing_survives_the_515_restart() {
    let data = account(Some("linking"));
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    let first = client.network.server(0).await;
    first.open().await;
    assert_eq!(login(&first).username, None);
    first.deliver(pair_success(sessions(data.path())).await);
    first
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    first.deliver(stream_error("515"));
    let no_wait = client
        .event("logged in", |e| match e {
            Event::Up => Some(true),
            Event::Waiting { .. } => Some(false),
            _ => None,
        })
        .await;
    assert!(no_wait, "it waited before the restart");
    let second = client.network.server(1).await;
    assert_eq!(login(&second).username, Some(15550000001));
    // What a device sends right after it is paired has time to leave.
    sends(&second, "iq", "set passive").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    // A login is the link made.
    let account = stored(data.path());
    assert_eq!(account.state, WaState::Linked);
    assert_eq!(account.number_tail.as_deref(), Some("0001"));
    assert_inside_the_list(&first);
    assert_inside_the_list(&second);
}

/// Codes for a phone to scan, as a server offers them to a device not linked yet.
pub(crate) fn codes(refs: &[&str]) -> Node {
    NodeBuilder::new("iq")
        .attr("from", Jid::new("", Server::Pn))
        .attr("id", "CODES")
        .attr("type", "set")
        .children([NodeBuilder::new("pair-device")
            .children(
                refs.iter()
                    .map(|r| NodeBuilder::new("ref").bytes(r.as_bytes().to_vec()).build())
                    .collect::<Vec<_>>(),
            )
            .build()])
        .build()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_code_to_scan_is_told_and_the_scan_after_it() {
    let data = account(Some("linking"));
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    let first = client.network.server(0).await;
    first.open().await;
    for reference in ["ref-one", "ref-two"] {
        first.deliver(codes(&[reference]));
        let code = client
            .event("told a code", |e| match e {
                Event::Code(code) => Some(code),
                _ => None,
            })
            .await;
        assert!(code.contains(reference), "{reference} is not in the code");
    }
    first.deliver(pair_success(sessions(data.path())).await);
    client
        .event("told of the scan", |e| {
            matches!(e, Event::Paired).then_some(())
        })
        .await;
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// Whether the events still queued hold a confirmed sign out.
fn signed_out(client: &mut Running) -> bool {
    std::iter::from_fn(|| client.events.try_recv().ok()).any(|e| matches!(e, Event::SignedOut))
}

/// A sign out asks WhatsApp to forget this device before the connection closes, and says so only
/// when WhatsApp confirms it.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_out_removes_the_device_and_says_whether_whatsapp_confirmed() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    client.stop.sign_out();
    assert_eq!(client.ended().await.unwrap(), Ended::Stopped);
    let removal = server
        .sent()
        .into_iter()
        .find(|n| {
            n.as_node_ref()
                .get_optional_child("remove-companion-device")
                .is_some()
        })
        .expect("the device was never removed");
    assert!(allowed(&removal), "{removal:?}");
    assert!(server.closed());
    assert!(signed_out(&mut client));
    assert_inside_the_list(&server);

    // With no connection there is nobody to ask.
    let data = linked().await;
    Store::open(data.path()).unwrap().wa_set_backoff(9).unwrap();
    let mut offline = start(data.path(), Network::default());
    offline.waiting().await;
    offline.stop.sign_out();
    assert_eq!(offline.ended().await.unwrap(), Ended::Stopped);
    assert!(!signed_out(&mut offline));
    assert_eq!(offline.network.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_whatsapp_refuses_is_not_said_to_be_done() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    server.refuse_removal();
    client.stop.sign_out();
    assert_eq!(client.ended().await.unwrap(), Ended::Stopped);
    assert!(!signed_out(&mut client));
}

/// A stop is not a sign out: the device stays linked.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_removes_nothing() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert!(!server.sent().iter().any(|n| {
        n.as_node_ref()
            .get_optional_child("remove-companion-device")
            .is_some()
    }));
}

/// The port ends its run without writing what a failed save left. A disk that
/// failed at the pairing must not make a link that worked look unfinished.
#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_that_failed_to_save_is_written_before_the_restart() {
    let data = account(Some("linking"));
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    let first = client.network.server(0).await;
    first.open().await;
    let pairing = pair_success(sessions(data.path())).await;
    let unpaired = rows(data.path());
    assert_eq!(unpaired.len(), 1, "the device is not the only row");
    let device: String = unpaired[0].0.iter().map(|b| format!("{b:02x}")).collect();
    let disk = Connection::open(data.path().join(files::STORE)).unwrap();
    disk.execute_batch(&format!(
        "CREATE TRIGGER full BEFORE UPDATE ON wa_session WHEN old.key = X'{device}'
         BEGIN SELECT RAISE(ABORT, 'disk full'); END"
    ))
    .unwrap();
    first.deliver(pairing);
    first
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    disk.execute_batch("DROP TRIGGER full").unwrap();
    first.deliver(stream_error("515"));
    let second = client.network.server(1).await;
    // The connection is asked for before its handshake has said who logs in.
    second.open().await;
    assert_eq!(login(&second).username, Some(15550000001));
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// A connection that opens and never logs in is not up, however long it lasts.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_never_logs_in_is_not_up() {
    let data = linked().await;
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    client.network.server(0).await.open().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    client.clock.advance(Duration::from_secs(61));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(client.events.try_recv().is_err());
    assert_eq!(tried(data.path()), 1);
    assert_eq!(client.stopped().await, Ended::Stopped);
}

/// brain stopping while a code waits to be scanned says nothing about the link.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_linking_leaves_the_link_open() {
    let data = account(Some("linking"));
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    client.network.server(0).await.open().await;
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert_eq!(stored(data.path()).state, WaState::Linking);
}

/// Only a person can scan another code, so a link that does not finish is over.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_does_not_finish_is_not_tried_again() {
    let no_codes_left = NodeBuilder::new("iq")
        .attr("from", Jid::new("", Server::Pn))
        .attr("id", "CODES")
        .attr("type", "set")
        .children([NodeBuilder::new("pair-device").build()])
        .build();
    for said in [None, Some(no_codes_left), Some(stream_error("515"))] {
        let data = account(Some("linking"));
        let how = format!("{said:?}");
        let mut client = start(data.path(), Network::meeting([Meet::Silent]));
        let server = client.network.server(0).await;
        server.open().await;
        match said {
            Some(node) => server.deliver(node),
            None => server.drop_link(),
        }
        assert_eq!(client.ended().await.unwrap(), Ended::NotPaired, "{how}");
        assert_eq!(client.network.count(), 1, "{how}");
        assert_eq!(stored(data.path()).state, WaState::Unlinked, "{how}");
    }
}

// Read only.

/// Every kind of thing WhatsApp says to a linked device, from a stranger, a
/// group and the person's own phone.
async fn a_full_session(data: &Path, server: &FakeServer) {
    let device = sessions(data).load().await.unwrap().unwrap();
    let stranger = Jid::new("15550000002", Server::Pn);
    let phone = Jid::new(OWN_NUMBER, Server::Pn);
    let ib = |child: Node| server.deliver(NodeBuilder::new("ib").children([child]).build());
    // The backlog a reconnect brings is announced, asked for in batches, and ends.
    ib(NodeBuilder::new("offline_preview")
        .attr("count", "1")
        .build());
    ib(NodeBuilder::new("offline").attr("count", "0").build());
    // Something of the account's changed while this device was away.
    ib(NodeBuilder::new("dirty")
        .attr("type", "account_sync")
        .attr("timestamp", "1800000000")
        .build());
    server.deliver(first_message(&device, &stranger, "M1", "see you at ten").await);
    server.deliver(history(&device, &stranger).await);
    let mut own = first_message(&device, &phone, "M2", "note to self").await;
    own.attrs.insert("category", "peer");
    server.deliver(own);
    let unreadable = |from: Jid, id: &str| {
        NodeBuilder::new("message")
            .attr("from", from)
            .attr("id", id)
            .attr("t", "1800000000")
            .attr("type", "text")
    };
    let cipher = |kind: &str| {
        NodeBuilder::new("enc")
            .attr("type", kind)
            .attr("v", "2")
            .bytes(vec![7u8; 64])
            .build()
    };
    // What the person sent from their phone comes to this device too.
    let mut sent = first_message(&device, &phone, "M6", "on my way").await;
    sent.attrs.insert("recipient", stranger.clone());
    server.deliver(sent);
    // The next one's failure has the port ask the phone for it, once, over the session the
    // phone's own messages make. Chats are read side by side, and this server refuses the keys
    // to open a session any other way.
    answered(server, "M6").await;
    // Encrypted to a key this device does not have, so it asks for it again.
    let mut stale = device.clone();
    stale.signed_pre_key_id += 1;
    server.deliver(first_message(&stale, &stranger, "M5", "lost").await);
    server.deliver(
        unreadable(stranger.clone(), "M3")
            .children([cipher("msg")])
            .build(),
    );
    server.deliver(
        unreadable(Jid::new("120363000000000001", Server::Group), "M4")
            .attr("participant", stranger.clone())
            .children([cipher("skmsg")])
            .build(),
    );
    server.deliver(
        NodeBuilder::new("call")
            .attr("from", stranger.clone())
            .attr("id", "C1")
            .attr("t", "1800000000")
            .children([NodeBuilder::new("offer")
                .attr("call-id", "CALL1")
                .attr("call-creator", stranger.clone())
                .children([NodeBuilder::new("audio")
                    .attr("enc", "opus")
                    .attr("rate", "16000")
                    .build()])
                .build()])
            .build(),
    );
    server.deliver(
        NodeBuilder::new("iq")
            .attr("from", Jid::new("", Server::Pn))
            .attr("id", "PING1")
            .attr("type", "get")
            .attr("xmlns", "urn:xmpp:ping")
            .children([NodeBuilder::new("ping").build()])
            .build(),
    );
    server.deliver(
        NodeBuilder::new("notification")
            .attr("from", Jid::new("", Server::Pn))
            .attr("id", "N1")
            .attr("type", "server_sync")
            .children([NodeBuilder::new("collection")
                .attr("name", "regular")
                .attr("version", "2")
                .build()])
            .build(),
    );
    server.deliver(
        NodeBuilder::new("receipt")
            .attr("from", stranger.clone())
            .attr("id", "SENT1")
            .attr("type", "read")
            .attr("t", "1800000000")
            .build(),
    );
    reinstalls(data, server, &stranger).await;
}

/// A message the person's phone sends this device alone.
async fn from_the_phone(device: &Device, id: &str, message: &wa::Message) -> Node {
    let phone = Jid::new(OWN_NUMBER, Server::Pn);
    let mut node = first_encrypted(device, &phone, id, message).await;
    node.attrs.insert("category", "peer");
    node
}

/// The history the phone offers: a chat with `contact`, with the trusted contact
/// token they gave this account and when it last gave them one.
async fn history(device: &Device, contact: &Jid) -> Node {
    let mut chat = wa::Conversation::default();
    chat.id = contact.to_string();
    chat.tc_token = Some(b"theirs".to_vec());
    chat.tc_token_timestamp = Some(now_secs() as u64);
    chat.tc_token_sender_timestamp = Some(now_secs() as u64);
    let mut sync = wa::HistorySync::default();
    sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
    sync.conversations = vec![chat];
    carrying(device, "HISTORY", &sync).await
}

/// The phone's message that carries `sync` inline.
async fn carrying(device: &Device, carrier: &str, sync: &wa::HistorySync) -> Node {
    let mut notice = wa::message::HistorySyncNotification::default();
    notice.sync_type = Some(wa::message::HistorySyncType::RECENT);
    notice.initial_hist_bootstrap_inline_payload = Some(zipped(sync));
    notifying(device, carrier, notice).await
}

/// The phone's message that says `notice` of a chunk of history.
async fn notifying(
    device: &Device,
    carrier: &str,
    notice: wa::message::HistorySyncNotification,
) -> Node {
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(wa::message::protocol_message::Type::HISTORY_SYNC_NOTIFICATION);
    protocol.history_sync_notification = Some(notice).into();
    let mut message = wa::Message::default();
    message.protocol_message = Some(protocol).into();
    from_the_phone(device, carrier, &message).await
}

/// `contact` installs WhatsApp again, as the server tells it, once the token the
/// history carried for them is stored.
async fn reinstalls(data: &Path, server: &FakeServer, contact: &Jid) {
    let session = sessions(data);
    tokio::time::timeout(DEADLINE, async {
        while session.get_tc_token(&contact.user).await.unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the history's token was never stored");
    // The rest of what the history says of them is stored right after.
    tokio::time::sleep(Duration::from_millis(500)).await;
    server.deliver(
        NodeBuilder::new("notification")
            .attr("from", contact.clone())
            .attr("id", "N2")
            .attr("type", "encrypt")
            .attr("t", "1800000000")
            .children([NodeBuilder::new("identity").build()])
            .build(),
    );
    server
        .wait_for("its answer to the new identity", |node| {
            node.as_node_ref()
                .attrs()
                .optional_string("id")
                .is_some_and(|id| id == "N2")
        })
        .await;
}

/// Who a stanza goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum To {
    /// WhatsApp's own servers.
    Server,
    /// The person's own account: their phone and other devices.
    Own,
    /// Anyone else, a person or a group.
    Other,
}

/// What of a stanza the list is keyed on: its tag, its kind, its category and
/// who it goes to.
fn key(node: &Node) -> (String, String, String, To) {
    let node = node.as_node_ref();
    let attr = |name: &str| {
        node.attrs()
            .optional_string(name)
            .map(|v| v.into_owned())
            .unwrap_or_default()
    };
    let child = node
        .children()
        .and_then(|c| c.first())
        .map(|c| c.tag.to_string())
        .unwrap_or_default();
    let kind = match &*node.tag {
        "ack" => attr("class"),
        "ib" => child,
        "iq" => format!("{} {}", attr("type"), attr("xmlns"))
            .trim()
            .to_owned(),
        "receipt" if child == "offer" => child,
        _ => attr("type"),
    };
    let to = match node.attrs().optional_jid("to") {
        None => To::Server,
        Some(jid) if jid.user.is_empty() => To::Server,
        Some(jid) if jid.user == OWN_NUMBER || jid.user == "100000000000001" => To::Own,
        Some(_) => To::Other,
    };
    (node.tag.to_string(), kind, attr("category"), to)
}

/// Everything that may leave this device, written by hand: tag, kind, category
/// and destination, each with why. brain says nothing to another person.
const ALLOWED: &[(&str, &str, &str, &[To])] = &[
    // The web client's session mark, sent on login.
    ("ib", "unified_session", "", &[To::Server]),
    // The backlog a reconnect brings is sent only as it is asked for.
    ("ib", "offline_batch", "", &[To::Server]),
    // Telling WhatsApp that what it marked as changed has been seen, or it
    // says so on every login.
    ("iq", "set urn:xmpp:whatsapp:dirty", "", &[To::Server]),
    // The phone is told a chunk of history arrived, and does not send it again.
    ("receipt", "hist_sync", "", &[To::Own]),
    // The active mark. The offline backlog follows it, and the port has no way
    // to leave it out.
    ("iq", "set passive", "", &[To::Server]),
    // What a web client reads on login: its flags, the block list, privacy
    // settings, and the person's own devices.
    ("iq", "get abt", "", &[To::Server]),
    ("iq", "get blocklist", "", &[To::Server]),
    ("iq", "get privacy", "", &[To::Server]),
    ("iq", "get usync", "", &[To::Server]),
    // The keys others encrypt to: uploading them and checking the upload.
    ("iq", "set encrypt", "", &[To::Server]),
    ("iq", "get encrypt", "", &[To::Server]),
    // App state: the phone's own settings, synced down.
    ("iq", "set w:sync:app:state", "", &[To::Server]),
    // Which hosts have media. A history chunk too large to come inline is a blob there, and the
    // port asks before it fetches one, with no way for brain to give it the hosts instead. It
    // names no chat and no file.
    ("iq", "set w:m", "", &[To::Server]),
    // This device taking itself off the account, when the person unlinks it.
    ("iq", "set md", "", &[To::Server]),
    // The keepalive, and the answers to the server's own questions.
    ("iq", "get w:p", "", &[To::Server]),
    ("iq", "result", "", &[To::Server]),
    // Every stanza received is acknowledged, or the server sends it again.
    ("ack", "message", "", &[To::Other, To::Own]),
    ("ack", "call", "", &[To::Other, To::Own]),
    ("ack", "receipt", "", &[To::Other, To::Own]),
    ("ack", "notification", "", &[To::Server, To::Other, To::Own]),
    // The delivery receipt the protocol requires. An unavailable client's is
    // `inactive`, which shows the sender no tick.
    ("receipt", "inactive", "", &[To::Other]),
    // The same for the person's own phone: what it sent, and what it told this
    // device alone.
    ("receipt", "sender", "", &[To::Own]),
    ("receipt", "peer_msg", "", &[To::Own]),
    // A message this device could not decrypt is asked for again.
    ("receipt", "retry", "", &[To::Other, To::Own]),
    // The port answers an incoming call's offer, so a caller can see it arrived.
    ("receipt", "offer", "", &[To::Other]),
    // Asking the person's own phone for a key or a message, never anyone else.
    ("message", "text", "peer", &[To::Own]),
];

fn allowed(node: &Node) -> bool {
    let (tag, kind, category, to) = key(node);
    ALLOWED
        .iter()
        .any(|a| a.0 == tag && a.1 == kind && a.2 == category && a.3.contains(&to))
}

/// Nothing this connection sent is off the list.
pub(crate) fn assert_inside_the_list(server: &FakeServer) {
    let outside: Vec<_> = server.sent().into_iter().filter(|n| !allowed(n)).collect();
    assert!(outside.is_empty(), "outside the list: {outside:#?}");
}

/// Waits for a stanza of this tag and kind.
pub(crate) async fn sends(server: &FakeServer, tag: &str, kind: &str) {
    server
        .wait_for(&format!("a {tag} of kind {kind}"), |node| {
            let key = key(node);
            key.0 == tag && key.1 == kind
        })
        .await;
}

#[test]
fn the_allowlist_tells_a_read_receipt_a_presence_and_a_user_message_apart() {
    let stranger = Jid::new("15550000002", Server::Pn);
    let own = Jid::new(OWN_NUMBER, Server::Pn);
    let receipt = |kind: &str, to: &Jid| {
        NodeBuilder::new("receipt")
            .attr("type", kind)
            .attr("to", to.clone())
            .build()
    };
    let message = |category: Option<&str>, to: &Jid| {
        let node = NodeBuilder::new("message")
            .attr("type", "text")
            .attr("to", to.clone());
        match category {
            Some(category) => node.attr("category", category).build(),
            None => node.build(),
        }
    };
    assert!(allowed(&receipt("inactive", &stranger)));
    assert!(allowed(&message(Some("peer"), &own)));
    for node in [
        receipt("read", &stranger),
        receipt("read-self", &own),
        receipt("played", &stranger),
        receipt("peer_msg", &stranger),
        receipt("hist_sync", &stranger),
        NodeBuilder::new("receipt")
            .attr("to", stranger.clone())
            .build(),
        NodeBuilder::new("presence")
            .attr("type", "available")
            .build(),
        NodeBuilder::new("chatstate")
            .attr("to", stranger.clone())
            .children([NodeBuilder::new("composing").build()])
            .build(),
        message(None, &stranger),
        message(None, &own),
        message(Some("peer"), &stranger),
    ] {
        assert!(!allowed(&node), "{node:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn outbound_stanzas_stay_inside_the_allowlist() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    a_full_session(data.path(), &server).await;
    for (tag, kind) in [
        ("ib", "offline_batch"),
        ("iq", "set urn:xmpp:whatsapp:dirty"),
        ("receipt", "hist_sync"),
        ("iq", "set passive"),
        ("iq", "result"),
        ("receipt", "peer_msg"),
        ("receipt", "sender"),
        ("receipt", "retry"),
        ("receipt", "offer"),
        ("message", "text"),
        ("ack", "message"),
        ("ack", "call"),
        ("ack", "receipt"),
        ("ack", "notification"),
    ] {
        sends(&server, tag, kind).await;
    }
    // What follows the last of them has time to leave.
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.stopped().await;
    assert_inside_the_list(&server);
}

/// A `<call>` stanza `from` sends, the `n`th, doing `action`.
fn calling(from: &Jid, n: u32, action: Node) -> Node {
    NodeBuilder::new("call")
        .attr("from", from.clone())
        .attr("id", format!("CALL-{n}"))
        .attr("t", "1800000000")
        .children([action])
        .build()
}

/// The action `tag` on the call `id` that `creator` started.
fn act(tag: &'static str, id: &str, creator: &Jid) -> NodeBuilder {
    NodeBuilder::new(tag)
        .attr("call-id", id.to_owned())
        .attr("call-creator", creator.clone())
}

/// `node` as the server replays it from what waited while the device was away.
fn replayed(mut node: Node) -> Node {
    node.attrs.insert("offline", "1");
    node
}

/// Waits for the words of the line `id` to be `words`.
async fn says(data: &Path, id: &str, words: &str) {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    let text = || {
        conn.query_row("SELECT text FROM wa_lines WHERE msg_id = ?1", [id], |r| {
            r.get::<_, String>(0)
        })
    };
    tokio::time::timeout(DEADLINE, async {
        while text().ok().as_deref() != Some(words) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the line {id} says {:?}, not {words:?}", text()));
}

/// A connected client keeps an offer as a line and its hang-up's length on it. An offer replayed
/// from the offline queue makes none.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_on_the_wire_becomes_a_line() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let stranger = Jid::new("15550000002", Server::Pn);

    let away = act("offer", "AWAY", &stranger).build();
    server.deliver(replayed(calling(&stranger, 1, away)));
    let video = NodeBuilder::new("video").build();
    let offer = act("offer", "LIVE", &stranger).children([video]).build();
    server.deliver(calling(&stranger, 2, offer));
    // A hang-up that overtakes its offer inside the port takes the offer's event with it.
    named(data.path(), "LIVE").await;
    let hung_up = act("terminate", "LIVE", &stranger).attr("duration", "61");
    server.deliver(calling(&stranger, 3, hung_up.build()));
    says(data.path(), "LIVE", "1:01").await;

    client.stopped().await;
    let conn = Connection::open(data.path().join(files::STORE)).unwrap();
    let mut st = conn
        .prepare("SELECT msg_id || '|' || kind FROM wa_lines")
        .unwrap();
    let rows = st.query_map([], |r| r.get(0)).unwrap();
    let lines: Vec<String> = rows.map(Result::unwrap).collect();
    assert_eq!(lines, ["LIVE|call: video"]);
}

/// The port writes the number a live offer from a linked id says into brain's own store before it
/// tells of the call, so the line is in the same chat as one from the number.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_from_a_linked_id_is_in_the_chat_of_the_number_it_says() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let number = Jid::new("15550000002", Server::Pn);
    let linked_id = Jid::new("999000333", Server::Lid);

    let offer = act("offer", "LINKED", &linked_id).attr("caller_pn", number.clone());
    server.deliver(calling(&linked_id, 1, offer.build()));
    named(data.path(), "LINKED").await;
    server.deliver(calling(&number, 2, act("offer", "NUMBER", &number).build()));
    named(data.path(), "NUMBER").await;

    client.stopped().await;
    let conn = Connection::open(data.path().join(files::STORE)).unwrap();
    let counted: (i64, i64, i64) = conn
        .query_row(
            "SELECT count(*), count(DISTINCT chat), count(DISTINCT sender) FROM wa_lines",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(counted, (2, 1, 1));
}

/// All a call says, from one person and in a group, is acknowledged, an offer is receipted, and
/// nothing accepts, rejects or carries one.
#[tokio::test(flavor = "multi_thread")]
async fn calls_never_send_accept_or_media_stanzas() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let stranger = Jid::new("15550000002", Server::Pn);
    let group = Jid::new("120363000000000001", Server::Group);
    let one = |tag| act(tag, "ONE", &stranger).build();

    server.deliver(calling(&stranger, 0, one("offer")));
    named(data.path(), "ONE").await;
    let in_group = act("offer", "GROUP", &stranger).attr("group-jid", group);
    server.deliver(calling(&stranger, 1, in_group.build()));
    named(data.path(), "GROUP").await;
    let away = act("offer", "AWAY", &stranger).build();
    server.deliver(replayed(calling(&stranger, 2, away)));
    let notice = act("offer_notice", "NOTICE", &stranger).attr("type", "group");
    let later = [
        notice.build(),
        one("preaccept"),
        one("transport"),
        one("relaylatency"),
        one("accept"),
        one("reject"),
        one("terminate"),
    ];
    for (n, said) in (3..).zip(later) {
        server.deliver(calling(&stranger, n, said));
    }
    for n in 0..10 {
        let id = format!("CALL-{n}");
        server
            .wait_for(&format!("its answer to {id}"), |node| {
                let node = node.as_node_ref();
                let about = node.attrs().optional_string("id");
                node.tag == "ack" && about.is_some_and(|about| about == id)
            })
            .await;
    }
    sends(&server, "receipt", "offer").await;
    // What follows the last of them has time to leave.
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.stopped().await;

    assert_inside_the_list(&server);
    let sent = server.sent();
    let calls: Vec<_> = sent.iter().filter(|node| node.tag == "call").collect();
    assert!(calls.is_empty(), "{calls:#?}");
}

/// The phone gave `contact` a privacy token, and the history says when. The port
/// would give them a fresh one on seeing their new identity, which is brain
/// writing to another person. What they gave the account is kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_contacts_new_identity_is_given_no_privacy_token() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let stranger = Jid::new("15550000002", Server::Pn);
    server.deliver(
        NodeBuilder::new("ib")
            .children([NodeBuilder::new("offline").attr("count", "0").build()])
            .build(),
    );
    server.deliver(first_message(&device, &stranger, "M1", "see you at ten").await);
    named(data.path(), "M1").await;
    server.deliver(history(&device, &stranger).await);
    // The server says so.
    reinstalls(data.path(), &server, &stranger).await;
    // And a message shows it by itself: each one here is from keys not seen yet.
    for id in ["M2", "M3"] {
        server.deliver(first_message(&device, &stranger, id, "new phone").await);
        named(data.path(), id).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.stopped().await;
    let issued: Vec<_> = server
        .sent()
        .into_iter()
        .filter(|n| key(n).1 == "set privacy")
        .collect();
    assert!(issued.is_empty(), "a token was issued: {issued:#?}");
    let held = sessions(data.path())
        .get_tc_token(&stranger.user)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.token, b"theirs");
    assert_eq!(held.sender_timestamp, None);
}

/// The phone sends the history it chooses, brain asks it for nothing, and the
/// account has one connection.
#[tokio::test(flavor = "multi_thread")]
async fn no_history_request_and_one_connection() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let first = client.up(0).await;
    first.deliver(
        NodeBuilder::new("ib")
            .children([NodeBuilder::new("offline").attr("count", "0").build()])
            .build(),
    );
    let stranger = Jid::new("15550000002", Server::Pn);
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    first.deliver(first_message(&device, &stranger, "M1", "see you at ten").await);
    sends(&first, "receipt", "inactive").await;
    first.drop_link();
    client.waits_out(0.5, 1.0).await;
    let second = client.up(1).await;
    client.stopped().await;
    assert_eq!(client.network.open_beside(), [0, 0]);
    // A request for history is a message, and with nothing to repair none leaves.
    for node in first.sent().iter().chain(&second.sent()) {
        assert_ne!(node.tag, "message", "{node:?}");
    }
}

/// A web client's registration, which asks for no history of its own.
#[tokio::test(flavor = "multi_thread")]
async fn device_props_blend_in() {
    let data = account(Some("linking"));
    let mut client = start(data.path(), Network::meeting([Meet::Silent]));
    let server = client.network.server(0).await;
    server.open().await;
    let registration = login(&server).device_pairing_data;
    let props =
        wa::DeviceProps::decode_from_slice(registration.device_props.as_deref().unwrap()).unwrap();
    assert_eq!(props.os.as_deref(), Some("Chrome (Linux)"));
    assert_eq!(
        props.platform_type,
        Some(wa::device_props::PlatformType::DESKTOP)
    );
    assert_eq!(props.require_full_sync, Some(false));
    let history = &props.history_sync_config;
    assert!(
        history.is_set(),
        "a web client says what history it can read"
    );
    assert_eq!(history.full_sync_days_limit, None);
    assert_eq!(history.full_sync_size_mb_limit, None);
    assert_eq!(history.recent_sync_days_limit, None);
    assert_eq!(history.storage_quota_mb, None);
    assert_eq!(history.on_demand_ready, None);
    client.stopped().await;
}

/// Stores a signed prekey last rotated `days` ago.
async fn rotated_days_ago(data: &Path, days: i64) {
    let manager = PersistenceManager::new(sessions(data)).await.unwrap();
    let at = now_secs() - days * 24 * 60 * 60;
    manager
        .process_command(DeviceCommand::SetSignedPreKeyRotationBaseline(at * 1000))
        .await;
    manager.flush().await.unwrap();
}

fn rotates(node: &Node) -> bool {
    node.as_node_ref().get_optional_child("rotate").is_some()
}

#[tokio::test(flavor = "multi_thread")]
async fn signed_prekey_rotates_when_due() {
    for (days, due) in [(28, true), (1, false)] {
        let data = linked().await;
        rotated_days_ago(data.path(), days).await;
        let before = sessions(data.path()).load().await.unwrap().unwrap();
        let mut client = start(data.path(), Network::default());
        let server = client.up(0).await;
        sends(&server, "iq", "set passive").await;
        if due {
            server.wait_for("a new signed prekey", rotates).await;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        client.stopped().await;
        assert_eq!(server.sent().iter().any(rotates), due, "{days} days");
        let after = sessions(data.path()).load().await.unwrap().unwrap();
        assert_eq!(
            after.signed_pre_key_id != before.signed_pre_key_id,
            due,
            "{days} days"
        );
    }
}

// Linked ids.

fn linked_id(user: &str) -> Jid {
    Jid::new(user, Server::Lid)
}

/// The numbers each pending linked id was looked up.
async fn pending(data: &Path) -> Vec<(String, u32)> {
    let waits = sessions(data).pending_lids().await.unwrap();
    let mut waits: Vec<(String, u32)> = waits
        .into_iter()
        .map(|(_, lid, tries)| (lid, tries))
        .collect();
    waits.sort();
    waits
}

/// The linked id of `waits_for_a_number`, which nobody knows.
const UNKNOWN: &str = "200000000000009";

/// Leaves `UNKNOWN` waiting for its number, as a message from it does.
async fn waits_for_a_number(data: &Path) {
    let from = format!("{UNKNOWN}@lid");
    let message = info(&from, &from, "WAITS", "");
    keep(&sessions(data), message, words("waiting")).await;
}

/// Waits until the one pending id was looked up `times`.
async fn looked_up(data: &Path, times: u32) {
    tokio::time::timeout(DEADLINE, async {
        while pending(data).await.first().map(|p| p.1) != Some(times) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never looked up {times} times"));
}

/// Passes `seconds` and makes sure the next look comes exactly then.
async fn looks_again_after(client: &Running, data: &Path, seconds: u64, times: u32) {
    client
        .clock
        .advance(Duration::from_millis(seconds * 1000 - 100));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(pending(data).await[0].1, times - 1, "it looked too soon");
    client.clock.advance(Duration::from_millis(100));
    looked_up(data, times).await;
}

/// Who the line of the message `id` says wrote it, once there is one.
async fn named(data: &Path, id: &str) -> String {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    tokio::time::timeout(DEADLINE, async {
        loop {
            let name = conn.query_row(
                "SELECT sender_name FROM wa_lines WHERE msg_id = ?1",
                [id],
                |r| r.get(0),
            );
            if let Ok(name) = name {
                return name;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no line of {id}"))
}

/// What the client sent about the message `id`: an acknowledgement or a receipt.
fn answers(server: &FakeServer, id: &str) -> Vec<Node> {
    let about = |node: &Node| {
        node.as_node_ref()
            .attrs()
            .optional_string("id")
            .is_some_and(|said| said == id)
    };
    server.sent().into_iter().filter(about).collect()
}

async fn answered(server: &FakeServer, id: &str) {
    tokio::time::timeout(DEADLINE, async {
        while answers(server, id).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{id} was never answered"));
}

/// A sender is their number where the message carries it or the port knows it,
/// and else the linked id, kept to be looked up again.
#[tokio::test(flavor = "multi_thread")]
async fn lid_resolution_falls_back_in_three_steps_and_never_shows_blank() {
    let data = linked().await;
    sessions(data.path())
        .put_lid_mapping(&LidPnMappingEntry {
            lid: "200000000000002".into(),
            phone_number: "15550000012".into(),
            created_at: 1_800_000_000,
            updated_at: 1_800_000_000,
            learning_source: "usync".into(),
        })
        .await
        .unwrap();
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let say = async |from: &Jid, id: &str| first_message(&device, from, id, "hello").await;

    // By its number: nothing to look up.
    server.deliver(say(&Jid::new("15550000010", Server::Pn), "A").await);
    assert_eq!(named(data.path(), "A").await, "+15550000010");
    // The message carries the number.
    let mut carried = say(&linked_id("200000000000001"), "B").await;
    carried
        .attrs
        .insert("sender_pn", Jid::new("15550000011", Server::Pn));
    server.deliver(carried);
    assert_eq!(named(data.path(), "B").await, "+15550000011");
    // The port knows it.
    server.deliver(say(&linked_id("200000000000002"), "C").await);
    assert_eq!(named(data.path(), "C").await, "+15550000012");
    assert_eq!(pending(data.path()).await, []);
    // What a message carries comes before what the port knew: it keeps its old
    // number for an id it has already seen.
    let mut moved = say(&linked_id("200000000000002"), "C2").await;
    moved
        .attrs
        .insert("sender_pn", Jid::new("15550000014", Server::Pn));
    server.deliver(moved);
    assert_eq!(named(data.path(), "C2").await, "+15550000014");
    // Nobody knows it yet: the id stands in, and is looked up again.
    server.deliver(say(&linked_id("200000000000003"), "D").await);
    assert_eq!(named(data.path(), "D").await, "200000000000003");
    assert_eq!(pending(data.path()).await, [("200000000000003".into(), 0)]);
    // Each look waits a second longer than the one before.
    client.clock.advance(Duration::from_secs(1));
    looked_up(data.path(), 1).await;
    looks_again_after(&client, data.path(), 1, 2).await;
    looks_again_after(&client, data.path(), 2, 3).await;
    looks_again_after(&client, data.path(), 3, 4).await;
    // And never longer than half a minute.
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute("UPDATE wa_pending_lids SET tries = 100", [])
        .unwrap();
    client.clock.advance(Duration::from_secs(4));
    looked_up(data.path(), 101).await;
    looks_again_after(&client, data.path(), 30, 102).await;
    // An id looked up less sets the pace for all.
    waits_for_a_number(data.path()).await;
    client.clock.advance(Duration::from_secs(30));
    looked_up(data.path(), 103).await;
    looks_again_after(&client, data.path(), 1, 104).await;
    looks_again_after(&client, data.path(), 2, 105).await;
    // The one that waited from the start has been looked up far more.
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute("DELETE FROM wa_pending_lids WHERE tries < 100", [])
        .unwrap();

    // A later message tells the port the number, and the id is renamed.
    let mut told = say(&linked_id("200000000000003"), "E").await;
    told.attrs
        .insert("sender_pn", Jid::new("15550000013", Server::Pn));
    server.deliver(told);
    assert_eq!(named(data.path(), "E").await, "+15550000013");
    assert_eq!(named(data.path(), "D").await, "+15550000013");
    // And the next look stops it waiting.
    client.clock.advance(Duration::from_secs(30));
    tokio::time::timeout(DEADLINE, async {
        while !pending(data.path()).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the id still waits for its number");
    client.stopped().await;
}

/// A newsletter and a held chat are no lines, and no held id is kept to be looked up. The
/// person's own words are theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_chat_and_a_newsletter_leave_no_line_and_no_id_to_look_up() {
    let data = linked().await;
    let held_chat = linked_id("200000000000004");
    let held_sender = linked_id("200000000000005");
    let held_group = Jid::new("120363000000000003", Server::Group);
    for held in [&held_chat, &held_sender, &held_group] {
        let names = Keys::default().get(Item::Names).unwrap();
        Connection::open(data.path().join(files::STORE))
            .unwrap()
            .execute(
                "INSERT INTO wa_holds(jid_hash, held_by) VALUES (?1, 'person')",
                [chat_hash(&names, held)],
            )
            .unwrap();
    }
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let own = first_message(&device, &Jid::new(OWN_NUMBER, Server::Pn), "OWN", "mine").await;
    server.deliver(own);
    // A newsletter is no chat.
    let mut post = wa::Message::default();
    post.conversation = Some("news".to_owned());
    server.deliver(
        NodeBuilder::new("message")
            .attr("from", Jid::new("120363000000000002", Server::Newsletter))
            .attr("id", "NEWS")
            .attr("server_id", "1")
            .attr("t", "1800000000")
            .attr("type", "text")
            .children([NodeBuilder::new("plaintext")
                .bytes(post.encode_to_vec())
                .build()])
            .build(),
    );
    server.deliver(first_message(&device, &held_chat, "F", "hello").await);
    // In a group, the chat is not held and the sender is: the person's hold is of the chat.
    let mut grouped = first_message(&device, &held_sender, "G", "hello").await;
    grouped
        .attrs
        .insert("from", Jid::new("120363000000000001", Server::Group));
    grouped.attrs.insert("participant", held_sender.clone());
    server.deliver(grouped);
    // The group is held and the sender is not.
    let other = linked_id("200000000000006");
    let mut in_held = first_message(&device, &other, "H", "hello").await;
    in_held.attrs.insert("from", held_group.clone());
    in_held.attrs.insert("participant", other.clone());
    server.deliver(in_held);
    for id in ["OWN", "F", "G", "H"] {
        answered(&server, id).await;
    }
    assert_eq!(named(data.path(), "OWN").await, "Me");
    let kept: Vec<String> = Connection::open(data.path().join(files::STORE))
        .unwrap()
        .prepare("SELECT msg_id FROM wa_lines ORDER BY msg_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(kept, ["G", "OWN"]);
    assert_eq!(pending(data.path()).await, []);
    client.stopped().await;
}

/// With nothing to look up, a connection that is up takes no write lock, which
/// the daemon would have to wait for.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_connection_takes_no_write_lock() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    sends(&server, "iq", "set passive").await;
    // What the login stores has been stored.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let other = Connection::open(data.path().join(files::STORE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    for _ in 0..3 {
        client.clock.advance(Duration::from_secs(1));
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    server.drop_link();
    tokio::time::timeout(Duration::from_secs(5), client.waiting())
        .await
        .expect("the client waits for the write lock");
    other.execute_batch("ROLLBACK").unwrap();
    client.stopped().await;
}

/// A store that refuses what the client keeps while it is up.
fn refusing(data: &Path, write: &str) {
    Connection::open(data.join(files::STORE))
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER \"{write}\" BEFORE {write}
             BEGIN SELECT RAISE(ABORT, 'refused: {write}'); END"
        ))
        .unwrap();
}

/// A message brain cannot store is not acknowledged, so the server sends it again. What the
/// server then says to end a connection for good still ends it.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_cannot_be_stored_is_not_acknowledged() {
    let data = linked().await;
    refusing(data.path(), "INSERT ON wa_lines");
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let from = Jid::new("15550000010", Server::Pn);
    server.deliver(first_message(&device, &from, "D", "hello").await);
    let why = client.failure().await;
    assert!(why.ends_with("refused: INSERT ON wa_lines"), "{why}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        answers(&server, "D").len(),
        0,
        "{:?}",
        answers(&server, "D")
    );
    server.deliver(conflict("replaced"));
    assert_eq!(
        client.ended().await.unwrap(),
        Ended::Attention(Why::Replaced)
    );
    assert!(server.closed());
    assert_eq!(stored(data.path()).state, WaState::Attention);
}

/// A delete for everyone that cannot be stored is not acknowledged: the words it takes would
/// stay otherwise, and the server would never send it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_for_everyone_that_cannot_be_stored_is_not_acknowledged() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let from = Jid::new("15550000010", Server::Pn);
    server.deliver(first_message(&device, &from, "D", "hello").await);
    answered(&server, "D").await;
    refusing(data.path(), "UPDATE ON wa_lines");
    let mut key = wa::MessageKey::default();
    key.id = Some("D".into());
    key.from_me = Some(true);
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(wa::message::protocol_message::Type::REVOKE);
    protocol.key = Some(key).into();
    let mut revoke = wa::Message::default();
    revoke.protocol_message = Some(protocol).into();
    let mut stanza = first_encrypted(&device, &from, "R", &revoke).await;
    stanza.attrs.insert("edit", "7".to_string());

    server.deliver(stanza);

    let why = client.failure().await;
    assert!(why.ends_with("refused: UPDATE ON wa_lines"), "{why}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        answers(&server, "R").len(),
        0,
        "{:?}",
        answers(&server, "R")
    );
    client.stopped().await;
}

/// Half an hour each side of a UTC midnight: wherever this computer is, but at UTC itself, one of
/// them falls on another day there.
const NEAR_MIDNIGHT: [i64; 2] = [1_796_427_000, 1_796_430_600];

/// The day of `at` in this computer's time zone.
fn day_here(at: i64) -> String {
    let at = Timestamp::from_second(at).unwrap();
    at.to_zoned(TimeZone::system()).date().to_string()
}

/// A message's line is on the day it was where this computer is.
#[tokio::test(flavor = "multi_thread")]
async fn a_lines_day_is_the_day_where_this_computer_is() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let from = Jid::new("15550000010", Server::Pn);
    for (n, at) in NEAR_MIDNIGHT.into_iter().enumerate() {
        let mut said = first_message(&device, &from, &format!("SAID{n}"), "hello").await;
        said.attrs.insert("t", at.to_string());
        server.deliver(said);
        let mut lost = unreadable(&from, &format!("LOST{n}")).await;
        lost.attrs.insert("t", at.to_string());
        server.deliver(lost);
        server.deliver(history_of(&device, &from, &format!("PAST{n}"), at).await);
        for id in ["SAID", "LOST", "PAST"] {
            let id = format!("{id}{n}");
            named(data.path(), &id).await;
            let day: String = Connection::open(data.path().join(files::STORE))
                .unwrap()
                .query_row("SELECT day FROM wa_lines WHERE msg_id = ?1", [&id], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(day, day_here(at), "{id}");
        }
    }
    client.stopped().await;
}

/// A message is a line by the time the server is told it arrived.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_a_line_when_it_is_acknowledged() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let from = Jid::new("15550000010", Server::Pn);
    server.deliver(first_message(&device, &from, "D", "hello").await);
    answered(&server, "D").await;
    let line: (String, String) = Connection::open(data.path().join(files::STORE))
        .unwrap()
        .query_row("SELECT msg_id, text FROM wa_lines", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(line, ("D".into(), "hello".into()));
    client.stopped().await;
}

/// A chunk of history with the message `id` of `at` in it, as the phone sends it.
async fn history_of(device: &Device, contact: &Jid, id: &str, at: i64) -> Node {
    let mut key = wa::MessageKey::default();
    key.remote_jid = Some(contact.to_string());
    key.from_me = Some(false);
    key.id = Some(id.into());
    let mut said = wa::Message::default();
    said.conversation = Some("from before".into());
    let mut info = wa::WebMessageInfo::default();
    info.key = Some(key).into();
    info.message = Some(said).into();
    info.message_timestamp = Some(at as u64);
    let mut message = wa::HistorySyncMsg::default();
    message.message = Some(info).into();
    let mut chat = wa::Conversation::default();
    chat.id = contact.to_string();
    chat.messages = vec![message];
    let mut sync = wa::HistorySync::default();
    sync.sync_type = wa::history_sync::HistorySyncType::RECENT;
    sync.conversations = vec![chat];
    carrying(device, &format!("HISTORY-{id}"), &sync).await
}

/// The phone is told a chunk arrived only once its messages are lines.
#[tokio::test(flavor = "multi_thread")]
async fn a_history_chunks_receipt_follows_its_lines() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let contact = Jid::new("15550000010", Server::Pn);
    server.deliver(history_of(&device, &contact, "PAST", now_secs()).await);
    sends(&server, "receipt", "hist_sync").await;
    assert_eq!(named(data.path(), "PAST").await, "+15550000010");
    client.stopped().await;
}

/// A chunk too large to come inline is a blob on the media hosts, and the port asks the server
/// which those are before it fetches it.
#[tokio::test(flavor = "multi_thread")]
async fn a_history_chunk_that_is_not_inline_asks_only_which_hosts_have_media() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let mut notice = wa::message::HistorySyncNotification::default();
    notice.sync_type = Some(wa::message::HistorySyncType::RECENT);
    notice.direct_path = Some("/v/synthetic-history".into());
    notice.media_key = Some(vec![3; 32]);
    notice.file_sha256 = Some(vec![1; 32]);
    notice.file_enc_sha256 = Some(vec![2; 32]);
    notice.file_length = Some(64);
    server.deliver(notifying(&device, "HISTORY", notice).await);
    sends(&server, "iq", "set w:m").await;
    // What follows the answer has time to leave.
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.stopped().await;
    assert_inside_the_list(&server);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_history_chunk_that_cannot_be_stored_gets_no_receipt() {
    let data = linked().await;
    refusing(data.path(), "INSERT ON wa_lines");
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let device = sessions(data.path()).load().await.unwrap().unwrap();
    let contact = Jid::new("15550000010", Server::Pn);
    server.deliver(history_of(&device, &contact, "PAST", now_secs()).await);
    let why = client.failure().await;
    assert!(why.ends_with("refused: INSERT ON wa_lines"), "{why}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!server.sent().iter().any(|n| key(n).1 == "hist_sync"));
    client.stopped().await;
}

/// A first message encrypted to keys this device does not have, which it cannot read.
async fn unreadable(from: &Jid, id: &str) -> Node {
    let other = tempfile::tempdir().unwrap();
    let path = other.path().join(files::STORE);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    let device = linked_device_on(sessions(other.path()), OWN_NUMBER).await;
    device.flush().await.unwrap();
    let device = sessions(other.path()).load().await.unwrap().unwrap();
    first_message(&device, from, id, "hello").await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_does_not_decrypt_is_a_line() {
    let data = linked().await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    let from = Jid::new("15550000010", Server::Pn);
    server.deliver(unreadable(&from, "LOST").await);
    named(data.path(), "LOST").await;
    let kind: String = Connection::open(data.path().join(files::STORE))
        .unwrap()
        .query_row("SELECT kind FROM wa_lines", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kind, "unreadable");
    client.stopped().await;
}

impl Running {
    /// What the client says it failed at next.
    async fn failure(&mut self) -> String {
        let why = self
            .event("said what failed", |e| match e {
                Event::Failed(why) => Some(why),
                _ => None,
            })
            .await;
        // The store's own words follow the trigger's.
        why.split(": Error code").next().unwrap().to_owned()
    }
}

/// Whatever the store refuses while a connection is up is said, and the
/// connection stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_fails_while_up_is_said_and_ends_nothing() {
    let data = linked().await;
    waits_for_a_number(data.path()).await;
    // The ban cleared at login, the look written down, and the count reset.
    let writes = [
        "UPDATE OF ban_code ON wa_account",
        "UPDATE ON wa_pending_lids",
        // Counting an attempt before the dial still works.
        "UPDATE ON wa_backoff WHEN new.attempt = 0",
    ];
    for write in writes {
        refusing(data.path(), write);
    }
    // The count is there to be reset.
    Store::open(data.path()).unwrap().wa_set_backoff(0).unwrap();
    let mut client = start(data.path(), Network::default());
    for write in &writes[..2] {
        assert_eq!(client.failure().await, format!("refused: {write}"));
    }
    // A look that failed is not tried again for half a minute.
    client.clock.advance(Duration::from_secs(29));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !std::iter::from_fn(|| client.events.try_recv().ok())
            .any(|e| matches!(e, Event::Failed(_)))
    );
    client.clock.advance(Duration::from_secs(1));
    assert_eq!(client.failure().await, format!("refused: {}", writes[1]));
    client.clock.advance(Duration::from_secs(30));
    // The count and the look are both due again.
    let said = [client.failure().await, client.failure().await];
    assert!(
        said.contains(&format!("refused: {}", writes[2])),
        "{said:?}"
    );
    assert_eq!(client.stopped().await, Ended::Stopped);
    assert_eq!(client.network.count(), 1);
}

/// A write that waits for another writer holds up neither the reading of the
/// port nor a stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_waits_holds_up_neither_the_port_nor_a_stop() {
    let data = linked().await;
    waits_for_a_number(data.path()).await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    looked_up(data.path(), 1).await;
    // What the login stores has been stored.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let other = Connection::open(data.path().join(files::STORE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    // The next look is due, and has to be written down.
    client.clock.advance(Duration::from_secs(5));
    tokio::time::sleep(Duration::from_millis(500)).await;
    server.deliver(
        NodeBuilder::new("iq")
            .attr("from", Jid::new("", Server::Pn))
            .attr("id", "PING2")
            .attr("type", "get")
            .attr("xmlns", "urn:xmpp:ping")
            .children([NodeBuilder::new("ping").build()])
            .build(),
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        server.wait_for("an answer to the ping", |node| {
            node.as_node_ref()
                .attrs()
                .optional_string("id")
                .is_some_and(|id| id == "PING2")
        }),
    )
    .await
    .expect("the port was not read while a write waited");
    client.stop.stop();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !server.closed() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stop was not seen while a write waited");
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(client.ended().await.unwrap(), Ended::Stopped);
}

/// What only an event says is kept though the connection ends before it is read.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_queued_when_the_connection_ends_is_still_kept() {
    let data = linked().await;
    waits_for_a_number(data.path()).await;
    let mut client = start(data.path(), Network::default());
    let server = client.up(0).await;
    looked_up(data.path(), 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let message = unreadable(&Jid::new("15550000010", Server::Pn), "LAST").await;
    // The client is kept busy writing a look down while the message arrives.
    let other = Connection::open(data.path().join(files::STORE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    client.clock.advance(Duration::from_secs(5));
    tokio::time::sleep(Duration::from_millis(500)).await;
    server.deliver(message);
    tokio::time::sleep(Duration::from_millis(500)).await;
    server.deliver(conflict("replaced"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    other.execute_batch("ROLLBACK").unwrap();
    named(data.path(), "LAST").await;
    assert_eq!(
        client.ended().await.unwrap(),
        Ended::Attention(Why::Replaced)
    );
}
