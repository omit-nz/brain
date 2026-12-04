//! The client task: one connection to WhatsApp at a time, which reads and never sends.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use brain_index::store::Store;
use brain_index::whatsapp::WaState;
use brain_platform::clock::Clock;
use brain_platform::keychain::{Item, Key, KeyError, Keychain};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use whatsapp_rust::bot::Bot;
use whatsapp_rust::client::Client as PortClient;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::HttpClient;
use whatsapp_rust::transport::TransportFactory;
use whatsapp_rust::types::events::{ConnectFailureReason, Event as PortEvent, EventHandler};
use whatsapp_rust::types::message::MessageSource;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::store::error::StoreError;
use whatsapp_rust::wacore::store::traits::DeviceStore;
use whatsapp_rust::waproto::whatsapp::device_props::PlatformType;
use whatsapp_rust::{
    ConflictKind, DeregistrationOutcome, Jid, PresencePolicy, ProtocolTerminalReason,
    RunCompletionReason, Server, TokioRuntime,
};

use crate::backoff::CAP;
use crate::{NeedsLink, SessionStore, backoff_delay, hold};

/// How often the clock and the running client are looked at.
const TICK: Duration = Duration::from_millis(100);
/// How long a connection stays up before the count of attempts starts over.
const STAYED: SignedDuration = SignedDuration::from_secs(60);
/// The longest between two looks for a linked id's number.
const SLOWEST_LOOK: SignedDuration = SignedDuration::from_secs(30);

/// What the client reaches the world by.
#[derive(Clone)]
pub struct Deps {
    /// brain's data folder, whose store holds the account and the session.
    pub data: PathBuf,
    pub keychain: Arc<dyn Keychain + Send + Sync>,
    pub transport: Arc<dyn TransportFactory>,
    pub http: Arc<dyn HttpClient>,
    /// The WhatsApp Web version to claim, or `None` to ask WhatsApp.
    pub version: Option<(u32, u32, u32)>,
    pub certificates: NoiseCertPolicy,
    pub clock: Arc<dyn Clock>,
    pub events: UnboundedSender<Event>,
}

/// What the client tells as it runs. With no one listening it is dropped.
pub enum Event {
    /// A connection logged in.
    Up,
    /// The text of the code a phone scans to link this computer. It holds a secret of the link.
    Code(String),
    /// A phone scanned the code.
    Paired,
    /// WhatsApp confirmed that this device is no longer linked, as brain asked.
    SignedOut,
    /// No connection is made before `until`.
    Waiting { until: Timestamp },
    /// Who sent the message `id` in `chat`, a direct chat or a group.
    Sender {
        chat: Jid,
        id: String,
        sender: Sender,
    },
    /// The number of a linked id that stood in for one.
    Resolved { lid: String, phone: String },
    /// What brain could not name, look up or write down while connected. The connection goes on.
    Failed(String),
    /// What the person is to be told of the link, as it is first kept.
    Said(String),
}

/// Who a message is from, as its line names them.
#[derive(Debug, PartialEq, Eq)]
pub enum Sender {
    Phone(String),
    /// A linked id whose number is not known yet: its user part, so a line is never blank.
    Lid(String),
}

/// Asks a running client to end. Every clone asks the same one.
#[derive(Clone, Default)]
pub struct Stop(Arc<watch::Sender<Asked>>);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Asked {
    #[default]
    Nothing,
    Stop,
    SignOut,
}

impl Stop {
    pub fn stop(&self) {
        self.0.send_replace(Asked::Stop);
    }

    /// Asks it to unlink this device from the account and then end.
    pub fn sign_out(&self) {
        self.0.send_replace(Asked::SignOut);
    }

    pub fn asked(&self) -> bool {
        *self.0.borrow() != Asked::Nothing
    }

    async fn stopped(&self) -> Asked {
        let mut asked = self.0.subscribe();
        // The sender lives in `self`, so the wait ends only by an ask.
        let told = asked.wait_for(|a| *a != Asked::Nothing).await;
        told.map_or(Asked::Stop, |told| *told)
    }
}

/// Why `run` returned.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// It was asked to stop.
    Stopped,
    /// No account is linked or being linked.
    NotLinked,
    /// The account is linked, with no session or key to connect with.
    NeedsLink,
    /// WhatsApp unlinked this device.
    LoggedOut,
    /// The link did not finish. Only a person can start another.
    NotPaired,
    /// Nothing is tried again until the person links anew. The session is kept.
    Attention(Why),
}

