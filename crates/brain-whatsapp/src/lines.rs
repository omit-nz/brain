//! Messages becoming lines of `wa_lines`: through the port's durability hooks, so a message is
//! stored before it is acknowledged and a history chunk before its receipt, and from the events
//! no hook is given.
//!
//! A line is kept under a person's number, whichever address the message used, and under their
//! linked id until brain knows the number.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use async_trait::async_trait;
use brain_index::whatsapp::{UNREADABLE, WaLine, WaQuote};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use tokio::sync::mpsc::UnboundedSender;
use whatsapp_rust::client::Client;
use whatsapp_rust::types::events::{DecryptFailMode, Event as PortEvent, InboundMessage};
use whatsapp_rust::wacore::history_sync::{HistorySyncStream, MAX_DECOMPRESSED};
use whatsapp_rust::wacore::time::now_secs;
use whatsapp_rust::wacore::types::message::{EditAttribute, MessageCategory, MessageInfo};
use whatsapp_rust::waproto::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{HistorySyncCaptureHook, HookResult, InboundDurabilityHook, Jid, Server};

use crate::session::{self, Tx};
use crate::{Event, SessionStore, chat_hash, hold};

/// How much of what a reply quotes its line carries, in characters.
const QUOTED: usize = 80;

/// A day of a chat whose lines changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DayKey {
    pub chat: i64,
    pub day: Date,
}

/// A message as brain heard it, live or from history.
struct Heard<'a> {
    chat: Jid,
    sender: Jid,
    from_me: bool,
    id: &'a str,
    at: Timestamp,
    push_name: &'a str,
    /// What the message calls its chat.
    chat_name: Option<&'a str>,
    /// `None` when it could not be decrypted.
    said: Option<&'a wa::Message>,
}

/// What the address book, or the phone's history in its stead, calls an address.
struct Named<'a> {
    address: Jid,
    name: &'a str,
    /// Whether it takes the place of an older name.
    replace: bool,
}

/// What the port brought at once.
#[derive(Default)]
struct Brought<'a> {
    /// Two addresses of one person each, as a message or the history says them.
    pairs: Vec<(Jid, Jid)>,
    names: Vec<Named<'a>>,
    heard: Vec<Heard<'a>>,
}

/// What a message puts on a line.
struct Content<'a> {
    kind: &'static str,
    text: String,
    context: Option<&'a wa::ContextInfo>,
    voice: Option<&'a wa::message::AudioMessage>,
}

/// Whether a chat at this address is one with a person.
fn direct(chat: &Jid) -> bool {
    chat.server.is_pn_family() || chat.server.is_lid_family()
}

/// Direct chats and groups: no status posts, no newsletters, no broadcast lists.
fn read(chat: &Jid) -> bool {
    direct(chat) || chat.server == Server::Group
}

/// What an address is called when nothing names it: a number, or the short form of a linked id
/// or a group.
pub(crate) fn short(address: &Jid) -> String {
    match address.server.is_pn_family() {
        true => format!("+{}", address.user),
        false => address.user.to_string(),
    }
}

/// The message inside what a client wraps one in. An edit is not unwrapped: its words are no new
/// line.
fn inner(mut message: &wa::Message) -> &wa::Message {
    loop {
        let wrapped = [
            &message.ephemeral_message,
            &message.view_once_message,
            &message.view_once_message_v2,
            &message.view_once_message_v2_extension,
            &message.document_with_caption_message,
            &message.lottie_sticker_message,
        ]
        .into_iter()
        .find_map(|wrapper| wrapper.as_option()?.message.as_option());
        let sent = || message.device_sent_message.as_option()?.message.as_option();
        match wrapped.or_else(sent) {
            Some(within) => message = within,
            None => return message,
        }
    }
}

/// `[kind, rest]`, or `[kind]` with no rest.
fn reference(kind: &str, rest: Option<String>) -> String {
    match rest {
        Some(rest) => format!("[{kind}: {rest}]"),
        None => format!("[{kind}]"),
    }
}

