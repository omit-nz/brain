//! The link as the daemon serves it, against the fake WhatsApp, with a fake
//! Keychain and fake windows. A request is left in the store as a door leaves
//! it; every yes is a window's.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brain_index::files;
use brain_index::store::Store;
use brain_index::whatsapp::{HeldBy, WaRequest, WaState};
use brain_platform::clock::Clock;
use brain_platform::dialog::{Ask, Window, Windows};
use brain_platform::keychain::{Item, KeyError, Keychain};
use brain_whatsapp::{Deps, Event, SessionStore, Stop, chat_hash, serve};
use rusqlite::Connection;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::HttpClient;
use whatsapp_rust::wacore::store::traits::{LidPnMappingEntry, ProtocolStore};
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Jid, Server};

use crate::client::{
    Hands, account, assert_inside_the_list, codes, conflict, failure, pair_success, rows, sessions,
    stored, stream_error, tried,
};
use crate::fake_server::{
    DEADLINE, FakeServer, Meet, Network, NoHttp, OWN_NUMBER, linked_device_on,
};
use crate::hold::PN;
use crate::lines::{info, keep};
use crate::voice::{Cdn, FakeMeet, sent, tone};

const SESSION_KEY: [u8; 32] = [0x11; 32];
const NAMES_KEY: [u8; 32] = [0x22; 32];

/// A Keychain that keeps what it is given, or refuses, and says what it did.
#[derive(Clone, Default)]
struct Chain(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    items: Vec<(Item, Vec<u8>)>,
    refuses: Option<KeyError>,
    panics: bool,
    refused: usize,
    done: Vec<(&'static str, Item)>,
}

impl Chain {
    /// With both keys, as a link leaves it.
    fn keyed() -> Self {
        let chain = Chain::default();
        chain.0.lock().unwrap().items = vec![
            (Item::Session, SESSION_KEY.to_vec()),
            (Item::Names, NAMES_KEY.to_vec()),
        ];
        chain
    }

    fn refuse(&self, why: Option<KeyError>) {
        self.0.lock().unwrap().refuses = why;
    }

    fn panic(&self, panics: bool) {
        self.0.lock().unwrap().panics = panics;
    }

    /// How often it refused.
    fn refused(&self) -> usize {
        self.0.lock().unwrap().refused
    }

    /// The refusal, counted.
    fn refusal(&self) -> Result<(), KeyError> {
        let mut held = self.0.lock().unwrap();
        match held.refuses.clone() {
            Some(why) => {
                held.refused += 1;
                Err(why)
            }
            None => Ok(()),
        }
    }

    fn item(&self, item: Item) -> Option<Vec<u8>> {
        let held = self.0.lock().unwrap();
        held.items
            .iter()
            .find(|(i, _)| *i == item)
            .map(|(_, v)| v.clone())
    }

    /// What was written or deleted.
    fn changed(&self) -> Vec<(&'static str, Item)> {
        self.0.lock().unwrap().done.clone()
    }

    fn session(&self, data: &Path) -> Arc<SessionStore> {
        let key = |item| self.get(item).unwrap();
        let store = Store::open(data).unwrap();
        Arc::new(SessionStore::new(store, key(Item::Session), key(Item::Names)).unwrap())
    }
}

impl Keychain for Chain {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        // Read apart, so the panic poisons nothing.
        let panics = self.0.lock().unwrap().panics;
        assert!(!panics, "a Keychain that breaks, for the test");
        self.refusal()?;
        self.item(item).ok_or(KeyError::Missing)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.refusal()?;
        let mut held = self.0.lock().unwrap();
        held.items.retain(|(i, _)| *i != item);
        held.items.push((item, bytes.to_vec()));
        held.done.push(("write", item));
        Ok(())
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.refusal()?;
        let mut held = self.0.lock().unwrap();
        held.items.retain(|(i, _)| *i != item);
        held.done.push(("delete", item));
        Ok(())
    }
}

/// A window that was opened.
#[derive(Clone)]
struct Shown {
    kind: &'static str,
    title: String,
    text: String,
    yes: String,
    items: Vec<String>,
    copy: String,
    image: PathBuf,
}