/// Why a person has to link anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Another client took this one's place.
    Replaced,
    /// WhatsApp refused what brain says it is.
    UserAgent,
    /// WhatsApp no longer takes this version.
    Outdated,
    /// WhatsApp locked the account.
    Locked,
    /// Anything else, with WhatsApp's code where it gave one.
    Refused(Option<i32>),
}

/// The keys; `None` with no Session key, so nothing to connect with.
fn keys(keychain: &dyn Keychain, store: &Store) -> anyhow::Result<Option<(Key, Key)>> {
    let session = match keychain.get(Item::Session) {
        Err(KeyError::Missing) => return Ok(None),
        key => key?,
    };
    match hold::names_key(keychain, store, false) {
        Err(e) if e.downcast_ref() == Some(&KeyError::Missing) => Ok(None),
        names => Ok(Some((session, names?))),
    }
}

/// Whether the stored device was ever paired to an account.
async fn paired(session: &SessionStore) -> Result<bool, StoreError> {
    Ok(session.load().await?.is_some_and(|d| d.pn.is_some()))
}

/// Whether a phone has scanned for the stored device. Right only with no client running: one
/// that has ended has written what it held.
pub(crate) fn scanned(deps: &Deps) -> anyhow::Result<bool> {
    let store = Store::open(&deps.data)?;
    let (session_key, names) = keys(&*deps.keychain, &store)?.ok_or(KeyError::Missing)?;
    let session = SessionStore::new(store, session_key, names)?;
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    Ok(runtime.block_on(paired(&session))?)
}

/// Runs the account's client until it is stopped or may not connect again. It blocks, on a
/// runtime of its own.
pub fn run(deps: Deps, stop: Stop) -> anyhow::Result<Ended> {
    let store = Store::open(&deps.data)?;
    let Some(account) = store.wa_account()? else {
        return Ok(Ended::NotLinked);
    };
    if !matches!(account.state, WaState::Linked | WaState::Linking) {
        return Ok(Ended::NotLinked);
    }
    let linked = account.state == WaState::Linked;
    // Nothing to open, so no key is read.
    if linked && store.wa_session_empty()? {
        return Ok(Ended::NeedsLink);
    }
    let Some((session_key, names)) = keys(&*deps.keychain, &store)? else {
        return Ok(Ended::NeedsLink);
    };
    let session = match SessionStore::new(Store::open(&deps.data)?, session_key, names) {
        Err(StoreError::Database(e)) if e.is::<NeedsLink>() => return Ok(Ended::NeedsLink),
        session => Arc::new(session?),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        // A linked account with no paired device could only register anew.
        if linked && !paired(&session).await? {
            return Ok(Ended::NeedsLink);
        }
        let client = Client {
            deps,
            stop,
            store: Arc::new(Mutex::new(store)),
            session,
        };
        client.supervise().await
    })
}

/// What follows the end of a connection.
#[derive(Clone, Copy)]
enum Next {
    /// At once: the server asked for a restart.
    Now,
    /// After the wait the count of attempts gives.
    Wait,
    /// brain was asked to stop.
    Stopped,
    LoggedOut,
    /// WhatsApp banned the account for a while, or said it asks too often.
    Banned {
        code: i32,
        until: Timestamp,
    },
    Attention(Why),
}