fn given(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

/// Whether the name another gives themselves would read as `Me`, which in a note is the person:
/// what comes before a colon is read as who spoke.
fn reads_as_me(name: &str) -> bool {
    let speaker = name.split(':').next().unwrap_or_default();
    speaker
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .eq("me".chars())
}

fn length(seconds: Option<u32>) -> String {
    let seconds = seconds.unwrap_or(0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn size(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    match bytes < MB {
        true => format!("{} KB", bytes.div_ceil(1024)),
        false => format!("{:.1} MB", bytes as f64 / MB as f64),
    }
}

/// What `message` puts on a line, or `None` when it is nothing a person said or sent: an edit, a
/// delete, a reaction and the protocol's own traffic are among those.
fn content(message: &wa::Message) -> Option<Content<'_>> {
    let message = inner(message);
    let said = |kind, text, context| Content {
        kind,
        text,
        context,
        voice: None,
    };
    if let Some(text) = given(&message.conversation) {
        return Some(said("text", text.to_owned(), None));
    }
    if let Some(m) = message.extended_text_message.as_option() {
        let text = given(&m.text)?.to_owned();
        return Some(said("text", text, m.context_info.as_option()));
    }
    if let Some(m) = message.image_message.as_option() {
        let text = reference("photo", given(&m.caption).map(str::to_owned));
        return Some(said("photo", text, m.context_info.as_option()));
    }
    let video = message.video_message.as_option();
    if let Some(m) = video.or(message.ptv_message.as_option()) {
        let caption = given(&m.caption).map(|c| format!(": {c}"));
        let text = format!(
            "[video, {}{}]",
            length(m.seconds),
            caption.unwrap_or_default()
        );
        return Some(said("video", text, m.context_info.as_option()));
    }
    if let Some(m) = message.audio_message.as_option() {
        let context = m.context_info.as_option();
        let long = length(m.seconds);
        if m.ptt != Some(true) {
            return Some(said("audio", format!("[audio, {long}]"), context));
        }
        let text = format!("[voice, {long}, not transcribed]");
        return Some(Content {
            voice: Some(m),
            ..said("voice", text, context)
        });
    }
    if let Some(m) = message.document_message.as_option() {
        let named = given(&m.file_name).unwrap_or("file");
        let long = m.file_length.map(|bytes| format!(", {}", size(bytes)));
        let mut text = reference(
            "document",
            Some(format!("{named}{}", long.unwrap_or_default())),
        );
        if let Some(caption) = given(&m.caption) {
            text = format!("{text} {caption}");
        }
        return Some(said("document", text, m.context_info.as_option()));
    }
    if let Some(m) = message.sticker_message.as_option() {
        let text = reference("sticker", None);
        return Some(said("sticker", text, m.context_info.as_option()));
    }
    let m = message.location_message.as_option()?;
    let text = reference("location", given(&m.name).map(str::to_owned));
    Some(said("location", text, m.context_info.as_option()))
}

/// What a line keeps of what it replies to.
struct Quoted {
    text: String,
    chat: [u8; 32],
    author: [u8; 32],
}

/// What one transaction knows of who is who.
struct Who<'a, 'b> {
    tx: &'a Tx<'b>,
    /// The numbers of the linked ids the call itself named.
    said: HashMap<String, Jid>,
    own: Option<Jid>,
    own_linked: Option<Jid>,
}

impl Who<'_, '_> {
    /// The address a line is kept under: a person's number when brain knows it.
    fn canonical(&self, address: &Jid) -> anyhow::Result<Jid> {
        let address = address.to_user_jid();
        if !address.server.is_lid_family() {
            return Ok(address);
        }
        if let Some(number) = self.said.get(address.user.as_str()) {
            return Ok(number.clone());
        }
        if let Some(number) = self.tx.number_of(&address.user)? {
            return Ok(Jid::new(number.as_str(), Server::Pn));
        }
        match &self.own {
            Some(own) if self.own_linked.as_ref() == Some(&address) => Ok(own.clone()),
            _ => Ok(address),
        }
    }

    /// The linked id of the number `address`, when brain knows it.
    fn linked(&self, address: &Jid) -> anyhow::Result<Option<Jid>> {
        let said = self.said.iter().find(|(_, number)| *number == address);
        let linked = match said {
            Some((linked, _)) => Some(linked.clone()),
            None => self.tx.linked_of(&address.user)?,
        };
        Ok(linked.map(|linked| Jid::new(linked.as_str(), Server::Lid)))
    }

    fn held(&self, chat: &Jid, sender: &Jid) -> anyhow::Result<bool> {
        hold::is_held_in(self.tx.wa, self.tx.names(), chat, sender)
    }

    fn hash(&self, address: &Jid) -> [u8; 32] {
        chat_hash(self.tx.names(), address)
    }

    /// The start of what `reply`, written in `chat`, quotes, with the hashes of where it was
    /// said and by whom. Nothing of a held chat or a held sender is quoted, wherever the reply
    /// is.
    fn quote(&self, reply: &wa::ContextInfo, chat: &Jid) -> anyhow::Result<Option<Quoted>> {
        let Some(quoted) = reply.quoted_message.as_option().and_then(content) else {
            return Ok(None);
        };
        // An address that does not read cannot be checked, so nothing is quoted.
        let read_or = |said: &Option<String>, or: &Jid| match said {
            Some(said) => said.parse::<Jid>().ok(),
            None => Some(or.clone()),
        };
        let Some(from) = read_or(&reply.remote_jid, chat).filter(read) else {
            return Ok(None);
        };
        // A person wrote it: in a group, a quote that names none could be anyone's.
        let Some(author) = read_or(&reply.participant, &from).filter(direct) else {
            return Ok(None);
        };
        let [from, author] = [self.canonical(&from)?, self.canonical(&author)?];
        if self.held(&from, &author)? {
            return Ok(None);
        }
        Ok(Some(Quoted {
            text: quoted.text.chars().take(QUOTED).collect(),
            chat: self.hash(&from),
            author: self.hash(&author),
        }))
    }

    /// Keeps `heard` as a line, unless a hold drops it or it says nothing. The day it changed.
    fn line(&self, heard: &Heard, zone: &TimeZone) -> anyhow::Result<Option<DayKey>> {
        if !read(&heard.chat) {
            return Ok(None);
        }
        let said = match heard.said {
            Some(message) => content(message),
            None => Some(Content {
                kind: UNREADABLE,
                text: "[could not read this message]".to_owned(),
                context: None,
                voice: None,
            }),
        };
        let Some(said) = said else {
            return Ok(None);
        };
        let chat = self.canonical(&heard.chat)?;
        let sender = match &self.own {
            Some(own) if heard.from_me => own.clone(),
            _ => self.canonical(&heard.sender)?,
        };
        // In the transaction that inserts, so a hold and an arriving message cannot pass each
        // other.
        if self.held(&chat, &sender)? {
            return Ok(None);
        }
        let wa = self.tx.wa;
        let [chat_hash, sender_hash] = [&chat, &sender].map(|a| self.hash(a));
        let group = chat.server == Server::Group;
        let pushed =
            Some(heard.push_name).filter(|name| !name.is_empty() && !reads_as_me(name));
        let sender_name = match heard.from_me {
            true => "Me".to_owned(),
            false => wa
                .contact(&sender_hash)?
                .or(pushed.map(str::to_owned))
                .unwrap_or_else(|| short(&sender)),
        };
        let fallback = short(&chat);
        // A linked id's chat that stayed beside its number's still has what it was brought.
        let kept = match self.linked(&chat)? {
            Some(linked) => wa.chat_with(&self.hash(&linked), &sender_hash, heard.id)?,
            None => None,
        };
        let id = match kept {
            Some(id) => id,
            None => wa.chat(&chat_hash, &fallback, group)?,
        };
        // A group is never in the address book.
        let called = wa.contact(&chat_hash)?;
        if let Some(name) = called.as_deref().or(heard.chat_name) {
            wa.name_chat(id, &fallback, name)?;
        }
        let now = Timestamp::from_second(now_secs())?;
        for linked in [&chat, &sender] {
            if linked.server.is_lid_family() {
                wa.pend_lid(&linked.user, &[&chat_hash, &sender_hash], now)?;
            }
        }
        let quote = match said.context {
            Some(context) => self.quote(context, &chat)?,
            None => None,
        };
        let media_ref = match said.voice {
            Some(voice) => {
                let mut audio = voice.clone();
                // What it replies to is no part of the way to its audio.
                audio.context_info = None.into();
                let bound = [b"media", heard.id.as_bytes()].concat();
                Some(self.tx.seal(&bound, &audio.encode_to_vec())?)
            }
            None => None,
        };
        let day = wa.line(&WaLine {
            chat: id,
            sender: &sender_hash,
            msg_id: heard.id,
            at: heard.at,
            day: heard.at.to_zoned(zone.clone()).date(),
            utc_offset: zone.to_offset(heard.at).seconds(),
            sender_name: &sender_name,
            kind: said.kind,
            text: Some(&said.text),
            quote: quote.as_ref().map(|quote| WaQuote {
                text: &quote.text,
                chat: &quote.chat,
                author: &quote.author,
            }),
            media_ref: media_ref.as_deref(),
        })?;
        Ok(day.map(|day| DayKey { chat: id, day }))
    }
}

/// Keeps what was brought, in the transaction `tx`: what the pairs say first, so that holds and
/// earlier lines follow a person to their number, then the names, then the messages. Returns the
/// days that changed, and whether a pair put a hold on an address, which may have deleted.
fn apply(tx: &Tx, brought: &Brought, zone: &TimeZone) -> anyhow::Result<(Vec<DayKey>, bool)> {
    let device = tx.device()?;
    let mut who = Who {
        tx,
        said: HashMap::new(),
        own: device
            .as_ref()
            .and_then(|d| d.pn.as_ref())
            .map(Jid::to_user_jid),
        own_linked: device
            .as_ref()
            .and_then(|d| d.lid.as_ref())
            .map(Jid::to_user_jid),
    };
    for (a, b) in &brought.pairs {
        let (a, b) = (a.to_user_jid(), b.to_user_jid());
        let (linked, number) = match a.server.is_lid_family() {
            true => (a, b),
            false => (b, a),
        };
        if linked.server.is_lid_family() && number.server.is_pn_family() {
            who.said.insert(linked.user.to_string(), number);
        }
    }
    let now = Timestamp::from_second(now_secs())?;
    let mut gained = false;
    for (linked, number) in &who.said {
        gained |= tx.learned(linked, &number.user, now)?;
    }
    if gained {
        session::drop_waiting(tx.wa, tx.names(), &tx.own()?)?;
    }
    for named in &brought.names {
        let address = who.canonical(&named.address)?;
        let hash = who.hash(&address);
        let own = who.own.as_ref() == Some(&address);
        if direct(&address) && !own && !tx.wa.held(&hash)? {
            tx.wa.name_contact(&hash, named.name, named.replace)?;
        }
    }
    let mut changed = BTreeSet::new();
    for heard in &brought.heard {
        changed.extend(who.line(heard, zone)?);
    }
    Ok((changed.into_iter().collect(), gained))
}

/// What the port tells of the message `info`, unless it is no message of its own: a status, or an
/// edit or delete of another.
fn told<'a>(info: &'a MessageInfo, said: Option<&'a wa::Message>) -> Brought<'a> {
    let mut brought = Brought::default();
    if info.is_status_stanza || info.edit != EditAttribute::Empty {
        return brought;
    }
    let source = &info.source;
    let others = [
        (&source.sender, &source.sender_alt),
        (&source.chat, &source.recipient_alt),
    ];
    brought.pairs = others
        .into_iter()
        .filter_map(|(address, other)| Some((address.clone(), other.clone()?)))
        .collect();
    let theirs = direct(&source.chat) && !source.is_from_me;
    brought.heard.push(Heard {
        chat: source.chat.clone(),
        sender: source.sender.clone(),
        from_me: source.is_from_me,
        id: &info.id,
        at: Timestamp::from_second(info.timestamp.as_secs()).unwrap_or_default(),
        push_name: &info.push_name,
        chat_name: Some(info.push_name.as_str()).filter(|name| theirs && !name.is_empty()),
        said,
    });
    brought
}

impl<'a> Brought<'a> {
    fn extend(&mut self, more: Brought<'a>) {
        self.pairs.extend(more.pairs);
        self.names.extend(more.names);
        self.heard.extend(more.heard);
    }
}

fn live(messages: &[InboundMessage]) -> Brought<'_> {
    let mut brought = Brought::default();
    for message in messages {
        brought.extend(told(&message.info, Some(&message.message)));
    }
    brought
}

/// The conversations of one history chunk, and what it says besides them.
struct Chunk {
    chats: Vec<wa::Conversation>,
    rest: wa::HistorySync,
}

fn parse(compressed: &[u8]) -> anyhow::Result<Chunk> {
    let mut stream = HistorySyncStream::new(compressed, MAX_DECOMPRESSED);
    let mut chats = Vec::new();
    while let Some(chat) = stream.next_conversation()? {
        chats.push(chat);
    }
    Ok(Chunk {
        chats,
        rest: stream.remainder()?,
    })
}

fn address(said: &Option<String>) -> Option<Jid> {
    said.as_deref()?.parse().ok()
}

fn past(chunk: &Chunk) -> Brought<'_> {
    let pushed: HashMap<Jid, &str> = chunk
        .rest
        .pushnames
        .iter()
        .filter_map(|p| Some((address(&p.id)?.to_user_jid(), given(&p.pushname)?)))
        .collect();
    let pairs = chunk
        .rest
        .phone_number_to_lid_mappings
        .iter()
        .filter_map(|m| Some((address(&m.pn_jid)?, address(&m.lid_jid)?)));
    let mut brought = Brought {
        pairs: pairs.collect(),
        ..Brought::default()
    };
    for conversation in &chunk.chats {
        let Ok(chat) = conversation.id.parse::<Jid>() else {
            continue;
        };
        let others = [&conversation.pn_jid, &conversation.lid_jid];
        for other in others.into_iter().filter_map(address) {
            brought.pairs.push((chat.clone(), other));
        }
        let subject = given(&conversation.name);
        if let Some(name) = subject {
            brought.names.push(Named {
                address: chat.clone(),
                name,
                replace: false,
            });
        }
        for message in &conversation.messages {
            let Some(info) = message.message.as_option() else {
                continue;
            };
            // A notice of the chat's own, such as who joined, has no message.
            let (Some(key), Some(said), Some(at)) = (
                info.key.as_option(),
                info.message.as_option(),
                info.message_timestamp
                    .and_then(|at| Timestamp::from_second(at.try_into().ok()?).ok()),
            ) else {
                continue;
            };
            let Some(id) = given(&key.id) else {
                continue;
            };
            let from_me = key.from_me == Some(true);
            let participant = address(&key.participant).or_else(|| address(&info.participant));
            let sender = match chat.server == Server::Group {
                true => participant,
                false => Some(chat.clone()),
            };
            // The person's own are theirs whoever is named.
            let Some(sender) = sender.or_else(|| from_me.then(|| chat.clone())) else {
                continue;
            };
            let push_name = given(&info.push_name)
                .or_else(|| pushed.get(&sender.to_user_jid()).copied())
                .unwrap_or_default();
            let chat_name = match chat.server == Server::Group {
                true => subject,
                false => Some(push_name).filter(|name| !from_me && !name.is_empty()),
            };
            brought.heard.push(Heard {
                chat: chat.clone(),
                sender,
                from_me,
                id,
                at,
                push_name,
                chat_name,
                said: Some(said),
            });
        }
    }
    brought
}

