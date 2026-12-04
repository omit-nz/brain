//! The client task: one connection to WhatsApp at a time, which reads and never sends.

use std::path::PathBuf;
use std::sync::Arc;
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
    ConflictKind, Jid, PresencePolicy, ProtocolTerminalReason, RunCompletionReason, Server,
    TokioRuntime,
};

use crate::{NeedsLink, SessionStore, backoff_delay};

/// How often the clock and the running client are looked at.
const TICK: Duration = Duration::from_millis(100);
/// How long a connection stays up before the count of attempts starts over.
const STAYED: SignedDuration = SignedDuration::from_secs(60);

/// What the client reaches the world by.
pub struct Deps {
    /// brain's data folder, whose store holds the account and the session.
    pub data: PathBuf,
    pub keychain: Box<dyn Keychain + Send>,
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
    /// An event of the port, as it came.
    Port(Arc<PortEvent>),
    /// A connection logged in.
    Up,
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
pub struct Stop(Arc<watch::Sender<bool>>);

impl Stop {
    pub fn stop(&self) {
        self.0.send_replace(true);
    }

    pub fn asked(&self) -> bool {
        *self.0.borrow()
    }

    async fn stopped(&self) {
        // The sender lives in `self`, so this ends only by a stop.
        let _ = self.0.subscribe().wait_for(|stop| *stop).await;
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

/// The keys, where the Keychain has both.
fn keys(keychain: &dyn Keychain) -> Result<(Key, Key), KeyError> {
    Ok((keychain.get(Item::Session)?, keychain.get(Item::Names)?))
}

/// Whether the stored device was ever paired to an account.
async fn paired(session: &SessionStore) -> Result<bool, StoreError> {
    Ok(session.load().await?.is_some_and(|d| d.pn.is_some()))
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
    let (session_key, names) = match keys(&*deps.keychain) {
        Err(KeyError::Missing) => return Ok(Ended::NeedsLink),
        keys => keys?,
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
            store,
            session,
        };
        client.supervise().await
    })
}

/// What follows the end of a connection.
enum Next {
    /// At once: the server asked for a restart.
    Now,
    /// After the wait the count of attempts gives.
    Wait,
    /// brain was asked to stop.
    Stopped,
    LoggedOut,
    /// WhatsApp banned the account for a while.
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
    let RunCompletionReason::AutoReconnectDisabled {
        connection,
        connect_error,
        protocol_error,
    } = ended
    else {
        return Next::Wait;
    };
    match protocol_error {
        // The link was lost, or never made.
        None if connection.is_some() || connect_error.is_some() => Next::Wait,
        None => Next::Now,
        Some(Told::ConnectFailure(reason)) => match reason {
            Failure::InternalServerError | Failure::ServiceUnavailable => Next::Wait,
            Failure::LoggedOut => Next::LoggedOut,
            // A ban with no end brain can wait for is for the person, like any other refusal.
            Failure::TempBanned
                if let Some((code, length)) = ban
                    && let Ok(until) = now.checked_add(length) =>
            {
                Next::Banned { code, until }
            }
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

/// Hands each of the port's events to the task.
struct Forward(UnboundedSender<Arc<PortEvent>>);

impl EventHandler for Forward {
    fn handle_event(&self, event: Arc<PortEvent>) {
        let _ = self.0.send(event);
    }
}

struct Client {
    deps: Deps,
    stop: Stop,
    store: Store,
    session: Arc<SessionStore>,
}

impl Client {
    fn tell(&self, event: Event) {
        let _ = self.deps.events.send(event);
    }

    /// Passes on what the port has told, naming who sent each message and keeping the code and
    /// length of a temporary ban.
    async fn pass_on(
        &self,
        port: &PortClient,
        events: &mut UnboundedReceiver<Arc<PortEvent>>,
        ban: &mut Option<(i32, Duration)>,
    ) -> anyhow::Result<()> {
        while let Ok(event) = events.try_recv() {
            if let PortEvent::TemporaryBan(told) = &*event {
                *ban = Some((told.code.code(), told.expire));
            }
            self.tell(Event::Port(event.clone()));
            for message in event.messages() {
                let source = &message.info.source;
                let chat = &source.chat;
                // Direct chats and groups: no status posts, no newsletters.
                let person = chat.server.is_pn_family() || chat.server.is_lid_family();
                if source.is_from_me || !(person || chat.server == Server::Group) {
                    continue;
                }
                let sender = self.sender(port, source).await?;
                self.tell(Event::Sender {
                    chat: chat.clone(),
                    id: message.info.id.to_string(),
                    sender,
                });
            }
        }
        Ok(())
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
        self.store
            .wa_pend_lid(&from.user, &[&chat, &own], self.deps.clock.now())?;
        Ok(Sender::Lid(from.user.to_string()))
    }

    /// Looks every pending linked id up again, in what the port has learned: nothing is asked of
    /// WhatsApp. Returns how long until the next look, a second more for each look the least
    /// looked up has had, half a minute at most.
    async fn look_up(&self, port: &PortClient) -> anyhow::Result<SignedDuration> {
        let mut missed = Vec::new();
        let mut least = None;
        for (lid, tries) in self.store.wa_pending_lids()? {
            let jid = Jid::new(lid.as_str(), Server::Lid);
            let Some(entry) = port.get_lid_pn_entry(&jid).await? else {
                let looked = tries.saturating_add(1);
                least = Some(least.map_or(looked, |l: u32| l.min(looked)));
                missed.push(lid);
                continue;
            };
            self.store.wa_lid_resolved(&lid)?;
            let phone = entry.phone_number.to_string();
            self.tell(Event::Resolved { lid, phone });
        }
        if !missed.is_empty() {
            self.store.wa_lids_tried(&missed)?;
        }
        Ok(SignedDuration::from_secs(
            least.map_or(1, |l| l.min(30)).into(),
        ))
    }

    /// Connects, again and again as the outcome table allows. The count of attempts is stored
    /// before each dial, so a daemon that dies and starts again waits longer, not from the start.
    async fn supervise(&self) -> anyhow::Result<Ended> {
        let mut first = true;
        let mut at_once = false;
        loop {
            let tried = self.store.wa_backoff()?;
            let now = self.deps.clock.now();
            let mut backoff = None;
            if !(at_once || first && tried == 0) {
                let mut random = [0; 4];
                getrandom::fill(&mut random)?;
                backoff =
                    Some(now + backoff_delay(tried.saturating_sub(1), u32::from_le_bytes(random)));
            }
            // A temporary ban is waited out whole, whatever the count says.
            let banned = self.store.wa_account()?.and_then(|a| a.ban_until);
            if let Some(until) = backoff.max(banned.filter(|until| *until > now)) {
                self.wait(until).await;
            }
            if self.stop.asked() {
                return Ok(Ended::Stopped);
            }
            first = false;
            self.store.wa_set_backoff(tried.saturating_add(1))?;
            let next = self.connect().await?;
            // Never two at once in a row, so a server that keeps asking is not looped on.
            at_once = matches!(next, Next::Now) && !at_once;
            match next {
                Next::Now | Next::Wait => {}
                Next::Banned { code, until } => self.store.wa_set_ban(Some((code, until)))?,
                Next::Stopped => return Ok(Ended::Stopped),
                Next::LoggedOut => {
                    self.store.wa_set_state(WaState::Unlinked)?;
                    return Ok(Ended::LoggedOut);
                }
                Next::Attention(why) => {
                    self.store.wa_set_state(WaState::Attention)?;
                    return Ok(Ended::Attention(why));
                }
            }
            // Only a person can scan another code, so an unfinished link is not dialled again.
            if !paired(&self.session).await? {
                self.store.wa_set_state(WaState::Unlinked)?;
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
        let _subscribed = client.subscribe_handler(Arc::new(Forward(sender)));

        let mut run = std::pin::pin!(bot.run());
        let mut tick = tokio::time::interval(TICK);
        let mut up_since = None;
        let mut stayed = false;
        let mut ban = None;
        let mut look_up_at = None;
        let next = loop {
            tokio::select! {
                ended = &mut run => {
                    // Flushes what the connection left, and ends its tasks.
                    let _ = client.shutdown().await;
                    self.pass_on(&client, &mut events, &mut ban).await?;
                    break next(&ended, ban, self.deps.clock.now());
                }
                _ = self.stop.stopped() => {
                    let _ = tokio::join!(client.shutdown(), &mut run);
                    break Next::Stopped;
                }
                _ = tick.tick() => {
                    self.pass_on(&client, &mut events, &mut ban).await?;
                    if client.is_logged_in() {
                        let now = self.deps.clock.now();
                        if up_since.is_none() {
                            self.store.wa_set_ban(None)?;
                            self.tell(Event::Up);
                        }
                        let since = *up_since.get_or_insert(now);
                        if !stayed && now.duration_since(since) >= STAYED {
                            stayed = true;
                            self.store.wa_set_backoff(0)?;
                        }
                        if look_up_at.is_none_or(|at| now >= at) {
                            look_up_at = Some(now + self.look_up(&client).await?);
                        }
                    }
                }
            }
        };
        self.pass_on(&client, &mut events, &mut ban).await?;
        Ok(next)
    }
}