/// The outcome table. The port ends its run on every disconnect and says what the server told
/// it. Its own `LoggedOut` event is not used: it also reports a locked account and a conflict it
/// does not know as one.
fn next(ended: &RunCompletionReason, ban: Option<(i32, Duration)>, now: Timestamp) -> Next {
    use ConnectFailureReason as Failure;
    use ProtocolTerminalReason as Told;
    // A ban with no end brain can wait for is none.
    let banned = ban.and_then(|(code, length)| {
        let until = now.checked_add(length).ok()?;
        Some(Next::Banned { code, until })
    });
    let RunCompletionReason::AutoReconnectDisabled {
        connection,
        connect_error,
        protocol_error,
    } = ended
    else {
        // A run brain stopped says nothing of the server, and what it asked to be waited out
        // still holds.
        return banned.unwrap_or(Next::Wait);
    };
    match protocol_error {
        // A rate limit is told as it comes and ends no run itself.
        None if let Some(banned) = banned => banned,
        // The link was lost, or never made.
        None if connection.is_some() || connect_error.is_some() => Next::Wait,
        None => Next::Now,
        Some(Told::ConnectFailure(reason)) => match reason {
            Failure::InternalServerError | Failure::ServiceUnavailable => Next::Wait,
            Failure::LoggedOut => Next::LoggedOut,
            // With no end to wait for, it is for the person, like any other refusal.
            Failure::TempBanned if let Some(banned) = banned => banned,
            Failure::AccountLocked => Next::Attention(Why::Locked),
            Failure::ClientOutdated => Next::Attention(Why::Outdated),
            Failure::BadUserAgent => Next::Attention(Why::UserAgent),
            other => Next::Attention(Why::Refused(Some(other.code()))),
        },
        // 516 is a removed device, as the conflict of that name is.
        Some(Told::StreamErrorCode(401 | 516) | Told::Conflict(ConflictKind::DeviceRemoved)) => {
            Next::LoggedOut
        }
        Some(Told::StreamErrorCode(409) | Told::Conflict(ConflictKind::Replaced)) => {
            Next::Attention(Why::Replaced)
        }
        Some(_) => Next::Attention(Why::Refused(None)),
    }
}

/// Hands each of the port's events to the task. What one asks to be waited out is kept as it is
/// told, so nothing the task then fails at loses it.
struct Forward {
    events: UnboundedSender<Arc<PortEvent>>,
    /// A temporary ban's code and length, or a rate limit's.
    ban: Arc<Mutex<Option<(i32, Duration)>>>,
}

impl EventHandler for Forward {
    fn handle_event(&self, event: Arc<PortEvent>) {
        let told = match &*event {
            PortEvent::TemporaryBan(told) => Some((told.code.code(), told.expire)),
            // The port names no length for a rate limit, only more steps of its own backoff.
            PortEvent::StreamError(told) if told.code == "429" => Some((429, CAP)),
            _ => None,
        };
        if told.is_some() {
            *self.ban.lock().unwrap_or_else(PoisonError::into_inner) = told;
        }
        let _ = self.events.send(event);
    }
}

struct Client {
    deps: Deps,
    stop: Stop,
    store: Arc<Mutex<Store>>,
    session: Arc<SessionStore>,
}

impl Client {
    fn tell(&self, event: Event) {
        let _ = self.deps.events.send(event);
    }

    fn failed(&self, e: anyhow::Error) {
        self.tell(Event::Failed(format!("{e:#}")));
    }