impl SessionStore {
    /// Runs `work`, which keeps what was brought, in one transaction. What a hold learned on the
    /// way deleted leaves the log too.
    async fn bring(
        &self,
        work: impl FnOnce(&Tx) -> anyhow::Result<(Vec<DayKey>, bool)> + Send + 'static,
    ) -> anyhow::Result<Vec<DayKey>> {
        let (changed, gained) = self.write(work).await?;
        if gained {
            self.empty_log().await?;
        }
        Ok(changed)
    }

    /// Keeps `messages` as lines, all of them or none, on their days in `zone`. Returns the days
    /// that changed.
    pub async fn keep_messages(
        &self,
        messages: &[InboundMessage],
        zone: &TimeZone,
    ) -> anyhow::Result<Vec<DayKey>> {
        let (messages, zone) = (messages.to_vec(), zone.clone());
        self.bring(move |tx| apply(tx, &live(&messages), &zone))
            .await
    }

    /// `keep_messages`, for one chunk of history as the phone sends it, compressed.
    pub async fn keep_history(
        &self,
        compressed: &[u8],
        zone: &TimeZone,
    ) -> anyhow::Result<Vec<DayKey>> {
        let (compressed, zone) = (compressed.to_vec(), zone.clone());
        // Read before the store's write lock is taken.
        let chunk = tokio::task::spawn_blocking(move || parse(&compressed)).await??;
        self.bring(move |tx| apply(tx, &past(&chunk), &zone)).await
    }