#[derive(Default)]
struct Pane {
    shown: Vec<Shown>,
    answers: Vec<Option<io::Result<Option<Vec<usize>>>>>,
    closed: Vec<bool>,
    /// A kind of window that cannot be opened.
    broken: Option<&'static str>,
    /// A window whose next look for an answer waits: it says it is waiting, then waits to go on.
    held: Option<(usize, mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

/// Windows nobody sees: the test reads them and answers.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Pane>>);

struct Open(Screen, usize);

impl Window for Open {
    fn answer(&mut self) -> Option<io::Result<Option<Vec<usize>>>> {
        let held = self.0.0.lock().unwrap().held.take_if(|h| h.0 == self.1);
        if let Some((_, waiting, go)) = held {
            waiting.send(()).unwrap();
            go.recv_timeout(DEADLINE).unwrap();
        }
        self.0.0.lock().unwrap().answers[self.1].take()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().closed[self.1] = true;
    }
}

impl Windows for Screen {
    fn open(&self, ask: &Ask<'_>) -> io::Result<Box<dyn Window>> {
        let mut shown = Shown {
            kind: "",
            title: String::new(),
            text: String::new(),
            yes: String::new(),
            items: Vec::new(),
            copy: String::new(),
            image: PathBuf::new(),
        };
        let (kind, title, text, yes) = match ask {
            Ask::Confirm { title, text, yes } => ("confirm", title, text, *yes),
            Ask::Pick {
                title,
                text,
                yes,
                items,
            } => {
                shown.items = items.to_vec();
                ("pick", title, text, *yes)
            }
            Ask::Offer {
                title,
                text,
                yes,
                copy,
            } => {
                shown.copy = copy.to_string();
                ("offer", title, text, *yes)
            }
            Ask::Image { title, text, image } => {
                shown.image = image.to_path_buf();
                ("image", title, text, "")
            }
        };
        shown.kind = kind;
        shown.title = title.to_string();
        shown.text = text.to_string();
        shown.yes = yes.to_string();
        let mut pane = self.0.lock().unwrap();
        if pane.broken == Some(kind) {
            return Err(io::Error::other("no window here"));
        }
        pane.shown.push(shown);
        pane.answers.push(None);
        pane.closed.push(false);
        let at = pane.shown.len() - 1;
        drop(pane);
        Ok(Box::new(Open(self.clone(), at)))
    }
}

impl Screen {
    fn broken(kind: &'static str) -> Self {
        let screen = Screen::default();
        screen.0.lock().unwrap().broken = Some(kind);
        screen
    }

    fn count(&self) -> usize {
        self.0.lock().unwrap().shown.len()
    }

    /// The window numbered `n`, from 0, once it opens, which must be of `kind`.
    async fn window(&self, n: usize, kind: &str) -> Shown {
        until(&format!("window {n}, a {kind}"), || self.count() > n).await;
        let shown = self.0.lock().unwrap().shown[n].clone();
        assert_eq!(shown.kind, kind, "window {n}: {}", shown.text);
        shown
    }

    fn answer(&self, n: usize, answer: io::Result<Option<Vec<usize>>>) {
        self.0.lock().unwrap().answers[n] = Some(answer);
    }

    /// Keeps the service inside its next look at window `n`, where it hears nothing of the
    /// client, until the sender returned is told.
    fn hold(&self, n: usize) -> mpsc::Sender<()> {
        let (waiting, waits) = mpsc::channel();
        let (go, told) = mpsc::channel();
        self.0.lock().unwrap().held = Some((n, waiting, told));
        waits.recv_timeout(DEADLINE).expect("never looked at");
        go
    }

    fn yes(&self, n: usize) {
        self.answer(n, Ok(Some(Vec::new())));
    }

    fn no(&self, n: usize) {
        self.answer(n, Ok(None));
    }

    async fn closed(&self, n: usize) {
        until(&format!("window {n} closing"), || {
            self.0.lock().unwrap().closed[n]
        })
        .await;
    }
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(DEADLINE, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {what}"));
}

/// Long enough for the service to have looked at the store.
async fn a_look() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

/// A data folder and a notes folder it records as the vault `v`, whose
/// WhatsApp account is in `state`.
struct Home {
    data: tempfile::TempDir,
    vault: tempfile::TempDir,
}

fn home(state: Option<&str>) -> Home {
    let data = account(None);
    let vault = tempfile::tempdir().unwrap();
    let raw = Connection::open(data.path().join(files::STORE)).unwrap();
    raw.execute(
        "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', ?1, 'inbox', 0)",
        [vault.path().to_str().unwrap()],
    )
    .unwrap();
    if let Some(state) = state {
        raw.execute(
            "INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', ?1)",
            [state],
        )
        .unwrap();
    }
    Home { data, vault }
}

/// `home`, with the session of a linked device stored under `Chain::keyed`.
async fn with_session(state: &str) -> Home {
    let h = home(Some(state));
    let device = linked_device_on(sessions(h.data()), OWN_NUMBER).await;
    device.flush().await.unwrap();
    h
}

impl Home {
    fn data(&self) -> &Path {
        self.data.path()
    }

    fn store(&self) -> Store {
        Store::open(self.data()).unwrap()
    }

    fn sql(&self, sql: &str) {
        Connection::open(self.data().join(files::STORE))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        Connection::open(self.data().join(files::STORE))
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn state(&self) -> WaState {
        stored(self.data()).state
    }

    fn request(&self) -> Option<WaRequest> {
        stored(self.data()).request
    }

    fn reviewed(&self) -> bool {
        stored(self.data()).reviewed
    }

    fn said(&self) -> String {
        self.store().wa_said().unwrap().unwrap_or_default()
    }

    /// Lets the store end the request `asked` only once what is said is like `said`, so whoever
    /// sees the request gone reads what came of it, however the two writes interleave.
    fn said_first(&self, asked: &str, said: &str) {
        self.sql(&format!(
            "CREATE TRIGGER said_first BEFORE UPDATE OF request ON wa_account
             WHEN OLD.request = '{asked}' AND NEW.request IS NULL
               AND COALESCE((SELECT value FROM meta WHERE key = 'whatsapp.said'), '') NOT LIKE '{said}'
             BEGIN SELECT RAISE(ABORT, 'the request ended before what came of it was said'); END;"
        ));
    }

    /// Leaves a request, as a door does.
    fn ask(&self, what: WaRequest, clock: &Hands) {
        self.store().wa_request("v", what, clock.now()).unwrap();
    }

    /// A chat of one line.
    fn chat(&self, id: i64, hash: &[u8], name: &str) {
        let raw = Connection::open(self.data().join(files::STORE)).unwrap();
        raw.execute(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES (?1, 'v', ?2, ?3, 0)",
            rusqlite::params![id, hash, name],
        )
        .unwrap();
        raw.execute(
            "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (?1, X'01', 'M', 0, '2026-12-04', 'text', ?2)",
            rusqlite::params![id, format!("what {name} said")],
        )
        .unwrap();
    }

    fn code_file(&self) -> PathBuf {
        self.data().join("whatsapp-code.svg")
    }
}

/// The service running on its own thread, as the daemon runs it.
struct Serving {
    network: Network,
    clock: Hands,
    screen: Screen,
    chain: Chain,
    events: UnboundedReceiver<Event>,
    stop: Stop,
    thread: Option<JoinHandle<anyhow::Result<()>>>,
}

fn start(h: &Home, chain: Chain, network: Network) -> Serving {
    start_on(h, chain, network, Screen::default(), Hands::new())
}

fn start_on(h: &Home, chain: Chain, network: Network, screen: Screen, clock: Hands) -> Serving {
    // No one to hear a voice note.
    let meet = FakeMeet::saying(None);
    meet.installed.store(false, Ordering::SeqCst);
    let heard = (Arc::new(NoHttp) as Arc<dyn HttpClient>, Arc::new(meet));
    start_hearing(h, chain, network, screen, clock, heard)
}

/// `start_on`, with the media hosts and the `brain meet` that voice notes go to.
fn start_hearing(
    h: &Home,
    chain: Chain,
    network: Network,
    screen: Screen,
    clock: Hands,
    (http, meet): (Arc<dyn HttpClient>, Arc<FakeMeet>),
) -> Serving {
    let (sender, events) = unbounded_channel();
    let deps = Deps {
        data: h.data().to_path_buf(),
        keychain: Arc::new(chain.clone()),
        transport: Arc::new(network.clone()),
        http,
        version: Some((2, 3000, 0)),
        certificates: NoiseCertPolicy::DangerSkipCertChainVerify,
        clock: Arc::new(clock.clone()),
        events: sender,
    };
    let stop = Stop::default();
    let asked = stop.clone();
    let windows = Arc::new(screen.clone());
    let vault = h.vault.path().to_path_buf();
    Serving {
        network,
        clock,
        screen,
        chain,
        events,
        stop,
        thread: Some(std::thread::spawn(move || {
            serve(deps, windows, meet, vault, asked)
        })),
    }
}

impl Serving {
    /// Waits for a login, and returns the connection numbered `n` that made it.
    async fn up(&mut self, n: usize) -> FakeServer {
        let server = self.network.server(n).await;
        tokio::time::timeout(DEADLINE, async {
            loop {
                let event = self.events.recv().await.expect("the service ended");
                if matches!(event, Event::Up) {
                    return;
                }
            }
        })
        .await
        .expect("never logged in");
        server
    }

    /// The next thing logged as failed.
    async fn failure(&mut self) -> String {
        tokio::time::timeout(DEADLINE, async {
            loop {
                if let Event::Failed(why) = self.events.recv().await.expect("the service ended") {
                    return why;
                }
            }
        })
        .await
        .expect("nothing failed")
    }

    /// No further connection is made, however far the clock goes.
    async fn stays_at(&self, connections: usize) {
        self.clock.advance(Duration::from_secs(900));
        a_look().await;
        assert_eq!(self.network.count(), connections);
    }

    /// Stops the service. One that does not end fails the test: a bare join would hang it.
    fn end(&mut self) {
        self.stop.stop();
        let thread = self.thread.take().unwrap();
        let asked = Instant::now();
        while !thread.is_finished() {
            assert!(asked.elapsed() < DEADLINE, "the service did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
        thread.join().unwrap().unwrap();
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

/// A scan of the code, then the restart that follows it and the login. Window
/// `question` is the one that asked.
async fn links(h: &Home, serving: &mut Serving, question: usize) {
    let first = serving.network.count();
    serving.screen.window(question, "confirm").await;
    serving.screen.yes(question);
    let server = serving.network.server(first).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(question + 1, "image").await;
    server.deliver(pair_success(serving.chain.session(h.data())).await);
    server
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    server.deliver(stream_error("515"));
    serving.up(first + 1).await;
}

// Looking.

/// The service looks at the store every second, linked or not, so it opens it once. Every
/// opening makes the file private again, which shows one. What a look did is read without one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_services_looks_share_one_connection_to_the_store() {
    use std::os::unix::fs::PermissionsExt;

    let h = home(Some("unlinked"));
    let too_old = "UPDATE wa_account SET request = 'linking', asked_at = '2000-01-01T00:00:00Z'";
    let waits = || h.count("wa_account WHERE request IS NOT NULL") == 1;
    h.sql(too_old);
    let mut serving = start(&h, Chain::default(), Network::meeting([]));
    until("the first look", || !waits()).await;
    let at = h.data().join(files::STORE);
    std::fs::set_permissions(&at, PermissionsExt::from_mode(0o644)).unwrap();

    h.sql(too_old);
    until("another look", || !waits()).await;
    serving.end();

    let mode = std::fs::metadata(&at).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o644, "the store was opened again");
}

/// The connection the service keeps refuses a store a newer brain has migrated under it.
#[tokio::test(flavor = "multi_thread")]
async fn the_services_look_leaves_a_newer_brains_store_alone() {
    let h = home(Some("unlinked"));
    let too_old = "UPDATE wa_account SET request = 'linking', asked_at = '2000-01-01T00:00:00Z'";
    let waits = || h.count("wa_account WHERE request IS NOT NULL") == 1;
    h.sql(too_old);
    let mut serving = start(&h, Chain::default(), Network::meeting([]));
    until("the first look", || !waits()).await;
    h.sql("UPDATE meta SET value = '999' WHERE key = 'schema_version'");
    h.sql(too_old);

    // Whichever the next look does: drops the request, or says why it does not.
    let said = tokio::time::timeout(DEADLINE, async {
        loop {
            if let Ok(Event::Failed(why)) = serving.events.try_recv() {
                return Some(why);
            }
            if !waits() {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("no further look");

    assert!(waits(), "a newer brain's store was written to");
    let said = said.unwrap();
    assert!(said.contains("update brain"), "{said}");
    serving.end();
}

// Linking.

#[tokio::test(flavor = "multi_thread")]
async fn link_asks_one_plain_question_then_shows_the_code() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    let question = serving.screen.window(0, "confirm").await;
    assert_eq!(question.title, "Link your WhatsApp?");
    assert_eq!(question.yes, "Link");
    // Asking is not linking: no key, no connection, no state.
    a_look().await;
    assert_eq!(serving.screen.count(), 1);
    assert_eq!(serving.network.count(), 0);
    assert_eq!(serving.chain.changed(), []);
    assert_eq!(h.state(), WaState::Unlinked);
    assert_eq!(h.request(), Some(WaRequest::Link));

    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    assert_eq!(h.state(), WaState::Linking);
    assert_eq!(h.request(), None);
    assert_eq!(
        serving.chain.changed(),
        [("write", Item::Session), ("write", Item::Names)]
    );
    assert!(!h.code_file().exists());
    // Asked again while it is linking, it asks nothing more.
    h.ask(WaRequest::Link, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(serving.screen.count(), 1);

    server.deliver(codes(&["ref-one"]));
    let code = serving.screen.window(1, "image").await;
    assert!(
        code.text
            .contains("On your phone, open WhatsApp, Settings, Linked devices, Link a device"),
        "{}",
        code.text
    );
    assert_eq!(code.image, h.code_file());
    let first = std::fs::read_to_string(&code.image).unwrap();
    assert!(first.contains("<svg"), "{first}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&code.image).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // The next code is drawn in the same window.
    server.deliver(codes(&["ref-two"]));
    until("the second code", || {
        std::fs::read_to_string(&code.image).unwrap() != first
    })
    .await;
    assert_eq!(serving.screen.count(), 2);

    server.deliver(pair_success(serving.chain.session(h.data())).await);
    serving.screen.closed(1).await;
    until("the code's file going", || !h.code_file().exists()).await;
    server
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    server.deliver(stream_error("515"));
    serving.up(1).await;
    let account = stored(h.data());
    assert_eq!(account.state, WaState::Linked);
    assert_eq!(account.number_tail.as_deref(), Some("0001"));
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_in_the_window_links_nothing() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.no(0);
    until("the request going", || h.request().is_none()).await;
    serving.stays_at(0).await;
    assert_eq!(serving.screen.count(), 1);
    assert_eq!(serving.chain.changed(), []);
    assert_eq!(h.state(), WaState::Unlinked);
    assert_eq!(h.count("wa_session"), 0);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn window_text_names_the_ban_risk_and_what_is_read() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    let said = serving.screen.window(0, "confirm").await.text;
    // The ban risk, which the WhatsApp page of the docs says in the same words.
    let risk = "WhatsApp's terms bar unofficial apps like this one. Your account can be warned, \
                restricted or banned, and brain cannot promise otherwise.";
    assert!(include_str!("../../../../docs/whatsapp.md").contains(risk));
    for words in [
        risk,
        // What is read, and what is not done.
        "your direct and group chats",
        "what you send and what others send you",
        "calls",
        "never sends, replies or marks anything read",
        "people who message you may see it delivered while your phone is off",
        "Disappearing messages are kept",
        "recent history, not everything",
        // Who may read it, and who is not asked.
        "your AI can search them",
        "are not asked",
        // How to keep a chat out.
        "Every chat is read unless you keep it out",
    ] {
        assert!(said.contains(words), "{words:?} is not in:\n{said}");
    }
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_code_window_ends_the_link() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    serving.screen.no(1);
    until("the connection closing", || server.closed()).await;
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert!(h.said().contains("did not finish"), "{}", h.said());
    assert_eq!(serving.chain.item(Item::Session), None);
    assert!(!h.code_file().exists());
    serving.stays_at(1).await;
    serving.end();
}

/// A yes, and the code window up over a server that waits to be scanned.
async fn showing_code(h: &Home) -> (Serving, FakeServer) {
    let serving = start(h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    (serving, server)
}

/// `showing_code`, then a scan the service has not heard of: it is held at the code window
/// until the sender returned is told.
async fn scanned_unheard(h: &Home) -> (Serving, FakeServer, mpsc::Sender<()>) {
    let (serving, server) = showing_code(h).await;
    let go = serving.screen.hold(1);
    server.deliver(pair_success(serving.chain.session(h.data())).await);
    server
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    (serving, server, go)
}

const KEPT: &str = "the code window closed after your phone had scanned, so brain kept the \
link; ask to unlink WhatsApp if you do not want it";

/// The phone has scanned and brain has not heard of it yet: the device may be listed on the
/// phone, so closing the window ends nothing, and only a logout deletes the session.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_closed_after_the_scan_keeps_the_pairing() {
    let h = home(None);
    let (mut serving, server, go) = scanned_unheard(&h).await;
    serving.screen.no(1);
    go.send(()).unwrap();
    until("the connection closing", || server.closed()).await;
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), KEPT);
    assert_eq!(h.state(), WaState::Linking);

    // The client waits before it dials again.
    a_look().await;
    serving.clock.advance(Duration::from_secs(60));
    serving.up(1).await;
    assert_eq!(h.state(), WaState::Linked);
    a_look().await;
    assert_eq!(h.said(), KEPT, "the login took the words away");
    assert_eq!(
        serving.chain.changed(),
        [("write", Item::Session), ("write", Item::Names)]
    );
    serving.end();
}

/// What closed the window is not lost when the link is kept all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_scanned_link_whose_code_window_failed_logs_why() {
    let h = home(None);
    let (mut serving, _server, go) = scanned_unheard(&h).await;
    serving
        .screen
        .answer(1, Err(io::Error::other("it went away")));
    go.send(()).unwrap();
    let why = serving.failure().await;
    assert!(why.contains("it went away"), "{why}");
    until("it being said", || h.said() == KEPT).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_failed_as_its_code_window_closed_is_logged() {
    let h = home(None);
    let (mut serving, server, go) = scanned_unheard(&h).await;
    // Paired, the client dials again, and fails before it does.
    h.sql(NO_COUNT);
    server.drop_link();
    a_look().await;
    serving.clock.advance(Duration::from_secs(60));
    a_look().await;
    serving.screen.no(1);
    go.send(()).unwrap();
    let closed = serving.failure().await;
    assert!(closed.contains("the code window was closed"), "{closed}");
    let why = serving.failure().await;
    assert!(why.contains("no count"), "{why}");
    serving.end();
}

/// A client that had just been logged out leaves no link to say was kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_logged_out_as_its_code_window_closed_is_said_so() {
    let h = home(None);
    let (mut serving, server, go) = scanned_unheard(&h).await;
    server.deliver(stream_error("401"));
    until("the logout", || h.state() == WaState::Unlinked).await;
    a_look().await;
    serving.screen.no(1);
    go.send(()).unwrap();
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(
        h.said(),
        "WhatsApp unlinked brain from your phone; chats stop here until you link again."
    );
    serving.end();
}

/// A close is not forgotten for want of the key: once the session can be read, a link nobody
/// scanned ends, and no code window comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_closed_while_locked_does_not_come_back() {
    let h = home(None);
    let (mut serving, _server) = showing_code(&h).await;
    serving.chain.refuse(Some(KeyError::Locked));
    serving.screen.no(1);
    until("it being said", || !h.said().is_empty()).await;
    a_look().await;
    a_look().await;
    assert_eq!(serving.chain.refused(), 1, "asked again at once");
    serving.chain.refuse(None);
    serving.clock.advance(Duration::from_secs(60));
    until("the link ending", || h.state() == WaState::Unlinked).await;
    until("the session going", || h.count("wa_session") == 0).await;
    serving.stays_at(1).await;
    // Settled once: nothing goes back for a key that is deleted by now.
    assert_eq!(
        h.said(),
        "linking did not finish: the code window was closed"
    );
    assert_eq!(serving.screen.count(), 2);
    serving.end();
}

/// The wait a settle was put off for may end in the middle of a look. A link still to be settled
/// dials nothing then either, or its client would keep the session of an unlinked account.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_that_ends_during_a_look_dials_no_closed_link() {
    let h = home(None);
    let (mut serving, _server) = showing_code(&h).await;
    serving.chain.refuse(Some(KeyError::Locked));
    serving.screen.no(1);
    until("it being said", || !h.said().is_empty()).await;
    a_look().await;
    serving.chain.refuse(None);
    serving.clock.advance_after_a_read(Duration::from_secs(60));
    until("the link ending", || h.state() == WaState::Unlinked).await;
    until("the session going", || h.count("wa_session") == 0).await;
    serving.stays_at(1).await;
    serving.end();
}

/// A close still to be settled is of the link before the yes, not of the one it starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_drops_an_earlier_close() {
    let h = home(None);
    let (mut serving, _server) = showing_code(&h).await;
    serving.chain.refuse(Some(KeyError::Locked));
    serving.screen.no(1);
    until("it being said", || !h.said().is_empty()).await;
    h.sql("UPDATE wa_account SET state = 'unlinked'");
    // The next link dials at once, with nothing to wait out on a clock that stands still.
    h.sql("DELETE FROM wa_backoff");
    serving.chain.refuse(None);

    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(2, "confirm").await;
    serving.screen.yes(2);

    serving.network.server(1).await;
    a_look().await;
    a_look().await;
    assert_eq!(h.state(), WaState::Linking);
    serving.end();
}

/// An unlink ends a closed link itself, so nothing is left to settle once the Keychain opens.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_takes_over_a_closed_link() {
    let h = home(None);
    let (mut serving, _server) = showing_code(&h).await;
    serving.chain.refuse(Some(KeyError::Locked));
    serving.screen.no(1);
    until("it being said", || !h.said().is_empty()).await;
    a_look().await;
    serving.chain.refuse(None);
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    let said = h.said();
    serving.clock.advance(Duration::from_secs(600));
    a_look().await;
    assert_eq!(h.said(), said);
    assert_eq!(h.state(), WaState::Unlinked);
    serving.end();
}

/// With no key to open the session by, whether the phone scanned cannot be told, and what
/// cannot be told is not deleted.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_closed_while_the_keychain_is_locked_deletes_nothing() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    serving.chain.refuse(Some(KeyError::Locked));
    serving.screen.no(1);
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "brain needs Keychain access");
    a_look().await;
    assert_eq!(h.state(), WaState::Linking);
    assert_eq!(
        serving.chain.changed(),
        [("write", Item::Session), ("write", Item::Names)]
    );
    serving.end();
}

/// The codes running out is the time a link has. Only a person starts another.
#[tokio::test(flavor = "multi_thread")]
async fn codes_that_run_out_close_the_window_and_end_the_link() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    server.deliver(codes(&[]));
    serving.screen.closed(1).await;
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert!(h.said().contains("did not finish"), "{}", h.said());
    assert!(!h.code_file().exists());
    serving.stays_at(1).await;
    assert_eq!(serving.screen.count(), 2);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_that_cannot_open_ends_the_link_and_says_why() {
    let h = home(None);
    let screen = Screen::broken("image");
    let network = Network::meeting([Meet::Silent]);
    let mut serving = start_on(&h, Chain::default(), network, screen, Hands::new());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    until("the connection closing", || server.closed()).await;
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert!(h.said().contains("no window here"), "{}", h.said());
    assert!(!h.code_file().exists());
    serving.stays_at(1).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_that_cannot_be_asked_links_nothing_and_says_why() {
    // A window that cannot open, and one that fails once open.
    for broken in [true, false] {
        let h = home(None);
        let screen = match broken {
            true => Screen::broken("confirm"),
            false => Screen::default(),
        };
        let mut serving = start_on(
            &h,
            Chain::default(),
            Network::default(),
            screen,
            Hands::new(),
        );
        h.ask(WaRequest::Link, &serving.clock);
        if !broken {
            serving.screen.window(0, "confirm").await;
            serving
                .screen
                .answer(0, Err(io::Error::other("no window here")));
        }
        until("the request going", || h.request().is_none()).await;
        assert!(h.said().contains("no window here"), "{}", h.said());
        assert_eq!(h.state(), WaState::Unlinked);
        serving.stays_at(0).await;
        assert_eq!(serving.chain.changed(), []);
        serving.end();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_to_link_too_old_or_from_the_future_opens_no_window() {
    for offset in [-601, 60] {
        let h = with_session("attention").await;
        let clock = Hands::new();
        let at = clock.now() + jiff::SignedDuration::from_secs(offset);
        h.store().wa_request("v", WaRequest::Link, at).unwrap();
        let screen = Screen::default();
        let mut serving = start_on(&h, Chain::keyed(), Network::default(), screen, clock);
        until("the request going", || h.request().is_none()).await;
        assert!(h.said().contains("too old"), "{offset}: {}", h.said());
        assert_eq!(serving.screen.count(), 0);
        assert_eq!(h.state(), WaState::Attention);
        assert_ne!(h.count("wa_session"), 0);
        serving.end();
    }
}

/// A link nobody scanned, long enough ago that nobody is at the screen
/// waiting for it: no code is drawn, and it ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_never_paired_and_left_long_ago_draws_no_code() {
    let h = home(Some("linking"));
    let clock = Hands::new();
    let at = clock.now() - jiff::SignedDuration::from_secs(601);
    h.sql(&format!("UPDATE wa_account SET asked_at = '{at}'"));
    let network = Network::meeting([Meet::Silent]);
    let mut serving = start_on(&h, Chain::keyed(), network, Screen::default(), clock);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    until("the connection closing", || server.closed()).await;
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert!(h.said().contains("did not finish"), "{}", h.said());
    assert_eq!(serving.screen.count(), 0);
    assert!(!h.code_file().exists());
    serving.stays_at(1).await;
    serving.end();
}

/// A code somebody may be looking at is redrawn however long ago the link was
/// asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_already_up_is_not_closed_for_age() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    let first = std::fs::read_to_string(h.code_file()).unwrap();
    serving.clock.advance(Duration::from_secs(601));
    server.deliver(codes(&["ref-two"]));
    until("the second code", || {
        std::fs::read_to_string(h.code_file()).is_ok_and(|drawn| drawn != first)
    })
    .await;
    assert_eq!(h.state(), WaState::Linking);
    serving.end();
}

/// A yes to link again and then no network, for longer than a request lives:
/// the session that is kept is not deleted for being old, nor while the
/// Keychain is locked.
#[tokio::test(flavor = "multi_thread")]
async fn a_relink_left_half_way_keeps_the_session() {
    let h = with_session("attention").await;
    let network = Network::meeting([Meet::Refuse]);
    let mut serving = start(&h, Chain::keyed(), network.clone());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    network.server(0).await;
    serving.end();
    let before = rows(h.data());

    serving.clock.advance(Duration::from_secs(601));
    let chain = serving.chain.clone();
    chain.refuse(Some(KeyError::Locked));
    let clock = serving.clock.clone();
    let mut again = start_on(&h, chain, network, Screen::default(), clock);
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "brain needs Keychain access");
    a_look().await;
    assert_eq!(h.state(), WaState::Linking);
    assert_eq!(rows(h.data()), before);

    again.chain.refuse(None);
    again.clock.advance(Duration::from_secs(60));
    a_look().await;
    // The client waits before it dials again.
    again.clock.advance(Duration::from_secs(60));
    again.up(1).await;
    assert_eq!(h.state(), WaState::Linked);
    assert_eq!(again.chain.changed(), []);
    assert_eq!(again.screen.count(), 0);
    again.end();
}

/// A phone that scanned, and a daemon that stopped before the login: the
/// phone lists the device, so brain logs in with it whenever it can.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_link_paired_and_left_half_way_logs_in_later() {
    let h = home(None);
    let network = Network::meeting([Meet::Silent, Meet::Refuse]);
    let mut serving = start(&h, Chain::default(), network.clone());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    server.deliver(pair_success(serving.chain.session(h.data())).await);
    server
        .wait_for("its own signature", |node| {
            node.as_node_ref()
                .get_optional_child("pair-device-sign")
                .is_some()
        })
        .await;
    server.deliver(stream_error("515"));
    network.server(1).await;
    serving.end();

    serving.clock.advance(Duration::from_secs(601));
    let chain = serving.chain.clone();
    let clock = serving.clock.clone();
    let mut again = start_on(&h, chain, network, Screen::default(), clock);
    a_look().await;
    again.clock.advance(Duration::from_secs(60));
    again.up(2).await;
    assert_eq!(h.state(), WaState::Linked);
    assert_eq!(
        again.chain.changed(),
        [("write", Item::Session), ("write", Item::Names)]
    );
    assert_eq!(again.screen.count(), 0);
    again.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_of_another_notes_folder_is_not_connected() {
    let h = with_session("linked").await;
    h.sql(
        "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/nowhere', 'inbox', 0);
         UPDATE wa_account SET vault = 'w';",
    );
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.stays_at(0).await;
    assert_ne!(h.count("wa_session"), 0);
    // Its unlink is still honoured: the daemon that is here is the only one there is.
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.count("wa_session"), 0);
    assert_eq!(h.state(), WaState::Unlinked);
    assert!(h.said().contains("Linked devices"), "{}", h.said());
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_account_is_connected_once_and_a_stop_ends_it() {
    let h = with_session("linked").await;
    std::fs::write(h.code_file(), "left by a daemon that died").unwrap();
    let mut serving = start(&h, Chain::keyed(), Network::default());
    let server = serving.up(0).await;
    assert!(!h.code_file().exists());
    a_look().await;
    assert_eq!(serving.network.count(), 1);
    serving.end();
    assert!(server.closed());
    assert_eq!(h.state(), WaState::Linked);
}

// What ends a link.

/// What the person has of a chat: its rows, and a note in their folder.
fn keeps_notes(h: &Home) -> PathBuf {
    h.chat(1, &[1], "Dana");
    let note = h.vault.path().join("whatsapp.md");
    std::fs::write(&note, "what Dana said").unwrap();
    note
}

#[tokio::test(flavor = "multi_thread")]
async fn logged_out_deletes_session_and_key_keeps_notes_and_says_it_once() {
    let h = with_session("linked").await;
    let note = keeps_notes(&h);
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await.deliver(stream_error("401"));
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert_eq!(serving.chain.changed(), [("delete", Item::Session)]);
    assert_eq!(serving.chain.item(Item::Names), Some(NAMES_KEY.to_vec()));
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "what Dana said");
    assert_eq!(h.count("wa_chats"), 1);
    assert_eq!(h.count("wa_lines"), 1);
    let words = "WhatsApp unlinked brain from your phone; chats stop here until you link again. \
                 What brain stored of your chats stays: ask to unlink WhatsApp to delete it.";
    assert_eq!(h.store().wa_tell().unwrap().as_deref(), Some(words));
    assert_eq!(h.store().wa_tell().unwrap(), None);
    serving.stays_at(1).await;
    assert_eq!(h.store().wa_tell().unwrap(), None);
    assert_eq!(serving.screen.count(), 0);
    serving.end();
}

/// The daemon can stop half way through acting on a logout. What is left is deleted later, and a
/// Keychain that refuses is only logged, so the words of the logout stay.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlinked_account_keeps_no_session_and_a_refused_delete_is_tried_again() {
    let h = with_session("unlinked").await;
    h.store().wa_say("WhatsApp unlinked brain").unwrap();
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let before = rows(h.data());
    let mut serving = start(&h, chain, Network::default());
    assert_eq!(serving.failure().await, "brain needs Keychain access");
    a_look().await;
    assert_eq!(rows(h.data()), before);
    assert_eq!(h.said(), "WhatsApp unlinked brain");
    assert_eq!(serving.chain.refused(), 1, "asked again at once");
    serving.chain.refuse(None);
    serving.clock.advance(Duration::from_secs(60));
    until("the session going", || h.count("wa_session") == 0).await;
    assert_eq!(serving.chain.item(Item::Session), None);
    assert_eq!(serving.network.count(), 0);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn locked_or_denied_never_deletes_the_session() {
    for refusal in [KeyError::Locked, KeyError::Denied] {
        let h = with_session("linked").await;
        let chain = Chain::keyed();
        chain.refuse(Some(refusal.clone()));
        let before = rows(h.data());
        let mut serving = start(&h, chain, Network::default());
        until("it being said", || !h.said().is_empty()).await;
        assert_eq!(h.said(), "brain needs Keychain access", "{refusal:?}");
        // Not asked again at once, however often the account is looked at.
        a_look().await;
        a_look().await;
        assert_eq!(serving.network.count(), 0);
        assert_eq!(serving.chain.changed(), []);
        assert_eq!(rows(h.data()), before);
        assert_eq!(h.state(), WaState::Linked, "{refusal:?}");
        assert_eq!(serving.chain.refused(), 1, "asked again at once");

        // The daemon need not start again for the client to.
        serving.chain.refuse(None);
        serving.clock.advance(Duration::from_secs(60));
        serving.up(0).await;
        assert_eq!(h.said(), "", "{refusal:?}");
        assert_eq!(serving.chain.changed(), []);
        serving.end();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_is_gone_needs_a_link_again_and_deletes_nothing() {
    let h = with_session("linked").await;
    let before = rows(h.data());
    let mut serving = start(&h, Chain::default(), Network::default());
    until("it being said", || !h.said().is_empty()).await;
    assert!(h.said().contains("link it again"), "{}", h.said());
    assert_eq!(h.state(), WaState::Attention);
    serving.stays_at(0).await;
    assert_eq!(rows(h.data()), before);
    assert_eq!(serving.chain.changed(), []);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_replaced_stops_and_does_not_reconnect() {
    let h = with_session("linked").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await.deliver(conflict("replaced"));
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(
        h.said(),
        "WhatsApp stopped: another client took this one's place; link it again"
    );
    assert_eq!(h.state(), WaState::Attention);
    serving.stays_at(1).await;
    assert_ne!(h.count("wa_session"), 0);
    assert_eq!(serving.chain.changed(), []);
    serving.end();

    // Nor after a restart of the daemon.
    let mut again = start(&h, Chain::keyed(), Network::default());
    again.stays_at(0).await;
    again.end();
}

/// Linking again from there uses the device that is kept: no code, and nothing
/// is paired twice.
#[tokio::test(flavor = "multi_thread")]
async fn linking_again_with_the_session_kept_shows_no_code() {
    let h = with_session("attention").await;
    h.sql("UPDATE wa_account SET reviewed = 1");
    h.store().wa_say("WhatsApp stopped").unwrap();
    // Whoever sees the yes taken reads no failure of the link before it.
    h.said_first("linking", "");
    let mut serving = start(&h, Chain::keyed(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    until("the yes taken", || h.request().is_none()).await;
    assert_eq!(h.said(), "");
    serving.up(0).await;
    assert_eq!(h.state(), WaState::Linked);
    assert!(h.reviewed());
    a_look().await;
    serving.clock.advance(Duration::from_secs(31));
    a_look().await;
    assert_eq!(serving.screen.count(), 1);
    serving.end();
}

/// A session no key opens any more is not a link brain can go on with.
#[tokio::test(flavor = "multi_thread")]
async fn linking_again_with_a_session_no_key_opens_starts_over() {
    let h = with_session("attention").await;
    h.sql("UPDATE wa_account SET reviewed = 1");
    let chain = Chain::default();
    let mut serving = start(&h, chain, Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    assert_eq!(h.state(), WaState::Linking);
    assert!(!h.reviewed());
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keychain_that_refuses_at_the_yes_links_nothing_and_says_why() {
    let h = home(None);
    let chain = Chain::default();
    chain.refuse(Some(KeyError::Denied));
    let mut serving = start(&h, chain, Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.said(), "brain needs Keychain access");
    assert_eq!(h.state(), WaState::Unlinked);
    serving.stays_at(0).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn unlink_signs_out_and_clears_everything() {
    let h = with_session("linked").await;
    let note = keeps_notes(&h);
    let waits = "200000000000009@lid";
    let session = Chain::keyed().session(h.data());
    keep(
        &session,
        info(waits, waits, "WAITS", ""),
        crate::lines::words("w"),
    )
    .await;
    assert_eq!(h.count("wa_pending_lids"), 1);
    let mut serving = start(&h, Chain::keyed(), Network::default());
    let server = serving.up(0).await;
    h.ask(WaRequest::Unlink, &serving.clock);
    // The lines are the person's to delete, in a window: a no keeps them.
    serving.screen.window(0, "confirm").await;
    serving.screen.no(0);
    until("the request going", || h.request().is_none()).await;
    assert!(
        server.sent().iter().any(|n| n
            .as_node_ref()
            .get_optional_child("remove-companion-device")
            .is_some()),
        "the device was not removed"
    );
    assert!(server.closed());
    let account = stored(h.data());
    assert_eq!(account.state, WaState::Unlinked);
    assert_eq!(account.number_tail, None);
    assert_eq!(h.count("wa_session"), 0);
    assert_eq!(h.count("wa_pending_lids"), 0);
    assert_eq!(tried(h.data()), 0);
    assert_eq!(serving.chain.changed(), [("delete", Item::Session)]);
    assert_eq!(serving.chain.item(Item::Names), Some(NAMES_KEY.to_vec()));
    // WhatsApp confirmed it, so the phone has nothing left to remove.
    assert_eq!(h.said(), "");
    // The line already there, and the one the waiting id was learned from.
    assert_eq!(h.count("wa_lines"), 2);
    assert!(note.exists());
    assert_inside_the_list(&server);
    serving.stays_at(1).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn unlink_while_offline_says_remove_it_on_the_phone() {
    let h = with_session("attention").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.state(), WaState::Unlinked);
    assert_eq!(h.count("wa_session"), 0);
    assert!(h.said().contains("Linked devices"), "{}", h.said());
    assert_eq!(serving.network.count(), 0);
    serving.end();
}

const REMOVE_ON_PHONE: &str = "brain unlinked WhatsApp here. Your phone may still list it: \
open WhatsApp, Settings, Linked devices, and remove it.";

/// Unlinks, and returns what is said of it once the session is gone.
async fn unlinked(h: &Home, serving: &Serving) -> String {
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.count("wa_session"), 0);
    h.said()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_of_a_relink_not_yet_logged_in_says_to_remove_it_on_the_phone() {
    let h = with_session("attention").await;
    let network = Network::meeting([Meet::Refuse]);
    let mut serving = start(&h, Chain::keyed(), network.clone());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    network.server(0).await;
    assert_eq!(h.state(), WaState::Linking);
    assert_eq!(unlinked(&h, &serving).await, REMOVE_ON_PHONE);
    serving.end();
}

/// A code nobody scanned left nothing on the phone.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_of_a_link_never_scanned_says_nothing() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    assert_eq!(unlinked(&h, &serving).await, "");
    serving.end();
}

/// With the keys gone, whether the phone scanned cannot be told: the unlink is done all the
/// same, and says what may be left.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_that_cannot_tell_whether_the_phone_scanned_says_it_may_have() {
    let h = with_session("linking").await;
    h.sql(
        "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/nowhere', 'inbox', 0);
           UPDATE wa_account SET vault = 'w';",
    );
    let mut serving = start(&h, Chain::default(), Network::default());
    assert_eq!(unlinked(&h, &serving).await, REMOVE_ON_PHONE);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_the_keychain_refuses_is_kept_and_done_later() {
    let h = with_session("attention").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let before = rows(h.data());
    let mut serving = start(&h, chain, Network::default());
    h.ask(WaRequest::Unlink, &serving.clock);
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "brain needs Keychain access");
    assert_eq!(h.request(), Some(WaRequest::Unlink));
    assert_eq!(rows(h.data()), before);
    a_look().await;
    assert_eq!(serving.chain.refused(), 1, "asked again at once");
    serving.chain.refuse(None);
    // However long that takes: an unlink is honoured whenever it was asked.
    serving.clock.advance(Duration::from_secs(700));
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.count("wa_session"), 0);
    assert!(h.said().contains("Linked devices"), "{}", h.said());
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_closes_the_question_still_open() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    h.ask(WaRequest::Unlink, &serving.clock);
    serving.screen.closed(0).await;
    until("the request going", || h.request().is_none()).await;
    // Nothing was linked, so there is nothing to remove on the phone.
    assert_eq!(h.said(), "");
    serving.stays_at(0).await;
    serving.end();
}

// What an unlink leaves, and the window that asks whether to delete it.

/// A hold of a chat that is not linked, which an unlink and a delete leave as it is.
fn holds_someone(h: &Home) {
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0C', 'person')");
}

/// Unlinks an account with a chat, and returns the window that asks whether to delete it.
async fn asked_after_unlink(h: &Home, serving: &Serving) -> Shown {
    h.chat(1, &[1], "Dana");
    holds_someone(h);
    h.ask(WaRequest::Unlink, &serving.clock);
    serving.screen.window(0, "confirm").await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_asks_in_a_window_whether_to_delete_every_line_and_a_yes_does() {
    let h = with_session("linked").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await;

    let asked = asked_after_unlink(&h, &serving).await;

    assert_eq!(asked.yes, "Delete");
    assert!(asked.text.contains("every message"), "{}", asked.text);
    // The session is gone and the question is up, and nothing is deleted before the yes.
    assert_eq!(h.count("wa_session"), 0);
    assert_eq!(h.request(), Some(WaRequest::Erase));
    a_look().await;
    assert_eq!(h.count("wa_lines"), 1);
    serving.screen.yes(0);
    until("the deleting", || h.count("wa_lines") == 0).await;
    // The words go to the sessions' queue like a hold's, and the hold stays what it was.
    assert_eq!(h.count("wa_chats"), 0);
    assert_eq!(h.count("wa_quoted"), 1);
    assert_eq!(h.count("wa_holds"), 1);
    assert_eq!(h.request(), None);
    assert_eq!(h.state(), WaState::Unlinked);
    a_look().await;
    assert_eq!(serving.screen.count(), 1, "asked once");
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_to_the_unlink_window_keeps_every_line() {
    let h = with_session("attention").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    asked_after_unlink(&h, &serving).await;

    serving.screen.no(0);

    until("the ask ending", || h.request().is_none()).await;
    assert_eq!((h.count("wa_chats"), h.count("wa_lines")), (1, 1));
    assert_eq!(h.count("wa_quoted"), 0);
    a_look().await;
    assert_eq!(serving.screen.count(), 1, "asked once");
    serving.end();
}

/// Nobody there to answer is a no, and so is a window that cannot be shown, which says so.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_window_nobody_answers_or_that_cannot_be_shown_deletes_nothing() {
    let h = with_session("attention").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    asked_after_unlink(&h, &serving).await;
    serving.clock.advance(Duration::from_secs(901));
    until("the ask ending", || h.request().is_none()).await;
    assert_eq!((h.count("wa_chats"), h.count("wa_lines")), (1, 1));
    serving.screen.closed(0).await;
    serving.end();

    let h = with_session("attention").await;
    let mut serving = start_on(
        &h,
        Chain::keyed(),
        Network::default(),
        Screen::broken("confirm"),
        Hands::new(),
    );
    h.chat(1, &[1], "Dana");
    h.said_first("erase", "%could not ask you in a window%");
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the ask ending", || h.request().is_none()).await;
    assert_eq!((h.count("wa_chats"), h.count("wa_lines")), (1, 1));
    assert!(
        h.said().contains("could not ask you in a window"),
        "{}",
        h.said()
    );
    serving.end();
}

/// A door that closes the window for a new unlink leaves the old yes nothing to act on.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_asked_again_closes_the_window_and_asks_again() {
    let h = with_session("attention").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    asked_after_unlink(&h, &serving).await;

    h.ask(WaRequest::Unlink, &serving.clock);

    serving.screen.closed(0).await;
    serving.screen.window(1, "confirm").await;
    assert_eq!(h.count("wa_lines"), 1);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_with_nothing_stored_asks_nothing() {
    let h = with_session("attention").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    a_look().await;
    assert_eq!(serving.screen.count(), 0);
    serving.end();
}

/// The phone unlinked brain: nobody asked, so no window opens, and the words say what stays and
/// how to delete it. An unlink asked for after that asks the window.
#[tokio::test(flavor = "multi_thread")]
async fn a_logout_says_what_stays_and_an_unlink_after_it_asks_to_delete() {
    let h = with_session("linked").await;
    keeps_notes(&h);
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await.deliver(stream_error("401"));
    until("the session going", || h.count("wa_session") == 0).await;
    a_look().await;
    assert_eq!(
        h.said(),
        "WhatsApp unlinked brain from your phone; chats stop here until you link again. \
         What brain stored of your chats stays: ask to unlink WhatsApp to delete it."
    );
    assert_eq!(serving.screen.count(), 0);

    h.ask(WaRequest::Unlink, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    until("the deleting", || h.count("wa_lines") == 0).await;
    assert_eq!(h.said(), "");
    serving.end();
}

/// With the Names key gone brain can link and hold nothing, and can still be told to unlink and
/// to delete what it stored: nothing of that matches a hold.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_names_key_does_not_stop_an_unlink_and_its_delete() {
    let h = with_session("attention").await;
    let chain = Chain::keyed();
    chain
        .0
        .lock()
        .unwrap()
        .items
        .retain(|(i, _)| *i != Item::Names);
    let mut serving = start(&h, chain, Network::default());
    asked_after_unlink(&h, &serving).await;

    serving.screen.yes(0);

    until("the deleting", || h.count("wa_lines") == 0).await;
    assert_eq!(h.count("wa_session"), 0);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn relink_resumes_the_same_chats() {
    let h = home(None);
    let dana = Jid::new("15550000002", Server::Pn);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    links(&h, &mut serving, 0).await;
    let names = serving.chain.get(Item::Names).unwrap();
    let hash = chat_hash(&names, &dana);
    h.chat(1, &hash, "Dana");
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0C', 'person')");
    h.sql("UPDATE wa_account SET reviewed = 1");
    let first_key = serving.chain.item(Item::Session);

    h.ask(WaRequest::Unlink, &serving.clock);
    // Kept, so that a link made again finds them.
    serving.screen.window(2, "confirm").await;
    serving.screen.no(2);
    until("the request going", || h.request().is_none()).await;
    serving.end();

    let screen = Screen::default();
    let mut again = start_on(
        &h,
        serving.chain.clone(),
        Network::meeting([Meet::Silent]),
        screen,
        serving.clock.clone(),
    );
    h.ask(WaRequest::Link, &again.clock);
    links(&h, &mut again, 0).await;
    // A new session key, and the same names key, so the same chat is the same.
    assert_ne!(again.chain.item(Item::Session), first_key);
    let names = again.chain.get(Item::Names).unwrap();
    let kept: Vec<u8> = Connection::open(h.data().join(files::STORE))
        .unwrap()
        .query_row("SELECT jid_hash FROM wa_chats", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, chat_hash(&names, &dana));
    assert_eq!(h.count("wa_lines"), 1);
    assert!(h.store().wa_read(|tx| tx.held(&[0x0c])).unwrap());
    // A new link brings history again, so the person is asked again.
    assert!(!h.reviewed());
    again.end();
}

// The chats to keep out.

/// A link just made, with the question and the code windows behind it.
async fn just_linked() -> (Home, Serving) {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    links(&h, &mut serving, 0).await;
    (h, serving)
}

/// A contact chooses their own name: one that reverses the text after it is shown as it is
/// spelled, in quotes, so it cannot stand in for another chat's row.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_named_with_reversing_marks_is_listed_spelled_out_in_quotes() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "\u{202e}Eve");
    a_look().await;
    serving.clock.advance(Duration::from_secs(30));
    let chats = serving.screen.window(2, "pick").await;
    assert_eq!(chats.items, ["\"\\u{202e}Eve\""]);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chats_are_shown_once_no_new_one_has_come_for_a_while() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    a_look().await;
    serving.clock.advance(Duration::from_secs(29));
    a_look().await;
    assert_eq!(serving.screen.count(), 2);
    // History is still arriving: the wait starts over.
    h.chat(2, &[2], "Book club");
    h.sql("UPDATE wa_chats SET is_group = 1 WHERE id = 2");
    a_look().await;
    serving.clock.advance(Duration::from_secs(29));
    a_look().await;
    assert_eq!(serving.screen.count(), 2);
    serving.clock.advance(Duration::from_secs(1));
    let chats = serving.screen.window(2, "pick").await;
    assert_eq!(chats.items, ["\"Book club\" (group)", "\"Dana\""]);
    assert!(
        chats.text.contains("every chat except those you tick"),
        "{}",
        chats.text
    );
    serving.end();
}

/// Brings the window of chats up, for a link just made.
async fn shown_chats(serving: &Serving, n: usize, kind: &str) -> Shown {
    a_look().await;
    serving.clock.advance(Duration::from_secs(31));
    serving.screen.window(n, kind).await
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_explicit_confirm_sets_reviewed() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");

    // Closed.
    shown_chats(&serving, 2, "pick").await;
    serving.screen.no(2);
    a_look().await;
    serving.clock.advance(Duration::from_secs(3600));
    a_look().await;
    assert!(!h.reviewed());
    assert_eq!(serving.screen.count(), 3, "it was shown again unasked");

    // Asked for again, it opens at once; left alone, it is closed.
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(3, "pick").await;
    assert_eq!(h.request(), None);
    // Asked for while it is up, the window stays as it is.
    h.ask(WaRequest::Link, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    a_look().await;
    assert_eq!(serving.screen.count(), 4);
    serving.clock.advance(Duration::from_secs(899));
    a_look().await;
    assert!(!serving.screen.0.lock().unwrap().closed[3]);
    serving.clock.advance(Duration::from_secs(1));
    serving.screen.closed(3).await;
    assert!(!h.reviewed());

    // Broken.
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(4, "pick").await;
    serving
        .screen
        .answer(4, Err(io::Error::other("no window here")));
    until("it being said", || h.said().contains("no window here")).await;
    assert!(!h.reviewed());

    // Confirmed.
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(5, "pick").await;
    serving.screen.yes(5);
    until("the review", || h.reviewed()).await;
    assert_eq!(h.count("wa_lines"), 1);
    assert_eq!(h.count("wa_holds"), 0);

    // Reviewed, so asking to link again asks nothing.
    h.ask(WaRequest::Link, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    a_look().await;
    assert_eq!(serving.screen.count(), 7, "only the notice followed");
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn hold_screen_ticks_delete_lines_before_any_note_exists() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    h.chat(2, &[2], "Book club");
    let chats = shown_chats(&serving, 2, "pick").await;
    assert_eq!(chats.items, ["\"Book club\"", "\"Dana\""]);
    assert!(!h.reviewed());
    serving.screen.answer(2, Ok(Some(vec![1])));
    until("the review", || h.reviewed()).await;
    let left: Vec<String> = h
        .store()
        .wa_chats()
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(left, ["Book club"]);
    assert_eq!(h.count("wa_lines"), 1);
    // Dana's chat is the one held, by the hash it was recorded under.
    assert!(h.store().wa_read(|tx| tx.held(&[1])).unwrap());
    assert!(!h.store().wa_read(|tx| tx.held(&[2])).unwrap());
    assert_eq!(std::fs::read_dir(h.vault.path()).unwrap().count(), 0);
    serving.end();
}

/// A tick holds as the person's own command does: both of a person's addresses, and what waits
/// to be read of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_tick_holds_both_addresses_and_takes_what_waits_to_be_read() {
    let (h, mut serving) = just_linked().await;
    let names = serving.chain.get(Item::Names).unwrap();
    let lid = Jid::new("999000111", Server::Lid);
    let pn = Jid::new("15550001111", Server::Pn);
    h.chat(1, &chat_hash(&names, &lid), "Dana");
    let session = serving.chain.session(h.data());
    session
        .put_lid_mapping(&LidPnMappingEntry {
            lid: "999000111".into(),
            phone_number: "15550001111".into(),
            created_at: 1,
            updated_at: 1,
            learning_source: "usync".into(),
        })
        .await
        .unwrap();
    let spelled = lid.to_string();
    session
        .store_pending_inbound(&spelled, &spelled, "m1", b"waiting words")
        .await
        .unwrap();
    let held = || {
        h.store()
            .wa_read(|tx| tx.held(&chat_hash(&names, &pn)))
            .unwrap()
    };
    assert!(!held());
    shown_chats(&serving, 2, "pick").await;
    serving.screen.answer(2, Ok(Some(vec![0])));

    until("the review", || h.reviewed()).await;

    assert!(held());
    let waiting = session
        .get_pending_inbound(&spelled, &spelled, "m1")
        .await
        .unwrap();
    assert_eq!(waiting, None);
    serving.end();
}

// Holds.

/// A chat held from the tool, with its deleting still to be asked.
fn held_waiting(h: &Home) {
    h.chat(1, &[1], "Dana \"the\" tester");
    h.sql("INSERT INTO wa_holds(jid_hash, held_by, delete_pending) VALUES (X'01', 'person', 1)");
}

fn asked_to_delete(h: &Home) -> i64 {
    h.count("wa_holds WHERE delete_pending = 1")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_deletes_what_a_hold_left_waiting_with_no_account() {
    let h = home(None);
    held_waiting(&h);
    h.sql("UPDATE wa_chats SET is_group = 1");
    let mut serving = start(&h, Chain::default(), Network::default());

    let asked = serving.screen.window(0, "confirm").await;
    assert_eq!(asked.yes, "Delete");
    assert!(
        asked.text.contains(r#""Dana \"the\" tester" (group)"#),
        "{}",
        asked.text
    );
    a_look().await;
    assert_eq!(h.count("wa_lines"), 1, "nothing goes before the yes");
    serving.screen.yes(0);
    until("the deleting", || h.count("wa_lines") == 0).await;

    assert_eq!((h.count("wa_chats"), h.count("wa_holds")), (0, 1));
    assert_eq!(asked_to_delete(&h), 0);
    a_look().await;
    assert_eq!(serving.screen.count(), 1);
    serving.end();
}

/// Someone brain has no chat with, but quotes of, is asked about too.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_waiting_for_someone_with_no_chat_is_asked_about() {
    let h = home(None);
    h.chat(1, &[1], "Dana");
    h.sql("INSERT INTO wa_holds(jid_hash, held_by, delete_pending) VALUES (X'02', 'person', 1)");
    h.sql("UPDATE wa_lines SET quote = 'quoted', quote_chat = X'02'");
    let mut serving = start(&h, Chain::default(), Network::default());

    let asked = serving.screen.window(0, "confirm").await;

    let who = "someone it has no chat with, whose words or notes it still has";
    assert!(asked.text.contains(who), "{}", asked.text);
    assert!(!asked.text.contains("Dana"), "{}", asked.text);
    serving.screen.yes(0);
    until("the deleting", || asked_to_delete(&h) == 0).await;
    assert_eq!(h.count("wa_lines WHERE quote IS NOT NULL"), 0);
    assert_eq!(h.count("wa_lines"), 1);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn anything_but_a_yes_keeps_the_chat_held_and_what_brain_has() {
    for broken in [false, true] {
        let h = home(None);
        held_waiting(&h);
        let screen = match broken {
            true => Screen::broken("confirm"),
            false => Screen::default(),
        };
        let mut serving = start_on(
            &h,
            Chain::default(),
            Network::default(),
            screen,
            Hands::new(),
        );
        if broken {
            until("it being said", || h.said().contains("no window here")).await;
        } else {
            serving.screen.window(0, "confirm").await;
            serving.screen.no(0);
        }

        until("the answer", || asked_to_delete(&h) == 0).await;

        assert_eq!(h.count("wa_lines"), 1, "broken: {broken}");
        assert_eq!(h.count("wa_holds"), 1, "broken: {broken}");
        a_look().await;
        assert!(serving.screen.count() <= 1, "it was asked again");
        serving.end();
    }
}

/// A window left alone for a quarter of an hour is a no, and one closed by a stop is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_hold_window_left_alone_is_a_no_and_a_stop_is_not() {
    let h = home(None);
    held_waiting(&h);
    let mut serving = start(&h, Chain::default(), Network::default());
    serving.screen.window(0, "confirm").await;
    let (screen, clock) = (serving.screen.clone(), serving.clock.clone());
    serving.end();
    assert_eq!(asked_to_delete(&h), 1);

    let mut serving = start_on(&h, Chain::default(), Network::default(), screen, clock);
    serving.screen.window(1, "confirm").await;
    serving.clock.advance(Duration::from_secs(899));
    a_look().await;
    assert_eq!(asked_to_delete(&h), 1);
    serving.clock.advance(Duration::from_secs(1));
    serving.screen.closed(1).await;

    until("the answer", || asked_to_delete(&h) == 0).await;
    assert_eq!(h.count("wa_lines"), 1);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_yes_lifts_a_hold() {
    let h = home(None);
    let clock = Hands::new();
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person'), (X'02', 'crm')");
    let ask = |hash: u8, by, tail| {
        let hashes = [vec![hash]];
        h.store()
            .wa_write(|tx| tx.ask_lift(&hashes, by, tail, clock.now()))
            .unwrap();
    };
    ask(1, HeldBy::Person, Some("1111"));
    let mut serving = start_on(
        &h,
        Chain::default(),
        Network::default(),
        Screen::default(),
        clock.clone(),
    );

    let asked = serving.screen.window(0, "confirm").await;
    assert!(
        asked.text.contains("the number ending 1111"),
        "{}",
        asked.text
    );
    assert!(!asked.text.contains("company"), "{}", asked.text);
    serving.screen.no(0);
    until("the answer", || {
        h.count("wa_holds WHERE lift_at IS NOT NULL") == 0
    })
    .await;
    assert_eq!(h.count("wa_holds"), 2);

    h.chat(1, &[2], "Dana");
    ask(2, HeldBy::Crm, None);
    let asked = serving.screen.window(1, "confirm").await;
    assert!(
        asked
            .text
            .contains(r#""Dana" (kept out for your company's records)"#),
        "{}",
        asked.text
    );
    serving.screen.yes(1);

    until("the lift", || h.count("wa_holds") == 1).await;
    assert_eq!(h.count("wa_holds WHERE held_by = 'person'"), 1);

    // Left alone for a quarter of an hour.
    ask(1, HeldBy::Person, None);
    serving.screen.window(2, "confirm").await;
    clock.advance(Duration::from_secs(899));
    a_look().await;
    assert_eq!(h.count("wa_holds WHERE lift_at IS NOT NULL"), 1);
    clock.advance(Duration::from_secs(1));
    serving.screen.closed(2).await;
    until("the answer", || {
        h.count("wa_holds WHERE lift_at IS NOT NULL") == 0
    })
    .await;
    assert_eq!(h.count("wa_holds"), 1);
    serving.end();
}

/// An unhold waits its turn behind another window, however long that one is left up.
#[tokio::test(flavor = "multi_thread")]
async fn a_lift_behind_another_window_is_still_asked() {
    let h = home(None);
    held_waiting(&h);
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'02', 'person')");
    let mut serving = start(&h, Chain::default(), Network::default());
    serving.screen.window(0, "confirm").await;
    h.store()
        .wa_write(|tx| tx.ask_lift(&[vec![2]], HeldBy::Person, None, serving.clock.now()))
        .unwrap();
    a_look().await;
    serving.clock.advance(Duration::from_secs(700));
    a_look().await;

    serving.screen.no(0);

    let asked = serving.screen.window(1, "confirm").await;
    assert_eq!(asked.yes, "Read again");
    serving.end();
}

/// A wait ends with the window it was behind: one asked long ago is not asked because some
/// window was up back then.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_behind_a_window_ends_with_it() {
    let h = home(None);
    held_waiting(&h);
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'02', 'person')");
    let mut serving = start(&h, Chain::default(), Network::default());
    serving.screen.window(0, "confirm").await;
    let then = serving.clock.now();
    a_look().await;
    serving.screen.no(0);
    until("the answer", || asked_to_delete(&h) == 0).await;
    a_look().await;
    serving.clock.advance(Duration::from_secs(700));

    h.store()
        .wa_write(|tx| tx.ask_lift(&[vec![2]], HeldBy::Person, None, then))
        .unwrap();

    until("it being dropped", || {
        h.count("wa_holds WHERE lift_at IS NOT NULL") == 0
    })
    .await;
    a_look().await;
    assert_eq!(serving.screen.count(), 1);
    serving.end();
}

/// Chats brain deleted have no name left to show, so the window says how many they are. Where the
/// unhold named a number, or brain has the chat still, that is what it says.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_about_deleted_chats_says_how_many() {
    let (gone, number) = (Some("X'AA'"), Some("1111"));
    for (chats, named, hashed, tail, words) in [
        (1, false, gone, None, "brain keeps a chat it deleted out."),
        (2, false, gone, None, "brain keeps 2 chats it deleted out."),
        (
            1,
            false,
            gone,
            number,
            "brain keeps the number ending 1111 out.",
        ),
        (1, false, None, None, "brain keeps a chat out."),
        (1, true, gone, number, r#"brain keeps "Dana" out."#),
        (1, true, gone, None, r#"brain keeps "Dana" out."#),
    ] {
        let h = home(None);
        if named {
            h.chat(1, &[1], "Dana");
        }
        let hashed = hashed.unwrap_or("NULL");
        let mut all = Vec::new();
        for hash in 1..=chats {
            // The second address of a person has no chat, and no name, of its own.
            h.sql(&format!(
                "INSERT INTO wa_holds(jid_hash, held_by, name_hash)
                 VALUES (X'0{hash}', 'person', {hashed}), (X'1{hash}', 'person', NULL)"
            ));
            all.push(vec![hash]);
            if !named {
                all.push(vec![16 + hash]);
            }
        }
        let clock = Hands::new();
        h.store()
            .wa_write(|tx| tx.ask_lift(&all, HeldBy::Person, tail, clock.now()))
            .unwrap();
        let mut serving = start_on(
            &h,
            Chain::default(),
            Network::default(),
            Screen::default(),
            clock,
        );

        let asked = serving.screen.window(0, "confirm").await;

        assert!(asked.text.starts_with(words), "{}", asked.text);
        serving.end();
    }
}

/// One yes lifts everything the window is about, so numbers that end alike are each listed.
#[tokio::test(flavor = "multi_thread")]
async fn two_numbers_that_end_alike_are_both_listed() {
    let h = home(None);
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person'), (X'02', 'person')");
    let clock = Hands::new();
    for hash in [1, 2] {
        let at = clock.now() - Duration::from_secs(u64::from(hash));
        h.store()
            .wa_write(|tx| tx.ask_lift(&[vec![hash]], HeldBy::Person, Some("1111"), at))
            .unwrap();
    }
    let mut serving = start_on(
        &h,
        Chain::default(),
        Network::default(),
        Screen::default(),
        clock,
    );

    let asked = serving.screen.window(0, "confirm").await;

    let words = "brain keeps the number ending 1111, the number ending 1111 out.";
    assert!(asked.text.starts_with(words), "{}", asked.text);
    serving.end();
}

/// Nobody is still waiting for a window about an unhold asked for while brain was not running.
#[tokio::test(flavor = "multi_thread")]
async fn an_unhold_asked_long_ago_is_not_asked() {
    let h = home(None);
    let clock = Hands::new();
    h.sql("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person')");
    h.store()
        .wa_write(|tx| tx.ask_lift(&[vec![1]], HeldBy::Person, None, clock.now()))
        .unwrap();
    clock.advance(Duration::from_secs(601));
    let mut serving = start_on(
        &h,
        Chain::default(),
        Network::default(),
        Screen::default(),
        clock,
    );

    until("it being dropped", || {
        h.count("wa_holds WHERE lift_at IS NOT NULL") == 0
    })
    .await;
    a_look().await;

    assert_eq!(serving.screen.count(), 0);
    assert_eq!(h.count("wa_holds"), 1);
    serving.end();
}

/// An unlink closes whatever window is up, so nothing is asked until it is done.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_of_a_hold_while_an_unlink_waits() {
    let h = with_session("linked").await;
    held_waiting(&h);
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let clock = Hands::new();
    h.ask(WaRequest::Unlink, &clock);
    let mut serving = start_on(&h, chain, Network::default(), Screen::default(), clock);
    a_look().await;
    a_look().await;
    assert_eq!(serving.screen.count(), 0);
    assert_eq!(h.request(), Some(WaRequest::Unlink));
    serving.end();
}

/// Holds taken under another Names key would match nothing, so no link is made over them.
#[tokio::test(flavor = "multi_thread")]
async fn no_link_is_made_once_the_names_key_is_not_the_holds() {
    let h = home(None);
    h.sql("INSERT INTO meta(key, value) VALUES ('whatsapp.names', 'another')");
    let mut serving = start(&h, Chain::default(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);

    until("the request going", || h.request().is_none()).await;

    assert!(
        h.said().contains("which chats you keep out"),
        "{}",
        h.said()
    );
    assert_eq!(h.state(), WaState::Unlinked);
    assert_eq!(serving.network.count(), 0);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_chats_yet_a_confirm_still_has_to_be_given() {
    let (h, mut serving) = just_linked().await;
    let asked = shown_chats(&serving, 2, "confirm").await;
    assert!(asked.text.contains("found no chats yet"), "{}", asked.text);
    assert!(!h.reviewed());
    serving.screen.yes(2);
    until("the review", || h.reviewed()).await;
    serving.end();
}

/// A phone can take a login away again before the window was answered.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_are_not_shown_for_a_link_that_is_over() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    a_look().await;
    serving.network.server(1).await.deliver(stream_error("401"));
    until("the link ending", || h.state() == WaState::Unlinked).await;
    serving.clock.advance(Duration::from_secs(31));
    a_look().await;
    assert_eq!(serving.screen.count(), 2);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_link_offers_a_notice_to_copy_and_sends_nothing() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    serving.screen.yes(2);
    let notice = serving.screen.window(3, "offer").await;
    assert!(
        notice.text.contains("brain never sends it"),
        "{}",
        notice.text
    );
    for words in [
        "brain, an app that keeps our WhatsApp messages",
        "my AI assistant may read them",
        "left out",
    ] {
        assert!(notice.copy.contains(words), "{words}: {}", notice.copy);
    }
    serving.screen.yes(3);
    serving.screen.closed(3).await;
    a_look().await;
    for n in [0, 1] {
        assert_inside_the_list(&serving.network.server(n).await);
    }
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_status_from_the_phone_is_said() {
    let h = with_session("linked").await;
    let network = Network::meeting([Meet::Say(Box::new(failure(403)))]);
    let mut serving = start(&h, Chain::keyed(), network);
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(
        h.said(),
        "WhatsApp stopped: WhatsApp locked the account; link it again"
    );
    serving.end();
}

// What fails.

/// A window that closes the link cannot be shown: what was said in the others stands.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_of_chats_or_a_notice_that_cannot_open_is_said() {
    for (kind, words) in [
        ("pick", "brain could not show your chats: no window here"),
        (
            "offer",
            "brain could not show the message to copy: no window here",
        ),
    ] {
        let h = home(None);
        let screen = Screen::broken(kind);
        let network = Network::meeting([Meet::Silent]);
        let mut serving = start_on(&h, Chain::default(), network, screen, Hands::new());
        h.ask(WaRequest::Link, &serving.clock);
        links(&h, &mut serving, 0).await;
        h.chat(1, &[1], "Dana");
        a_look().await;
        serving.clock.advance(Duration::from_secs(31));
        if kind == "offer" {
            serving.screen.window(2, "pick").await;
            serving.screen.yes(2);
        }
        until("it being said", || !h.said().is_empty()).await;
        assert_eq!(h.said(), words);
        assert_eq!(h.reviewed(), kind == "offer");
        // Not tried again until it is asked for.
        serving.clock.advance(Duration::from_secs(60));
        a_look().await;
        assert_eq!(h.said(), words);
        serving.end();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_of_chats_that_fails_once_open_is_said() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    serving
        .screen
        .answer(2, Err(io::Error::other("it went away")));
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "brain could not show your chats: it went away");
    assert!(!h.reviewed());
    serving.end();
}

/// A tick the list does not have holds nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_tick_beyond_the_list_holds_nothing() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    serving.screen.answer(2, Ok(Some(vec![7])));
    until("the review", || h.reviewed()).await;
    assert_eq!(h.count("wa_holds"), 0);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_it_cannot_read_is_logged_once_and_ends_nothing() {
    let h = with_session("linked").await;
    h.sql("UPDATE wa_account SET ban_until = 'soon'");
    let mut serving = start(&h, Chain::keyed(), Network::default());
    let why = serving.failure().await;
    assert!(why.contains("parse four digit integer as year"), "{why}");
    a_look().await;
    a_look().await;
    assert!(serving.events.try_recv().is_err(), "it was logged again");
    h.sql("UPDATE wa_account SET ban_until = NULL");
    serving.up(0).await;
    serving.end();
}

/// Only the upgrade makes a store, so until there is one there is nothing to report.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_is_not_there_yet_is_waited_for() {
    let h = home(None);
    std::fs::remove_file(h.data().join(files::STORE)).unwrap();
    let mut serving = start(&h, Chain::default(), Network::default());
    a_look().await;
    assert!(serving.events.try_recv().is_err());
    assert!(!h.data().join(files::STORE).exists());
    serving.end();
}

/// A client that panics is one more failure: it is said, and tried again later.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_panics_is_said_and_tried_again() {
    let h = with_session("linked").await;
    let chain = Chain::keyed();
    chain.panic(true);
    let mut serving = start(&h, chain, Network::default());
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "WhatsApp stopped unexpectedly");
    serving.chain.panic(false);
    serving.clock.advance(Duration::from_secs(60));
    serving.up(0).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_said_is_logged_once() {
    let h = with_session("linked").await;
    let mut serving = start(&h, Chain::default(), Network::default());
    let said = tokio::time::timeout(DEADLINE, serving.events.recv())
        .await
        .unwrap();
    assert!(matches!(said, Some(Event::Said(words)) if words.contains("link it again")));
    a_look().await;
    assert!(serving.events.try_recv().is_err());
    serving.end();
}

/// What failed is tried again later each time, and logged once however often it fails.
#[tokio::test(flavor = "multi_thread")]
async fn what_keeps_failing_waits_longer_each_time() {
    let h = with_session("linked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::default());
    // Said once the next try is put off, so the clock moves only after that.
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(serving.chain.refused(), 1);
    // The first wait is 16 to 32 seconds.
    serving.clock.advance(Duration::from_secs(15));
    a_look().await;
    assert_eq!(serving.chain.refused(), 1);
    serving.clock.advance(Duration::from_secs(18));
    until("the second try", || serving.chain.refused() == 2).await;
    // The second is 32 to 64.
    a_look().await;
    serving.clock.advance(Duration::from_secs(31));
    a_look().await;
    assert_eq!(serving.chain.refused(), 2);
    serving.clock.advance(Duration::from_secs(34));
    until("the third try", || serving.chain.refused() == 3).await;
    a_look().await;
    let said: Vec<Event> = std::iter::from_fn(|| serving.events.try_recv().ok()).collect();
    assert!(
        matches!(&said[..], [Event::Said(words)] if words == "brain needs Keychain access"),
        "{}",
        said.len()
    );
    // Nothing left to say is not an event.
    serving.chain.refuse(None);
    serving.clock.advance(Duration::from_secs(600));
    tokio::time::timeout(DEADLINE, async {
        loop {
            match serving.events.recv().await.unwrap() {
                Event::Said(words) => panic!("said {words:?}"),
                Event::Up => break,
                _ => {}
            }
        }
    })
    .await
    .expect("never logged in");
    serving.end();
}

/// An unlink waits out only its own failures.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlink_does_not_wait_out_an_earlier_failure() {
    let h = with_session("linked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::default());
    until("it being said", || !h.said().is_empty()).await;
    serving.chain.refuse(None);
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.count("wa_session"), 0);
    serving.end();
}

/// Only a yes, or an unlink, is worth trying again for at once: a link merely
/// asked is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_asked_does_not_hurry_what_failed() {
    let h = with_session("linked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::default());
    until("it being said", || !h.said().is_empty()).await;
    h.ask(WaRequest::Link, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    a_look().await;
    assert_eq!(serving.chain.refused(), 1, "asked again at once");
    serving.end();
}

/// Three refusals of the Keychain, each wait but the last passed: the next
/// failure would wait over two minutes.
async fn fails_thrice(serving: &Serving) {
    for (n, wait) in [(1, 33), (2, 65), (3, 0)] {
        until("a refusal", || serving.chain.refused() == n).await;
        a_look().await;
        serving.clock.advance(Duration::from_secs(wait));
    }
}

/// Makes the client fail before it dials.
const NO_COUNT: &str = "CREATE TRIGGER no_count BEFORE INSERT ON wa_backoff
     BEGIN SELECT RAISE(ABORT, 'no count'); END";

/// Once the failure the trigger makes is said, takes the trigger away: the
/// next try is no further off than after a first failure.
async fn tried_again_soon(h: &Home, serving: &Serving, connection: usize) {
    until("the failure", || h.said().contains("no count")).await;
    h.sql("DROP TRIGGER no_count");
    a_look().await;
    serving.clock.advance(Duration::from_secs(33));
    a_look().await;
    // A client that has connected before waits a moment of its own.
    serving.clock.advance(Duration::from_secs(5));
    serving.network.server(connection).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_starts_the_waits_over() {
    let h = with_session("unlinked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::meeting([Meet::Silent]));
    fails_thrice(&serving).await;
    serving.chain.refuse(None);
    h.sql(NO_COUNT);
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    tried_again_soon(&h, &serving, 0).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_logs_in_starts_the_waits_over() {
    let h = with_session("linked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::default());
    fails_thrice(&serving).await;
    serving.chain.refuse(None);
    serving.clock.advance(Duration::from_secs(129));
    let server = serving.up(0).await;
    h.sql(NO_COUNT);
    server.drop_link();
    // The wait before the next connection, which the client then fails at.
    a_look().await;
    serving.clock.advance(Duration::from_secs(5));
    tried_again_soon(&h, &serving, 1).await;
    serving.end();
}

/// The code holds a secret of the link, so one that cannot be removed is told.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_file_that_cannot_be_removed_is_reported() {
    let h = home(None);
    std::fs::create_dir(h.code_file()).unwrap();
    let mut serving = start(&h, Chain::default(), Network::default());
    let why = serving.failure().await;
    assert!(why.contains("could not remove the code to scan"), "{why}");
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn ticks_that_cannot_be_saved_are_said_and_asked_again() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    h.sql(
        "CREATE TRIGGER no_review BEFORE UPDATE OF reviewed ON wa_account
         BEGIN SELECT RAISE(ABORT, 'no review'); END",
    );
    serving.screen.answer(2, Ok(Some(vec![0])));
    let why = serving.failure().await;
    assert!(why.contains("no review"), "{why}");
    assert_eq!(
        h.said(),
        "brain could not save what you ticked; ask to link again"
    );
    assert!(!h.reviewed());
    assert_eq!(h.count("wa_lines"), 1);
    assert_eq!(serving.screen.count(), 3, "a notice followed");

    h.sql("DROP TRIGGER no_review");
    h.ask(WaRequest::Link, &serving.clock);
    let chats = serving.screen.window(3, "pick").await;
    assert_eq!(chats.items, ["\"Dana\""]);
    serving.screen.answer(3, Ok(Some(vec![0])));
    until("the review", || h.reviewed()).await;
    assert_eq!(h.count("wa_lines"), 0);
    until("the failure being past", || h.said().is_empty()).await;
    serving.end();
}

/// What failed first is not lost to the failure to say it.
#[tokio::test(flavor = "multi_thread")]
async fn ticks_that_can_be_neither_saved_nor_said_log_both_failures() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    h.sql(
        "CREATE TRIGGER no_review BEFORE UPDATE OF reviewed ON wa_account
         BEGIN SELECT RAISE(ABORT, 'no review'); END;
         CREATE TRIGGER no_words BEFORE INSERT ON meta WHEN new.key = 'whatsapp.said'
         BEGIN SELECT RAISE(ABORT, 'no words'); END",
    );
    serving.screen.answer(2, Ok(Some(vec![0])));
    let first = serving.failure().await;
    assert!(first.contains("no words"), "{first}");
    let then = serving.failure().await;
    assert!(then.contains("no review"), "{then}");
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_fails_once_open_is_said() {
    let (h, mut serving) = just_linked().await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    serving.screen.yes(2);
    serving.screen.window(3, "offer").await;
    serving
        .screen
        .answer(3, Err(io::Error::other("it went away")));
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(
        h.said(),
        "brain could not show the message to copy: it went away"
    );
    serving.end();
}

/// A yes starts the link at once, whatever was put off before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_does_not_wait_out_an_earlier_failure() {
    let h = with_session("unlinked").await;
    let chain = Chain::keyed();
    chain.refuse(Some(KeyError::Locked));
    let mut serving = start(&h, chain, Network::meeting([Meet::Silent]));
    until("the refusal", || serving.chain.refused() == 1).await;
    serving.chain.refuse(None);
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    serving.network.server(0).await;
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_left_open_too_long_is_closed() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::default());
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.clock.advance(Duration::from_secs(601));
    serving.screen.closed(0).await;
    until("the request going", || h.request().is_none()).await;
    assert!(h.said().contains("too old"), "{}", h.said());
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_takes_the_window_and_the_code_with_it() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    assert!(h.code_file().exists());
    serving.end();
    assert!(!h.code_file().exists());
    assert!(serving.screen.0.lock().unwrap().closed[1]);
    assert!(server.closed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_window_that_fails_once_open_says_why() {
    let h = home(None);
    let mut serving = start(&h, Chain::default(), Network::meeting([Meet::Silent]));
    h.ask(WaRequest::Link, &serving.clock);
    serving.screen.window(0, "confirm").await;
    serving.screen.yes(0);
    let server = serving.network.server(0).await;
    server.open().await;
    server.deliver(codes(&["ref-one"]));
    serving.screen.window(1, "image").await;
    serving
        .screen
        .answer(1, Err(io::Error::other("it went away")));
    until("it being said", || !h.said().is_empty()).await;
    assert_eq!(h.said(), "linking did not finish: it went away");
    assert_eq!(h.state(), WaState::Unlinked);
    serving.end();
}

/// A reconnect is not a new link: chats closed once stay closed until they are asked for, and a
/// link made anew shows them again.
#[tokio::test(flavor = "multi_thread")]
async fn the_chats_are_offered_once_for_each_link() {
    // Each pairing meets a server that waits to be scanned.
    let h = home(None);
    let network = Network::meeting([Meet::Silent, Meet::LogIn, Meet::LogIn, Meet::Silent]);
    let mut serving = start(&h, Chain::default(), network);
    h.ask(WaRequest::Link, &serving.clock);
    links(&h, &mut serving, 0).await;
    h.chat(1, &[1], "Dana");
    shown_chats(&serving, 2, "pick").await;
    serving.screen.no(2);
    serving.network.server(1).await.drop_link();
    // The wait before the next connection.
    a_look().await;
    serving.clock.advance(Duration::from_secs(600));
    serving.up(2).await;
    a_look().await;
    serving.clock.advance(Duration::from_secs(31));
    a_look().await;
    assert_eq!(serving.screen.count(), 3);

    h.ask(WaRequest::Unlink, &serving.clock);
    serving.screen.window(3, "confirm").await;
    serving.screen.no(3);
    until("the request going", || h.request().is_none()).await;
    h.ask(WaRequest::Link, &serving.clock);
    links(&h, &mut serving, 4).await;
    shown_chats(&serving, 6, "pick").await;
    serving.end();
}

/// WhatsApp's confirmation covers the unlink it answered, and no later one.
#[tokio::test(flavor = "multi_thread")]
async fn a_confirmed_sign_out_does_not_cover_the_next_unlink() {
    let h = with_session("linked").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await;
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert_eq!(h.said(), "");
    h.sql("UPDATE wa_account SET state = 'attention'");
    h.ask(WaRequest::Unlink, &serving.clock);
    until("the request going", || h.request().is_none()).await;
    assert!(h.said().contains("Linked devices"), "{}", h.said());
    serving.end();
}

/// The session is a running client's to write, so nothing deletes it under one.
#[tokio::test(flavor = "multi_thread")]
async fn no_session_is_deleted_while_a_client_runs() {
    let h = with_session("linked").await;
    let mut serving = start(&h, Chain::keyed(), Network::default());
    serving.up(0).await;
    h.sql("UPDATE wa_account SET state = 'unlinked'");
    a_look().await;
    assert_ne!(h.count("wa_session"), 0);
    assert_eq!(serving.chain.changed(), []);
    serving.end();
}

// Voice notes.

/// A linked, reviewed account with voice notes of these ids in a chat, and the CDN that has the
/// audio they all name.
async fn with_voice_notes(ids: &[&str]) -> (Home, Cdn) {
    let h = with_session("linked").await;
    h.sql("UPDATE wa_account SET reviewed = 1");
    let (audio, body) = sent(&tone(1), 1);
    let session = sessions(h.data());
    for id in ids {
        let mut message = wa::Message::default();
        message.audio_message = Some(audio.clone()).into();
        keep(&session, info(PN, PN, id, "Pat"), message).await;
    }
    (h, Cdn::holding(body))
}

fn serving_voice(h: &Home, cdn: &Cdn, meet: &Arc<FakeMeet>) -> Serving {
    let heard = (Arc::new(cdn.clone()) as Arc<dyn HttpClient>, meet.clone());
    let network = Network::meeting([Meet::Silent]);
    start_hearing(
        h,
        Chain::keyed(),
        network,
        Screen::default(),
        Hands::new(),
        heard,
    )
}

fn heard_notes(h: &Home) -> i64 {
    Connection::open(h.data().join(files::STORE))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM wa_lines WHERE text = '[voice, 0:01] the heron is late'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_notes_are_heard_one_at_a_time_while_the_service_goes_on() {
    let (h, cdn) = with_voice_notes(&["v1", "v2"]).await;
    let meet = Arc::new(FakeMeet::saying(Some("the heron is late")));
    let end = meet.hold_up();
    let mut serving = serving_voice(&h, &cdn, &meet);
    tokio::time::timeout(DEADLINE, async {
        while meet.runs() == 0 {
            a_look().await;
        }
    })
    .await
    .expect("no note was heard");
    a_look().await;
    a_look().await;
    assert_eq!(meet.runs(), 1, "a second note began while one was heard");

    // The service still does what is asked of it.
    h.ask(WaRequest::Unlink, &serving.clock);
    tokio::time::timeout(DEADLINE, async {
        while h.state() != WaState::Unlinked {
            a_look().await;
        }
    })
    .await
    .expect("the service waited on the note");
    // The unlink took the way to the audio, so the words of the note in hand are not kept.
    drop(end);
    // The thread that hears lets go of `meet` once it has written all it will: the test's and the
    // service's are left.
    until("end to the note in hand", || Arc::strong_count(&meet) == 2).await;
    assert_eq!(heard_notes(&h), 0);
    assert_eq!(meet.runs(), 1);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_waiting_voice_note_is_heard_in_its_turn() {
    let (h, cdn) = with_voice_notes(&["v1", "v2"]).await;
    let meet = Arc::new(FakeMeet::saying(Some("the heron is late")));
    let mut serving = serving_voice(&h, &cdn, &meet);
    tokio::time::timeout(DEADLINE, async {
        while heard_notes(&h) < 2 {
            a_look().await;
        }
    })
    .await
    .expect("not every note was heard");
    assert_eq!(meet.runs(), 2);
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_note_that_ends_its_thread_is_logged_and_the_next_is_heard() {
    let (h, cdn) = with_voice_notes(&["v1", "v2"]).await;
    let meet = Arc::new(FakeMeet::saying(Some("made up")));
    meet.panic();
    let mut serving = serving_voice(&h, &cdn, &meet);
    let why = serving.failure().await;
    assert_eq!(why, "hearing a voice note stopped unexpectedly");
    tokio::time::timeout(DEADLINE, async {
        while meet.runs() < 2 {
            a_look().await;
        }
    })
    .await
    .expect("the service stopped at the first");
    serving.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_service_stops_without_waiting_for_a_note_in_hand() {
    let (h, cdn) = with_voice_notes(&["v1"]).await;
    let meet = Arc::new(FakeMeet::saying(Some("made up")));
    let end = meet.hold_up();
    let mut serving = serving_voice(&h, &cdn, &meet);
    tokio::time::timeout(DEADLINE, async {
        while meet.runs() == 0 {
            a_look().await;
        }
    })
    .await
    .expect("no note was heard");
    // The note is still in hand: a stop that waited on it would not end.
    serving.end();
    drop(end);
}