    /// Runs `work` on the store off this task, so the port is read and a stop is seen while a
    /// write waits for another writer.
    async fn on_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            work(&store.lock().unwrap_or_else(PoisonError::into_inner))
        })
        .await?
    }

    /// Passes on what the port has told of: a code to scan, the scan, and who sent each
    /// message.
    async fn pass_on(&self, port: &PortClient, events: &mut UnboundedReceiver<Arc<PortEvent>>) {
        while let Ok(event) = events.try_recv() {
            match &*event {
                PortEvent::PairingQrCode(code) => self.tell(Event::Code(code.code.clone())),
                PortEvent::PairSuccess(_) => self.tell(Event::Paired),
                _ => {}
            }
            for message in event.messages() {
                let source = &message.info.source;
                let chat = &source.chat;
                // Direct chats and groups: no status posts, no newsletters.
                let person = chat.server.is_pn_family() || chat.server.is_lid_family();
                if source.is_from_me || !(person || chat.server == Server::Group) {
                    continue;
                }
                match self.sender(port, source).await {
                    Ok(sender) => self.tell(Event::Sender {
                        chat: chat.clone(),
                        id: message.info.id.to_string(),
                        sender,
                    }),
                    Err(e) => self.failed(e),
                }
            }
        }
    }

    /// The number the message carries, then the one the port knows. Else the linked id, kept to
    /// be looked up again.
    async fn sender(&self, port: &PortClient, source: &MessageSource) -> anyhow::Result<Sender> {
        let from = &source.sender;
        let carried = [Some(from), source.sender_alt.as_ref()];
        if let Some(number) = carried
            .into_iter()
            .flatten()
            .find(|jid| jid.server.is_pn_family())
        {
            return Ok(Sender::Phone(number.user.to_string()));
        }
        if let Some(entry) = port.get_lid_pn_entry(from).await? {
            return Ok(Sender::Phone(entry.phone_number.to_string()));
        }
        let chat = self.session.chat_hash(&source.chat);
        let own = self.session.chat_hash(from);
        let (lid, now) = (from.user.to_string(), self.deps.clock.now());
        let pending = lid.clone();
        self.on_store(move |store| store.wa_pend_lid(&pending, &[&chat, &own], now))
            .await?;
        Ok(Sender::Lid(lid))
    }

    /// Looks every pending linked id up again, in what the port has learned: nothing is asked of
    /// WhatsApp. Returns how long until the next look, a second more for each look the least
    /// looked up has had, half a minute at most.
    async fn look_up(&self, port: &PortClient) -> anyhow::Result<SignedDuration> {
        let mut missed = Vec::new();
        let mut least = None;
        for (lid, tries) in self.on_store(|store| store.wa_pending_lids()).await? {
            let jid = Jid::new(lid.as_str(), Server::Lid);
            let Some(entry) = port.get_lid_pn_entry(&jid).await? else {
                let looked = tries.saturating_add(1);
                least = Some(least.map_or(looked, |l: u32| l.min(looked)));
                missed.push(lid);
                continue;
            };
            let resolved = lid.clone();
            self.on_store(move |store| store.wa_lid_resolved(&resolved))
                .await?;
            let phone = entry.phone_number.to_string();
            self.tell(Event::Resolved { lid, phone });
        }
        if !missed.is_empty() {
            self.on_store(move |store| store.wa_lids_tried(&missed))
                .await?;
        }
        Ok(least.map_or(SignedDuration::from_secs(1), |looked| {
            SignedDuration::from_secs(looked.into()).min(SLOWEST_LOOK)
        }))
    }

    /// Connects, again and again as the outcome table allows. The count of attempts is stored
    /// before each dial, so a daemon that dies and starts again waits longer, not from the start.
    async fn supervise(&self) -> anyhow::Result<Ended> {
        let mut first = true;
        let mut at_once = false;
        loop {
            let tried = self.on_store(|store| store.wa_backoff()).await?;
            let now = self.deps.clock.now();
            let mut backoff = None;
            if !(at_once || first && tried == 0) {
                let mut random = [0; 4];
                getrandom::fill(&mut random)?;
                backoff =
                    Some(now + backoff_delay(tried.saturating_sub(1), u32::from_le_bytes(random)));
            }
            // A temporary ban is waited out whole, whatever the count says.
            let account = self.on_store(|store| store.wa_account()).await?;
            let banned = account.and_then(|a| a.ban_until);
            if let Some(until) = backoff.max(banned) {
                self.wait(until).await;
            }
            if self.stop.asked() {
                return Ok(Ended::Stopped);
            }
            first = false;
            self.on_store(move |store| store.wa_set_backoff(tried.saturating_add(1)))
                .await?;
            let next = self.connect().await?;
            // Never two at once in a row, so a server that keeps asking is not looped on.
            at_once = matches!(next, Next::Now) && !at_once;
            match next {
                Next::Now | Next::Wait => {}
                Next::Banned { code, until } => {
                    self.on_store(move |store| store.wa_set_ban(Some((code, until))))
                        .await?;
                }
                Next::Stopped => return Ok(Ended::Stopped),
                Next::LoggedOut => {
                    self.on_store(|store| store.wa_set_state(WaState::Unlinked))
                        .await?;
                    return Ok(Ended::LoggedOut);
                }
                Next::Attention(why) => {
                    self.on_store(|store| store.wa_set_state(WaState::Attention))
                        .await?;
                    return Ok(Ended::Attention(why));
                }
            }
            // Only a person can scan another code, so an unfinished link is not dialled again.
            if !paired(&self.session).await? {
                self.on_store(|store| store.wa_set_state(WaState::Unlinked))
                    .await?;
                return Ok(Ended::NotPaired);
            }
        }
    }

    /// Waits until the clock reads `until`, or a stop is asked.
    async fn wait(&self, until: Timestamp) {
        self.tell(Event::Waiting { until });
        while self.deps.clock.now() < until && !self.stop.asked() {
            tokio::time::sleep(TICK).await;
        }
    }

    /// One connection, from its dial to its end.
    async fn connect(&self) -> anyhow::Result<Next> {
        let mut builder = Bot::builder()
            .with_backend_arc(self.session.clone())
            .with_transport_factory_arc(self.deps.transport.clone())
            .with_http_client_arc(self.deps.http.clone())
            .with_runtime(TokioRuntime)
            .with_noise_cert_policy(self.deps.certificates)
            // Unavailable always: nothing shows the account online, and the phone keeps
            // being told of new messages.
            .with_presence_policy(PresencePolicy::Manual)
            // What a web client registers as. No history window is asked for: the longer one
            // belongs to the Windows desktop registration, which this is not.
            .with_device_props(
                DevicePropsOverride::new()
                    .with_os("Chrome (Linux)")
                    .with_platform_type(PlatformType::DESKTOP),
            );
        if let Some(version) = self.deps.version {
            builder = builder.with_version(version);
        }
        let bot = builder.build().await?;
        let client = bot.client();
        // The port ends its run on every disconnect, and this task decides what follows.
        client.set_auto_reconnect(false);
        let (sender, mut events) = unbounded_channel();
        let ban = Arc::new(Mutex::new(None));
        let _subscribed = client.subscribe_handler(Arc::new(Forward {
            events: sender,
            ban: ban.clone(),
        }));

        let mut run = std::pin::pin!(bot.run());
        let over = Stop::default();
        let connection = async {
            let ended = tokio::select! {
                ended = &mut run => {
                    // The port ends a run without writing what is still unsaved, a pairing
                    // included.
                    let _ = client.shutdown().await;
                    (ended, false)
                }
                asked = self.stop.stopped() => {
                    // Only a device that is logged in has anyone to ask.
                    let ended = if asked == Asked::SignOut && client.is_logged_in() {
                        let (report, ended) = tokio::join!(client.logout(), &mut run);
                        if matches!(report.deregistration, DeregistrationOutcome::Confirmed) {
                            self.tell(Event::SignedOut);
                        }
                        ended
                    } else {
                        tokio::join!(client.shutdown(), &mut run).1
                    };
                    (ended, true)
                }
            };
            over.stop();
            ended
        };
        let ((ended, stopped), ()) =
            tokio::join!(connection, self.follow(&client, &mut events, &over));
        let ban = *ban.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(match next(&ended, ban, self.deps.clock.now()) {
            // Nothing was told that outlasts the stop.
            Next::Now | Next::Wait if stopped => Next::Stopped,
            next => next,
        })
    }

    /// Marks the account linked, with the end of the number that logged in.
    async fn record_login(&self) -> anyhow::Result<()> {
        let Some(number) = self.session.load().await?.and_then(|device| device.pn) else {
            return Ok(());
        };
        let tail: Vec<char> = number.user.chars().rev().take(4).collect();
        let tail: String = tail.into_iter().rev().collect();
        self.on_store(move |store| store.wa_linked(&tail)).await
    }

    /// Runs beside the port while a connection lasts: says who sent what, keeps the account's
    /// record and looks linked ids up again. Once `over` is told it reads what was still queued
    /// and returns. What fails is said and ends nothing.
    async fn follow(
        &self,
        port: &PortClient,
        events: &mut UnboundedReceiver<Arc<PortEvent>>,
        over: &Stop,
    ) {
        let mut up_since = None;
        let mut stayed = false;
        let mut look_up_at = None;
        loop {
            let last = over.asked();
            self.pass_on(port, events).await;
            if last {
                return;
            }
            if port.is_logged_in() {
                let now = self.deps.clock.now();
                if up_since.is_none() {
                    if let Err(e) = self.on_store(|store| store.wa_set_ban(None)).await {
                        self.failed(e);
                    }
                    // Before `Up`, so whoever hears it reads an account that is linked.
                    if let Err(e) = self.record_login().await {
                        self.failed(e);
                    }
                    self.tell(Event::Up);
                }
                let since = *up_since.get_or_insert(now);
                if !stayed && now.duration_since(since) >= STAYED {
                    stayed = true;
                    if let Err(e) = self.on_store(|store| store.wa_set_backoff(0)).await {
                        self.failed(e);
                    }
                }
                if look_up_at.is_none_or(|at| now >= at) {
                    let wait = self.look_up(port).await.unwrap_or_else(|e| {
                        self.failed(e);
                        SLOWEST_LOOK
                    });
                    look_up_at = Some(now + wait);
                }
            }
            tokio::time::sleep(TICK).await;
        }
    }
}