    /// Keeps what an event says that no hook was given: a message that could not be decrypted,
    /// one the port recovered without its hook, and a contact's name in the address book.
    pub async fn keep_event(
        &self,
        event: &PortEvent,
        zone: &TimeZone,
    ) -> anyhow::Result<Vec<DayKey>> {
        match event {
            PortEvent::Messages(batch) if !batch.hook_committed => {
                self.keep_messages(&batch.messages, zone).await
            }
            PortEvent::UndecryptableMessage(lost) => {
                // A hidden one is a reaction or a vote, and the phone's own traffic is no message.
                if lost.decrypt_fail_mode == DecryptFailMode::Hide
                    || lost.info.category == MessageCategory::Peer
                {
                    return Ok(Vec::new());
                }
                let (info, zone) = (lost.info.clone(), zone.clone());
                self.bring(move |tx| apply(tx, &told(&info, None), &zone))
                    .await
            }
            PortEvent::ContactUpdate(update) => {
                let (address_of, action) = (update.jid.clone(), update.action.clone());
                self.bring(move |tx| {
                    let numbers = [address(&action.pn_jid), address(&action.lid_jid)];
                    let mut brought = Brought {
                        pairs: numbers
                            .into_iter()
                            .flatten()
                            .map(|other| (address_of.clone(), other))
                            .collect(),
                        ..Brought::default()
                    };
                    let name = given(&action.full_name).or_else(|| given(&action.first_name));
                    brought.names.extend(name.map(|name| Named {
                        address: address_of,
                        name,
                        replace: true,
                    }));
                    apply(tx, &brought, &TimeZone::UTC)
                })
                .await
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The linked id `linked` has turned out to be the number `number`'s: it stops waiting to be
    /// looked up, and what was kept under it becomes the number's.
    pub(crate) async fn resolved(&self, linked: &str, number: &str) -> anyhow::Result<()> {
        let pair = (Jid::new(linked, Server::Lid), Jid::new(number, Server::Pn));
        let linked = linked.to_owned();
        self.bring(move |tx| {
            tx.wa.drop_pending_lid(&linked)?;
            let brought = Brought {
                pairs: vec![pair],
                ..Brought::default()
            };
            apply(tx, &brought, &TimeZone::UTC)
        })
        .await?;
        Ok(())
    }
}

/// The port's hooks: what it hands brain is stored before it is acknowledged. An error keeps the
/// acknowledgement, or the receipt, from being sent.
pub(crate) struct Hooks {
    pub session: Arc<SessionStore>,
    pub events: UnboundedSender<Event>,
}

impl Hooks {
    fn done(&self, kept: anyhow::Result<Vec<DayKey>>) -> HookResult {
        if let Err(e) = &kept {
            let _ = self.events.send(Event::Failed(format!("{e:#}")));
        }
        kept?;
        Ok(())
    }
}

#[async_trait]
impl InboundDurabilityHook for Hooks {
    async fn on_messages(&self, _: Arc<Client>, batch: &[InboundMessage]) -> HookResult {
        let zone = TimeZone::system();
        self.done(self.session.keep_messages(batch, &zone).await)
    }
}

#[async_trait]
impl HistorySyncCaptureHook for Hooks {
    async fn on_history_sync(
        &self,
        _: Arc<Client>,
        _: &str,
        _: Option<wa::message::HistorySyncType>,
        compressed: &[u8],
    ) -> HookResult {
        let zone = TimeZone::system();
        self.done(self.session.keep_history(compressed, &zone).await)
    }
}
